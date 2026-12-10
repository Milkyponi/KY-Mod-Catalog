//! Multi-store game scanner orchestrator, deduplicator, and catalog matcher.
//!
//! Coordinates Steam, Epic, Heroic, GOG, Faugus Launcher, Lutris, optional
//! experimental Xbox probing, and manually registered game directories.

pub mod epic;
pub mod faugus;
pub mod gog;
pub mod lutris;
pub mod manual;
pub mod proton;
pub mod steam;

use crate::core::config::Platform;
use crate::core::error::AppResult;
use crate::core::models::{
    Catalog, CatalogGame, DetectedGame, ManualGameEntry, ScannerConfig, StoreKind,
};
use crate::scanner::epic::{EpicScanner, HeroicScanner};
use crate::scanner::faugus::FaugusScanner;
use crate::scanner::gog::GogScanner;
use crate::scanner::lutris::LutrisScanner;
use crate::scanner::manual::check_fingerprints;
use crate::scanner::steam::SteamScanner;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Internal pre-matching representation emitted by each `GameStoreScanner`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawDetectedGame {
    pub title: String,
    pub store: StoreKind,
    pub install_root: PathBuf,
    pub store_app_id: Option<String>,
    pub store_build_id: Option<String>,
    pub proton_prefix: Option<PathBuf>,
    pub executable: Option<PathBuf>,
}

/// Trait implemented by every game store / launcher scanner backend.
pub trait GameStoreScanner {
    /// Short identifier used in diagnostics and warnings (e.g., `"steam"`).
    fn name(&self) -> &'static str;

    /// Store classification for games emitted by this scanner.
    fn store_kind(&self) -> StoreKind;

    /// Scans the configured directories in `ctx` and returns discovered installs.
    fn scan(&self, ctx: &ScanContext) -> AppResult<Vec<RawDetectedGame>>;
}

/// Injectable filesystem roots for deterministic, cross-OS unit testing and
/// runtime host scanning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanContext {
    pub platform: Platform,
    pub steam_roots: Vec<PathBuf>,
    pub epic_manifest_dirs: Vec<PathBuf>,
    pub heroic_config_dirs: Vec<PathBuf>,
    pub faugus_data_dirs: Vec<PathBuf>,
    pub gog_roots: Vec<PathBuf>,
    pub lutris_data_dirs: Vec<PathBuf>,
    pub xbox_roots: Vec<PathBuf>,
}

impl ScanContext {
    /// Creates an empty `ScanContext` with no search paths (ideal for unit tests).
    pub fn empty(platform: Platform) -> Self {
        Self {
            platform,
            steam_roots: Vec::new(),
            epic_manifest_dirs: Vec::new(),
            heroic_config_dirs: Vec::new(),
            faugus_data_dirs: Vec::new(),
            gog_roots: Vec::new(),
            lutris_data_dirs: Vec::new(),
            xbox_roots: Vec::new(),
        }
    }

    /// Builds standard search roots for `platform` using an injected `home_dir`
    /// and environment variable lookup function.
    pub fn from_host<F>(platform: Platform, home_dir: Option<&Path>, env_lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let mut ctx = Self::empty(platform);

        if let Some(steam_override) = env_lookup("STEAM_PATH")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            ctx.steam_roots.push(PathBuf::from(steam_override));
        }

        match platform {
            Platform::Linux => {
                if let Some(home) = home_dir {
                    ctx.steam_roots.push(home.join(".local/share/Steam"));
                    ctx.steam_roots.push(home.join(".steam/steam"));
                    ctx.steam_roots
                        .push(home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"));

                    ctx.heroic_config_dirs.push(home.join(".config/heroic"));
                    ctx.heroic_config_dirs.push(
                        home.join(".var/app/com.heroicgameslauncher.hgl/config/heroic"),
                    );

                    ctx.faugus_data_dirs
                        .push(home.join(".local/share/faugus-launcher"));
                    ctx.faugus_data_dirs.push(
                        home.join(".var/app/io.github.Faugus.faugus-launcher/data/faugus-launcher"),
                    );

                    ctx.lutris_data_dirs.push(home.join(".local/share/lutris"));
                }
            }
            Platform::Windows => {
                ctx.steam_roots
                    .push(PathBuf::from(r"C:\Program Files (x86)\Steam"));
                ctx.steam_roots
                    .push(PathBuf::from(r"C:\Program Files\Steam"));

                let program_data = env_lookup("PROGRAMDATA")
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| r"C:\ProgramData".to_string());
                ctx.epic_manifest_dirs.push(
                    PathBuf::from(program_data)
                        .join("Epic")
                        .join("EpicGamesLauncher")
                        .join("Data")
                        .join("Manifests"),
                );

                ctx.gog_roots
                    .push(PathBuf::from(r"C:\Program Files (x86)\GOG Galaxy\Games"));
                ctx.gog_roots.push(PathBuf::from(r"C:\GOG Games"));

                ctx.xbox_roots.push(PathBuf::from(r"C:\XboxGames"));
                ctx.xbox_roots.push(PathBuf::from(r"D:\XboxGames"));
            }
        }

