//! Steam library & app manifest scanner (Valve KeyValues VDF / ACF parser).
//!
//! Supports Linux native, Steam Flatpak, and Windows Steam installations with
//! automatic Proton prefix discovery and Steam runtime tool filtering.

use crate::core::error::{AppError, AppResult};
use crate::core::models::StoreKind;
use crate::scanner::proton::find_steam_proton_prefix;
use crate::scanner::{GameStoreScanner, RawDetectedGame, ScanContext};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;

/// Scanner for Steam libraries (`libraryfolders.vdf` + `appmanifest_*.acf`).
#[derive(Debug, Default)]
pub struct SteamScanner;

/// Parsed fields from a Steam `appmanifest_<appid>.acf` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamAppManifest {
    pub app_id: String,
    pub name: String,
    pub install_dir: String,
    pub build_id: Option<String>,
    pub state_flags: Option<u32>,
}

// ---------------------------------------------------------------------------
// Resilient Valve KeyValues (VDF / ACF) Tokenizer & Parser
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum VdfToken {
    Str(String),
    LBrace,
    RBrace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VdfValue {
    String(String),
    Map(Vec<(String, VdfValue)>),
}

impl VdfValue {
    fn as_map(&self) -> Option<&[(String, VdfValue)]> {
        match self {
            Self::Map(entries) => Some(entries),
            Self::String(_) => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            Self::Map(_) => None,
        }
    }

    fn get_ci(&self, key: &str) -> Option<&VdfValue> {
        self.as_map()?
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    fn get_str_ci(&self, key: &str) -> Option<&str> {
        self.get_ci(key).and_then(Self::as_str)
    }
}

fn tokenize_vdf(input: &str) -> Vec<VdfToken> {
    let content = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut chars = content.chars().peekable();
    let mut tokens = Vec::new();

    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }

        // Line comments (`// ...`)
        if ch == '/' {
            chars.next();
            if chars.peek() == Some(&'/') {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
                continue;
            }
            // Rare unquoted token starting with '/'
            let mut word = String::from('/');
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() || c == '{' || c == '}' || c == '"' {
                    break;
                }
                word.push(c);
                chars.next();
            }
            tokens.push(VdfToken::Str(word));
            continue;
        }

        if ch == '{' {
            chars.next();
            tokens.push(VdfToken::LBrace);
            continue;
        }

        if ch == '}' {
            chars.next();
            tokens.push(VdfToken::RBrace);
            continue;
        }

        if ch == '"' {
            chars.next(); // opening quote
            let mut s = String::new();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    if let Some(escaped) = chars.next() {
                        match escaped {
                            '\\' => s.push('\\'),
                            '"' => s.push('"'),
                            'n' => s.push('\n'),
                            't' => s.push('\t'),
                            'r' => s.push('\r'),
                            other => {
                                s.push('\\');
                                s.push(other);
                            }
                        }
                    } else {
                        s.push('\\');
                    }
                } else if c == '"' {
                    break;
                } else {
                    s.push(c);
                }
            }
            tokens.push(VdfToken::Str(s));
            continue;
        }

        // Unquoted bare token
        let mut word = String::new();
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() || c == '{' || c == '}' || c == '"' {
                break;
            }
            word.push(c);
            chars.next();
        }
        if !word.is_empty() {
            tokens.push(VdfToken::Str(word));
        }
    }

    tokens
}

fn parse_vdf_map(tokens: &[VdfToken], pos: &mut usize, stop_at_rbrace: bool) -> Vec<(String, VdfValue)> {
    let mut entries = Vec::new();

    while *pos < tokens.len() {
        match &tokens[*pos] {
            VdfToken::RBrace => {
                if stop_at_rbrace {
                    *pos += 1;
                }
                break;
            }
            VdfToken::LBrace => {
                // Unexpected brace; skip to avoid infinite loop.
                *pos += 1;
            }
            VdfToken::Str(key) => {
                let key = key.clone();
                *pos += 1;
                if *pos >= tokens.len() {
                    break;
                }
                match &tokens[*pos] {
                    VdfToken::Str(val) => {
                        let val = val.clone();
                        *pos += 1;
                        entries.push((key, VdfValue::String(val)));
                    }
                    VdfToken::LBrace => {
                        *pos += 1;
                        let nested = parse_vdf_map(tokens, pos, true);
                        entries.push((key, VdfValue::Map(nested)));
                    }
                    VdfToken::RBrace => {
                        if stop_at_rbrace {
                            *pos += 1;
                        }
                        break;
                    }
                }
            }
        }
    }

    entries
}