        ctx
    }

    /// Builds a `ScanContext` for the current running host OS and environment.
    pub fn from_current_host() -> Self {
        let platform = Platform::current();
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        Self::from_host(platform, home.as_deref(), |k| std::env::var(k).ok())
    }
}

/// Non-fatal warning recorded when an individual scanner encounters an error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanWarning {
    pub scanner: String,
    pub message: String,
}

/// Aggregated output returned by `scan_library`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanOutput {
    pub games: Vec<DetectedGame>,
    pub warnings: Vec<ScanWarning>,
}

/// Experimental Windows Xbox Games folder prober (`C:\XboxGames\<Title>\Content`).
#[derive(Debug, Default)]
struct XboxScanner;

impl GameStoreScanner for XboxScanner {
    fn name(&self) -> &'static str {
        "xbox"
    }

    fn store_kind(&self) -> StoreKind {
        StoreKind::Xbox
    }

    fn scan(&self, ctx: &ScanContext) -> AppResult<Vec<RawDetectedGame>> {
        let mut results = Vec::new();
        for root in &ctx.xbox_roots {
            if !root.is_dir() {
                continue;
            }
            let Ok(entries) = fs::read_dir(root) else {
                continue;
            };
            for entry_res in entries {
                let Ok(entry) = entry_res else {
                    continue;
                };
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let content_dir = path.join("Content");
                if !content_dir.is_dir() {
                    continue;
                }
                let title = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Unknown Xbox Game")
                    .to_string();
                results.push(RawDetectedGame {
                    title,
                    store: StoreKind::Xbox,
                    install_root: content_dir,
                    store_app_id: None,
                    store_build_id: None,
                    proton_prefix: None,
                    executable: None,
                });
            }
        }
        Ok(results)
    }
}

/// Runs all enabled game scanners, appends manually registered folders,
/// deduplicates installations by canonicalized `install_root`, and matches
/// each game against `catalog.games` (by Store AppID first, then fingerprint).
///
/// A failing or corrupt launcher never aborts the scan — its error is recorded
/// in `ScanOutput.warnings` and remaining scanners still run.
pub fn scan_library(
    ctx: &ScanContext,
    config: &ScannerConfig,
    manual_games: &[ManualGameEntry],
    catalog: &Catalog,
) -> ScanOutput {
    let mut scanners: Vec<Box<dyn GameStoreScanner>> = Vec::new();
    if config.steam {
        scanners.push(Box::new(SteamScanner));
    }
    if config.epic {
        scanners.push(Box::new(EpicScanner));
    }
    if config.heroic {
        scanners.push(Box::new(HeroicScanner));
    }
    if config.gog {
        scanners.push(Box::new(GogScanner));
    }
    if config.faugus {
        scanners.push(Box::new(FaugusScanner));
    }
    if config.lutris {
        scanners.push(Box::new(LutrisScanner));
    }
    if config.xbox_experimental {
        scanners.push(Box::new(XboxScanner));
    }

    let mut raw_games = Vec::new();
    let mut warnings = Vec::new();

    for scanner in scanners {
        match scanner.scan(ctx) {
            Ok(found) => raw_games.extend(found),
            Err(err) => warnings.push(ScanWarning {
                scanner: scanner.name().to_string(),
                message: err.to_string(),
            }),
        }
    }

    // Append manually registered folders after store scanners so store metadata
    // takes precedence when both point to the same canonical install directory.
    for entry in manual_games {
        let install_root = PathBuf::from(&entry.install_root);
        let fallback_title = catalog
            .games
            .iter()
            .find(|g| g.id == entry.game_id)
            .map(|g| g.title.clone())
            .or_else(|| {
                install_root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| entry.game_id.clone());

        raw_games.push(RawDetectedGame {
            title: fallback_title,
            store: StoreKind::Manual,
            install_root,
            store_app_id: Some(entry.game_id.clone()),
            store_build_id: None,
            proton_prefix: entry
                .proton_prefix
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
            executable: None,
        });
    }

    let mut seen_roots: HashSet<PathBuf> = HashSet::new();
    let mut detected_games = Vec::new();

    for raw in raw_games {
        let dedup_key = canonical_or_lexical(&raw.install_root);
        if !seen_roots.insert(dedup_key.clone()) {
            continue;
        }

        let matched = match_catalog_game(&raw, catalog);
        let (game_id, title, verified_fingerprint) = match matched {
            Some(catalog_game) => {
                let verified = check_fingerprints(&raw.install_root, &catalog_game.fingerprints);
                (catalog_game.id.clone(), catalog_game.title.clone(), verified)
            }
            None => {
                let slug = slugify(&raw.title);
                (format!("unlisted:{slug}"), raw.title.clone(), false)
            }
        };

        let install_root_str = if raw.install_root.exists() {
            dedup_key.to_string_lossy().into_owned()
        } else {
            raw.install_root.to_string_lossy().into_owned()
        };

        detected_games.push(DetectedGame {
            game_id,
            title,
            store: raw.store,
            install_root: install_root_str,
            store_app_id: raw.store_app_id,
            store_build_id: raw.store_build_id,
            proton_prefix: raw
                .proton_prefix
                .map(|p| p.to_string_lossy().into_owned()),
            verified_fingerprint,
        });
    }

    ScanOutput {
        games: detected_games,
        warnings,
    }
}

fn match_catalog_game<'a>(raw: &RawDetectedGame, catalog: &'a Catalog) -> Option<&'a CatalogGame> {
    // 1. Highest priority: Store AppID match (or catalog ID for Manual entries).
    if let Some(ref app_id) = raw.store_app_id {
        if let Some(game) = catalog.games.iter().find(|g| store_id_matches(raw.store, app_id, g)) {
            return Some(game);
        }
    }

    // 2. Fallback: case-insensitive fingerprint match on disk.
    catalog
        .games
        .iter()
        .find(|g| check_fingerprints(&raw.install_root, &g.fingerprints))
}

fn store_id_matches(store: StoreKind, app_id: &str, game: &CatalogGame) -> bool {
    match store {
        StoreKind::Steam => game.store_ids.steam.as_deref() == Some(app_id),
        StoreKind::Epic => game.store_ids.epic.as_deref() == Some(app_id),
        StoreKind::Gog => game.store_ids.gog.as_deref() == Some(app_id),
        StoreKind::Xbox => game.store_ids.xbox.as_deref() == Some(app_id),
        StoreKind::Heroic => {
            game.store_ids.epic.as_deref() == Some(app_id)
                || game.store_ids.gog.as_deref() == Some(app_id)
        }
        StoreKind::Manual => game.id == app_id,
        StoreKind::Faugus | StoreKind::Lutris => false,
    }
}