fn parse_vdf(content: &str) -> VdfValue {
    let tokens = tokenize_vdf(content);
    let mut pos = 0;
    VdfValue::Map(parse_vdf_map(&tokens, &mut pos, false))
}

// ---------------------------------------------------------------------------
// Public VDF / ACF Parsers & Runtime Filtering
// ---------------------------------------------------------------------------

/// Parses Steam's `libraryfolders.vdf` (both modern nested `"0" { "path" "..." }`
/// format and legacy `"1" "/path/to/lib"` format) into a list of library paths.
pub fn parse_library_folders_vdf(content: &str) -> Vec<PathBuf> {
    let root = parse_vdf(content);
    let container = root.get_ci("libraryfolders").unwrap_or(&root);
    let Some(entries) = container.as_map() else {
        return Vec::new();
    };

    let mut paths = Vec::new();
    let mut seen = HashSet::new();

    for (key, value) in entries {
        let maybe_path = match value {
            // Modern format: "0" { "path" "/path/to/library" ... }
            VdfValue::Map(_) => value.get_str_ci("path"),
            // Legacy format: "1" "/path/to/library"
            VdfValue::String(s) if !key.is_empty() && key.chars().all(|c| c.is_ascii_digit()) => {
                Some(s.as_str())
            }
            VdfValue::String(_) => None,
        };

        if let Some(raw_path) = maybe_path.map(str::trim).filter(|s| !s.is_empty()) {
            let pb = PathBuf::from(raw_path);
            if seen.insert(pb.clone()) {
                paths.push(pb);
            }
        }
    }

    paths
}

/// Parses a Steam `appmanifest_<appid>.acf` file into a `SteamAppManifest`.
pub fn parse_app_manifest_acf(content: &str) -> Option<SteamAppManifest> {
    let root = parse_vdf(content);
    let app_state = root.get_ci("AppState").unwrap_or(&root);

    let app_id = app_state
        .get_str_ci("appid")
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let name = app_state
        .get_str_ci("name")
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let install_dir = app_state
        .get_str_ci("installdir")
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();

    let build_id = app_state
        .get_str_ci("buildid")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let state_flags = app_state
        .get_str_ci("StateFlags")
        .and_then(|s| s.trim().parse::<u32>().ok());

    Some(SteamAppManifest {
        app_id,
        name,
        install_dir,
        build_id,
        state_flags,
    })
}

/// Returns `true` for Steam non-game compatibility tools and redistributables
/// (Proton, Steam Linux Runtime, Steamworks Common) that should never appear
/// in the user's Games Library.
pub fn is_steam_runtime_tool(app_id: &str, name: &str) -> bool {
    if app_id.trim() == "228980" {
        return true;
    }

    let lower = name.trim().to_ascii_lowercase();
    lower == "proton"
        || lower.starts_with("proton ")
        || lower.starts_with("steam linux runtime")
        || lower.contains("steam runtime")
        || lower.starts_with("steamworks common")
}

// ---------------------------------------------------------------------------
// SteamScanner Implementation
// ---------------------------------------------------------------------------

impl GameStoreScanner for SteamScanner {
    fn name(&self) -> &'static str {
        "steam"
    }

    fn store_kind(&self) -> StoreKind {
        StoreKind::Steam
    }

    fn scan(&self, ctx: &ScanContext) -> AppResult<Vec<RawDetectedGame>> {
        let mut library_roots = Vec::new();
        let mut seen_libs = HashSet::new();

        for steam_root in &ctx.steam_roots {
            if !steam_root.is_dir() {
                continue;
            }

            push_unique_library(steam_root.clone(), &mut library_roots, &mut seen_libs);

            for vdf_rel in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
                let vdf_path = steam_root.join(vdf_rel);
                if let Ok(content) = fs::read_to_string(&vdf_path) {
                    for lib in parse_library_folders_vdf(&content) {
                        push_unique_library(lib, &mut library_roots, &mut seen_libs);
                    }
                }
            }
        }

        let mut results = Vec::new();
        let mut first_error: Option<AppError> = None;

        for lib_root in library_roots {
            let steamapps = lib_root.join("steamapps");
            if !steamapps.is_dir() {
                continue;
            }

            let entries = match fs::read_dir(&steamapps) {
                Ok(rd) => rd,
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(AppError::io(
                            format!("reading Steam steamapps directory {}", steamapps.display()),
                            err,
                        ));
                    }
                    continue;
                }
            };

            for entry_res in entries {
                let Ok(entry) = entry_res else {
                    continue;
                };
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let lower = file_name.to_ascii_lowercase();
                if !(lower.starts_with("appmanifest_") && lower.ends_with(".acf")) {
                    continue;
                }

                let content = match fs::read_to_string(&path) {
                    Ok(c) => c,
                    Err(err) => {
                        if first_error.is_none() {
                            first_error = Some(AppError::io(
                                format!("reading Steam manifest {}", path.display()),
                                err,
                            ));
                        }
                        continue;
                    }
                };

                let Some(manifest) = parse_app_manifest_acf(&content) else {
                    continue;
                };

                if is_steam_runtime_tool(&manifest.app_id, &manifest.name) {
                    continue;
                }

                let install_root = steamapps.join("common").join(&manifest.install_dir);
                let proton_prefix = find_steam_proton_prefix(&lib_root, &manifest.app_id);

                results.push(RawDetectedGame {
                    title: manifest.name,
                    store: StoreKind::Steam,
                    install_root,
                    store_app_id: Some(manifest.app_id),
                    store_build_id: manifest.build_id,
                    proton_prefix,
                    executable: None,
                });
            }
        }

        if results.is_empty() {
            if let Some(err) = first_error {
                return Err(err);
            }
        }

        Ok(results)
    }
}