fn canonical_or_lexical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| lexical_normalize(path))
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Converts a game title into a lowercase URL/ID-safe slug for `unlisted:<slug>`.
pub fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;

    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }

    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "unknown".to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::{
        GameFingerprints, InstallStrategy, ModCoverage, ModSpec, PlatformHints, StoreIds,
    };
    use std::collections::{BTreeMap, HashMap};
    use tempfile::tempdir;

    fn env_from(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |key: &str| map.get(key).cloned()
    }

    fn make_catalog_game(
        id: &str,
        title: &str,
        store_ids: StoreIds,
        required_files: &[&str],
    ) -> CatalogGame {
        CatalogGame {
            id: id.to_string(),
            title: title.to_string(),
            developer: "Dev".to_string(),
            cover_image: "https://example.com/c.webp".to_string(),
            tags: vec![],
            store_ids,
            fingerprints: GameFingerprints {
                required_files: required_files.iter().map(|s| (*s).to_string()).collect(),
                process_names: vec![],
            },
            mod_spec: ModSpec {
                version: "1.0.0".to_string(),
                released_at: "2026-12-09".to_string(),
                author: "Milky".to_string(),
                coverage: ModCoverage {
                    percent: 100,
                    dialogue_lang: "Bahasa Indonesia".to_string(),
                    ui_lang: "English".to_string(),
                    summary: "Full".to_string(),
                },
                strategy: InstallStrategy::FileReplace,
                download_url: "https://github.com/Milkyponi/x/releases/download/v1/x.zip"
                    .to_string(),
                archive_size_bytes: 100,
                archive_sha256: "a".repeat(64),
                strip_prefix: String::new(),
                target_subdir: String::new(),
                exclude_files: vec![],
                appdata_subdir: None,
                patch_entries: vec![],
                target_wad: None,
                variants: vec![],
                known_vanilla_hashes: BTreeMap::new(),
                previous_mod_hashes: BTreeMap::new(),
                conflict_rules: vec![],
                platform_hints: PlatformHints::default(),
                steam_workshop_url: None,
                changelog: vec![],
            },
        }
    }

    #[test]
    fn scan_context_from_host_builds_linux_and_windows_roots() {
        let linux_ctx = ScanContext::from_host(
            Platform::Linux,
            Some(Path::new("/home/tester")),
            env_from(&[("STEAM_PATH", "/custom/steam")]),
        );
        assert_eq!(linux_ctx.steam_roots[0], PathBuf::from("/custom/steam"));
        assert!(linux_ctx
            .steam_roots
            .contains(&PathBuf::from("/home/tester/.local/share/Steam")));
        assert!(linux_ctx
            .faugus_data_dirs
            .contains(&PathBuf::from("/home/tester/.local/share/faugus-launcher")));
        assert!(linux_ctx
            .heroic_config_dirs
            .contains(&PathBuf::from("/home/tester/.config/heroic")));
        assert!(linux_ctx
            .lutris_data_dirs
            .contains(&PathBuf::from("/home/tester/.local/share/lutris")));

        let win_ctx = ScanContext::from_host(
            Platform::Windows,
            None,
            env_from(&[("PROGRAMDATA", r"D:\ProgramData")]),
        );
        assert!(win_ctx
            .steam_roots
            .contains(&PathBuf::from(r"C:\Program Files (x86)\Steam")));
        assert!(win_ctx.epic_manifest_dirs[0]
            .to_string_lossy()
            .contains(r"D:\ProgramData"));
        assert!(win_ctx
            .gog_roots
            .contains(&PathBuf::from(r"C:\Program Files (x86)\GOG Galaxy\Games")));
        assert!(win_ctx.xbox_roots.contains(&PathBuf::from(r"C:\XboxGames")));
    }

    #[test]
    fn scan_library_orchestrates_toggles_dedup_warnings_and_catalog_matching() {
        let tmp = tempdir().expect("tempdir");

        // 1. Steam library with a catalog-matched game (Hades) AND an unlisted game
        let steam_root = tmp.path().join("Steam");
        let steamapps = steam_root.join("steamapps");
        let hades_dir = steamapps.join("common/Hades");
        let unlisted_dir = steamapps.join("common/Super Indie 2026!");
        fs::create_dir_all(hades_dir.join("content/text/en")).expect("mkdir hades");
        fs::write(hades_dir.join("content/text/en/HelpText.en.sjson"), b"{}").expect("write fp");
        fs::create_dir_all(&unlisted_dir).expect("mkdir unlisted");

        fs::write(
            steamapps.join("appmanifest_1145360.acf"),
            r#""AppState" { "appid" "1145360" "name" "Hades" "installdir" "Hades" "buildid" "777" }"#,
        )
        .expect("write hades acf");
        fs::write(
            steamapps.join("appmanifest_999000.acf"),
            r#""AppState" { "appid" "999000" "name" "Super Indie 2026!" "installdir" "Super Indie 2026!" }"#,
        )
        .expect("write unlisted acf");

        // 2. Corrupt Faugus games.json -> must produce non-fatal warning without aborting scan!
        let faugus_dir = tmp.path().join("faugus");
        fs::create_dir_all(&faugus_dir).expect("mkdir faugus");
        fs::write(faugus_dir.join("games.json"), "{ BROKEN JSON ").expect("write broken faugus");

        // 3. GOG game disabled via ScannerConfig toggle
        let gog_root = tmp.path().join("GOG");
        let gog_game = gog_root.join("Witcher3");
        fs::create_dir_all(&gog_game).expect("mkdir gog");
        fs::write(
            gog_game.join("goggame-1495134320.info"),
            r#"{ "gameId": "1495134320", "name": "The Witcher 3" }"#,
        )
        .expect("write gog info");

        // 4. Manual game pointing to same Hades dir (must be deduplicated!)
        //    plus a second manual game matched purely by fingerprint
        let balatro_dir = tmp.path().join("ManualBalatro");
        fs::create_dir_all(&balatro_dir).expect("mkdir balatro");
        fs::write(balatro_dir.join("balatro.exe"), b"MZ").expect("write balatro exe");

        let manual_games = vec![
            ManualGameEntry {
                game_id: "hades".to_string(),
                install_root: hades_dir.to_string_lossy().into_owned(),
                proton_prefix: None,
                added_at: None,
            },
            ManualGameEntry {
                game_id: "custom-unknown-id".to_string(),
                install_root: balatro_dir.to_string_lossy().into_owned(),
                proton_prefix: Some("/pfx/balatro".to_string()),
                added_at: None,
            },
        ];

        let catalog = Catalog {
            schema_version: 1,
            catalog_version: "1.0.0".to_string(),
            updated_at: "2026-12-09T00:00:00Z".to_string(),
            min_app_version: "0.1.0".to_string(),
            request_endpoint: None,
            games: vec![
                make_catalog_game(
                    "hades",
                    "Hades",
                    StoreIds {
                        steam: Some("1145360".to_string()),
                        ..StoreIds::default()
                    },
                    &["Content/Text/en/HelpText.en.sjson"],
                ),
                make_catalog_game(
                    "balatro",
                    "Balatro",
                    StoreIds::default(),
                    &["Balatro.exe"],
                ),
            ],
        };

        let mut ctx = ScanContext::empty(Platform::Linux);
        ctx.steam_roots.push(steam_root);
        ctx.faugus_data_dirs.push(faugus_dir);
        ctx.gog_roots.push(gog_root);

        let cfg = ScannerConfig {
            gog: false, // disabled scanner should not run
            ..ScannerConfig::default()
        };

        let output = scan_library(&ctx, &cfg, &manual_games, &catalog);

        // Faugus failure recorded as non-fatal warning
        assert_eq!(output.warnings.len(), 1);
        assert_eq!(output.warnings[0].scanner, "faugus");

        // 3 unique games: Hades (Steam, deduped with manual), Super Indie (unlisted), Balatro (manual fingerprint)
        // GOG Witcher 3 was skipped because cfg.gog == false.
        assert_eq!(output.games.len(), 3);

        let hades = output
            .games
            .iter()
            .find(|g| g.game_id == "hades")
            .expect("hades detected");
        assert_eq!(hades.store, StoreKind::Steam);
        assert_eq!(hades.store_build_id.as_deref(), Some("777"));
        assert!(hades.verified_fingerprint);

        let unlisted = output
            .games
            .iter()
            .find(|g| g.game_id == "unlisted:super-indie-2026")
            .expect("unlisted detected");
        assert_eq!(unlisted.title, "Super Indie 2026!");
        assert!(!unlisted.verified_fingerprint);

        let balatro = output
            .games
            .iter()
            .find(|g| g.game_id == "balatro")
            .expect("balatro matched via fingerprint");
        assert_eq!(balatro.store, StoreKind::Manual);
        assert_eq!(balatro.proton_prefix.as_deref(), Some("/pfx/balatro"));
        assert!(balatro.verified_fingerprint);
    }

    #[test]
    fn slugify_generates_clean_ids() {
        assert_eq!(slugify("The Witcher 3: Wild Hunt"), "the-witcher-3-wild-hunt");
        assert_eq!(slugify("  Hades II (Early Access)! "), "hades-ii-early-access");
        assert_eq!(slugify("!!!"), "unknown");
    }
}