fn push_unique_library(path: PathBuf, list: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>) {
    let key = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    if seen.insert(key) {
        list.push(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Platform;
    use tempfile::tempdir;

    #[test]
    fn parses_modern_and_windows_escaped_library_folders_vdf() {
        let vdf = r#"
// Steam library folders
"libraryfolders"
{
    "0"
    {
        "path"      "C:\\Program Files (x86)\\Steam"
        "label"     ""
        "apps"
        {
            "1145360"   "123456"
        }
    }
    "1"
    {
        "path"      "D:\\SteamLibrary"
    }
}
"#;
        let libs = parse_library_folders_vdf(vdf);
        assert_eq!(
            libs,
            vec![
                PathBuf::from(r"C:\Program Files (x86)\Steam"),
                PathBuf::from(r"D:\SteamLibrary"),
            ]
        );
    }

    #[test]
    fn parses_legacy_library_folders_vdf() {
        let vdf = r#"
"LibraryFolders"
{
    "TimeNextStatsReport"   "1700000000"
    "ContentStatsID"        "-12345"
    "1"                     "/mnt/Games/SteamLibrary"
    "2"                     "/media/nvme/Steam"
}
"#;
        let libs = parse_library_folders_vdf(vdf);
        assert_eq!(
            libs,
            vec![
                PathBuf::from("/mnt/Games/SteamLibrary"),
                PathBuf::from("/media/nvme/Steam"),
            ]
        );
    }

    #[test]
    fn parses_app_manifest_acf_with_buildid_and_escaped_quotes() {
        let acf = r#"
"AppState"
{
    "appid"         "1145360"
    "name"          "Hades \"Special\""
    "StateFlags"    "4"
    "installdir"    "Hades"
    "buildid"       "15928374"
}
"#;
        let manifest = parse_app_manifest_acf(acf).expect("parse acf");
        assert_eq!(manifest.app_id, "1145360");
        assert_eq!(manifest.name, "Hades \"Special\"");
        assert_eq!(manifest.install_dir, "Hades");
        assert_eq!(manifest.build_id.as_deref(), Some("15928374"));
        assert_eq!(manifest.state_flags, Some(4));
    }

    #[test]
    fn filters_steam_runtime_tools_and_resolves_proton_prefix() {
        let tmp = tempdir().expect("tempdir");
        let steam_root = tmp.path().join("Steam");
        let steamapps = steam_root.join("steamapps");
        let game_dir = steamapps.join("common/Balatro");
        let pfx_dir = steamapps.join("compatdata/2379780/pfx");
        fs::create_dir_all(&game_dir).expect("mkdir game");
        fs::create_dir_all(&pfx_dir).expect("mkdir pfx");

        // Real game
        fs::write(
            steamapps.join("appmanifest_2379780.acf"),
            r#"
"AppState"
{
    "appid" "2379780"
    "name" "Balatro"
    "installdir" "Balatro"
    "buildid" "9876543"
    "StateFlags" "4"
}
"#,
        )
        .expect("write balatro acf");

        // Proton runtime (must be filtered)
        fs::write(
            steamapps.join("appmanifest_1493710.acf"),
            r#"
"AppState"
{
    "appid" "1493710"
    "name" "Proton Experimental"
    "installdir" "Proton - Experimental"
    "StateFlags" "4"
}
"#,
        )
        .expect("write proton acf");

        // Steamworks Common Redistributables (must be filtered by appid 228980)
        fs::write(
            steamapps.join("appmanifest_228980.acf"),
            r#"
"AppState"
{
    "appid" "228980"
    "name" "Steamworks Common Redistributables"
    "installdir" "Steamworks Shared"
    "StateFlags" "4"
}
"#,
        )
        .expect("write redist acf");

        // Steam Linux Runtime (must be filtered)
        fs::write(
            steamapps.join("appmanifest_1628350.acf"),
            r#"
"AppState"
{
    "appid" "1628350"
    "name" "Steam Linux Runtime 3.0 (sniper)"
    "installdir" "SteamLinuxRuntime_sniper"
    "StateFlags" "4"
}
"#,
        )
        .expect("write runtime acf");

        let mut ctx = ScanContext::empty(Platform::Linux);
        ctx.steam_roots.push(steam_root);

        let detected = SteamScanner.scan(&ctx).expect("scan steam");
        assert_eq!(detected.len(), 1);
        assert_eq!(detected[0].title, "Balatro");
        assert_eq!(detected[0].store, StoreKind::Steam);
        assert_eq!(detected[0].store_app_id.as_deref(), Some("2379780"));
        assert_eq!(detected[0].store_build_id.as_deref(), Some("9876543"));
        assert_eq!(detected[0].install_root, game_dir);
        assert_eq!(detected[0].proton_prefix, Some(pfx_dir));
    }

    #[cfg(unix)]
    #[test]
    fn deduplicates_symlinked_steam_roots() {
        use std::os::unix::fs::symlink;

        let tmp = tempdir().expect("tempdir");
        let real_steam = tmp.path().join(".local/share/Steam");
        let link_steam = tmp.path().join(".steam/steam");
        let steamapps = real_steam.join("steamapps");
        fs::create_dir_all(steamapps.join("common/Hades")).expect("mkdir hades");
        fs::create_dir_all(tmp.path().join(".steam")).expect("mkdir .steam");
        symlink(&real_steam, &link_steam).expect("symlink steam");

        fs::write(
            steamapps.join("appmanifest_1145360.acf"),
            r#"
"AppState"
{
    "appid" "1145360"
    "name" "Hades"
    "installdir" "Hades"
    "buildid" "1001"
}
"#,
        )
        .expect("write acf");

        let mut ctx = ScanContext::empty(Platform::Linux);
        ctx.steam_roots.push(real_steam);
        ctx.steam_roots.push(link_steam);

        let detected = SteamScanner.scan(&ctx).expect("scan steam");
        assert_eq!(detected.len(), 1);
    }
}
