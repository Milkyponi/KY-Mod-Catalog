//! Epic Games Launcher (Windows `.item` manifests) and Heroic Games Launcher
//! (Linux Legendary / GOG / Sideload JSON + `GamesConfig` Wine prefix) scanners.

use crate::core::error::{AppError, AppResult};
use crate::core::models::StoreKind;
use crate::scanner::{GameStoreScanner, RawDetectedGame, ScanContext};
use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Scanner for Windows Epic Games Launcher `.item` manifests.
#[derive(Debug, Default)]
pub struct EpicScanner;

/// Scanner for Linux Heroic Games Launcher (Epic/Legendary, GOG, and Sideload).
#[derive(Debug, Default)]
pub struct HeroicScanner;

// ---------------------------------------------------------------------------
// Windows Epic Games Launcher (`.item` JSON)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct EpicItemManifest {
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    catalog_item_id: Option<String>,
    #[serde(default)]
    app_name: Option<String>,
    #[serde(default)]
    main_game_app_name: Option<String>,
    #[serde(default)]
    install_location: Option<String>,
    #[serde(default)]
    app_version_string: Option<String>,
    #[serde(default)]
    launch_executable: Option<String>,
    #[serde(default, rename = "bIsIncompleteInstall")]
    is_incomplete_install: Option<bool>,
}

impl GameStoreScanner for EpicScanner {
    fn name(&self) -> &'static str {
        "epic"
    }

    fn store_kind(&self) -> StoreKind {
        StoreKind::Epic
    }

    fn scan(&self, ctx: &ScanContext) -> AppResult<Vec<RawDetectedGame>> {
        let mut results = Vec::new();
        let mut first_error: Option<AppError> = None;

        for manifest_dir in &ctx.epic_manifest_dirs {
            if !manifest_dir.is_dir() {
                continue;
            }

            let entries = match fs::read_dir(manifest_dir) {
                Ok(rd) => rd,
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(AppError::io(
                            format!("reading Epic manifests dir {}", manifest_dir.display()),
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
                let is_item = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("item"));
                if !is_item {
                    continue;
                }

                match parse_epic_item_file(&path) {
                    Ok(Some(game)) => results.push(game),
                    Ok(None) => {}
                    Err(err) => {
                        if first_error.is_none() {
                            first_error = Some(err);
                        }
                    }
                }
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

/// Parses a single Epic Games Launcher `.item` manifest file.
///
/// Returns `Ok(None)` for incomplete installs and DLC items.
pub fn parse_epic_item_file(item_path: &Path) -> AppResult<Option<RawDetectedGame>> {
    let content = fs::read_to_string(item_path).map_err(|err| {
        AppError::io(format!("reading Epic manifest {}", item_path.display()), err)
    })?;

    let manifest: EpicItemManifest =
        serde_json::from_str(&content).map_err(|err| AppError::ConfigParse {
            path: item_path.display().to_string(),
            detail: err.to_string(),
        })?;

    if manifest.is_incomplete_install == Some(true) {
        return Ok(None);
    }

    let app_name = non_empty(manifest.app_name.as_deref());
    let main_game = non_empty(manifest.main_game_app_name.as_deref());
    if let (Some(app), Some(main)) = (app_name, main_game) {
        if app != main {
            return Ok(None);
        }
    }

    let Some(install_loc) = non_empty(manifest.install_location.as_deref()) else {
        return Ok(None);
    };

    let install_root = PathBuf::from(install_loc);
    let title = non_empty(manifest.display_name.as_deref())
        .or(app_name)
        .map(str::to_string)
        .unwrap_or_else(|| "Unknown Epic Game".to_string());

    let store_app_id = app_name
        .or_else(|| non_empty(manifest.catalog_item_id.as_deref()))
        .map(str::to_string);

    let store_build_id = non_empty(manifest.app_version_string.as_deref()).map(str::to_string);

    let executable = non_empty(manifest.launch_executable.as_deref())
        .map(|exe| install_root.join(exe.replace('\\', "/")));

    Ok(Some(RawDetectedGame {
        title,
        store: StoreKind::Epic,
        install_root,
        store_app_id,
        store_build_id,
        proton_prefix: None,
        executable,
    }))
}

// ---------------------------------------------------------------------------
// Linux Heroic Games Launcher
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct LegendaryInstalledEntry {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    install_path: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    is_dlc: bool,
    #[serde(default)]
    executable: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HeroicGogInstalledFile {
    #[serde(default)]
    installed: Vec<HeroicGogInstalledEntry>,
}

#[derive(Debug, Deserialize)]
struct HeroicGogInstalledEntry {
    #[serde(default, rename = "appName")]
    app_name: Option<String>,
    #[serde(default)]
    install_path: Option<String>,
    #[serde(default)]
    version: Option<String>,
    #[serde(default)]
    is_dlc: bool,
}

#[derive(Debug, Deserialize)]
struct HeroicGogLibraryFile {
    #[serde(default)]
    games: Vec<HeroicGogLibraryEntry>,
}

#[derive(Debug, Deserialize)]
struct HeroicGogLibraryEntry {
    #[serde(default)]
    app_name: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HeroicSideloadFile {
    #[serde(default)]
    games: Vec<HeroicSideloadEntry>,
}

#[derive(Debug, Deserialize)]
struct HeroicSideloadEntry {
    #[serde(default)]
    app_name: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    folder_name: Option<String>,
    #[serde(default)]
    is_installed: Option<bool>,
    #[serde(default)]
    install: Option<HeroicSideloadInstall>,
}

#[derive(Debug, Deserialize)]
struct HeroicSideloadInstall {
    #[serde(default)]
    executable: Option<String>,
    #[serde(default)]
    is_dlc: bool,
}

impl GameStoreScanner for HeroicScanner {
    fn name(&self) -> &'static str {
        "heroic"
    }

    fn store_kind(&self) -> StoreKind {
        StoreKind::Heroic
    }

    fn scan(&self, ctx: &ScanContext) -> AppResult<Vec<RawDetectedGame>> {
        let mut results = Vec::new();
        let mut first_error: Option<AppError> = None;

        for heroic_dir in &ctx.heroic_config_dirs {
            if !heroic_dir.is_dir() {
                continue;
            }

            if let Err(err) = scan_heroic_legendary(heroic_dir, &mut results) {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
            if let Err(err) = scan_heroic_gog(heroic_dir, &mut results) {
                if first_error.is_none() {
                    first_error = Some(err);
                }
            }
            if let Err(err) = scan_heroic_sideload(heroic_dir, &mut results) {
                if first_error.is_none() {
                    first_error = Some(err);
                }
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

fn scan_heroic_legendary(heroic_dir: &Path, out: &mut Vec<RawDetectedGame>) -> AppResult<()> {
    let installed_path = heroic_dir.join("legendaryConfig/legendary/installed.json");
    if !installed_path.is_file() {
        return Ok(());
    }

    let content = fs::read_to_string(&installed_path).map_err(|err| {
        AppError::io(
            format!("reading Heroic legendary installed.json {}", installed_path.display()),
            err,
        )
    })?;

    let map: HashMap<String, LegendaryInstalledEntry> =
        serde_json::from_str(&content).map_err(|err| AppError::ConfigParse {
            path: installed_path.display().to_string(),
            detail: err.to_string(),
        })?;

    for (app_name, entry) in map {
        if entry.is_dlc {
            continue;
        }
        let Some(install_path) = non_empty(entry.install_path.as_deref()) else {
            continue;
        };
        let install_root = PathBuf::from(install_path);
        let title = non_empty(entry.title.as_deref())
            .map(str::to_string)
            .unwrap_or_else(|| app_name.clone());
        let proton_prefix = read_heroic_wine_prefix(heroic_dir, &app_name);
        let executable = non_empty(entry.executable.as_deref())
            .map(|e| install_root.join(e.replace('\\', "/")));

        out.push(RawDetectedGame {
            title,
            store: StoreKind::Heroic,
            install_root,
            store_app_id: Some(app_name),
            store_build_id: non_empty(entry.version.as_deref()).map(str::to_string),
            proton_prefix,
            executable,
        });
    }

    Ok(())
}

fn scan_heroic_gog(heroic_dir: &Path, out: &mut Vec<RawDetectedGame>) -> AppResult<()> {
    let installed_path = heroic_dir.join("gog_store/installed.json");
    if !installed_path.is_file() {
        return Ok(());
    }

    let content = fs::read_to_string(&installed_path).map_err(|err| {
        AppError::io(
            format!("reading Heroic gog_store installed.json {}", installed_path.display()),
            err,
        )
    })?;

    let parsed: HeroicGogInstalledFile =
        serde_json::from_str(&content).map_err(|err| AppError::ConfigParse {
            path: installed_path.display().to_string(),
            detail: err.to_string(),
        })?;

    let title_map = load_heroic_gog_titles(heroic_dir);

    for entry in parsed.installed {
        if entry.is_dlc {
            continue;
        }
        let Some(install_path) = non_empty(entry.install_path.as_deref()) else {
            continue;
        };
        let install_root = PathBuf::from(install_path);
        let app_name = non_empty(entry.app_name.as_deref()).map(str::to_string);
        let title = app_name
            .as_ref()
            .and_then(|id| title_map.get(id).cloned())
            .or_else(|| {
                install_root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "Unknown Heroic GOG Game".to_string());

        let proton_prefix = app_name
            .as_deref()
            .and_then(|id| read_heroic_wine_prefix(heroic_dir, id));

        out.push(RawDetectedGame {
            title,
            store: StoreKind::Heroic,
            install_root,
            store_app_id: app_name,
            store_build_id: non_empty(entry.version.as_deref()).map(str::to_string),
            proton_prefix,
            executable: None,
        });
    }

    Ok(())
}

fn load_heroic_gog_titles(heroic_dir: &Path) -> HashMap<String, String> {
    let library_path = heroic_dir.join("gog_store/library.json");
    let Ok(content) = fs::read_to_string(&library_path) else {
        return HashMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<HeroicGogLibraryFile>(&content) else {
        return HashMap::new();
    };
    parsed
        .games
        .into_iter()
        .filter_map(|g| {
            let app = non_empty(g.app_name.as_deref())?.to_string();
            let title = non_empty(g.title.as_deref())?.to_string();
            Some((app, title))
        })
        .collect()
}

fn scan_heroic_sideload(heroic_dir: &Path, out: &mut Vec<RawDetectedGame>) -> AppResult<()> {
    let library_path = heroic_dir.join("sideload_apps/library.json");
    if !library_path.is_file() {
        return Ok(());
    }

    let content = fs::read_to_string(&library_path).map_err(|err| {
        AppError::io(
            format!("reading Heroic sideload library.json {}", library_path.display()),
            err,
        )
    })?;

    let parsed: HeroicSideloadFile =
        serde_json::from_str(&content).map_err(|err| AppError::ConfigParse {
            path: library_path.display().to_string(),
            detail: err.to_string(),
        })?;

    for entry in parsed.games {
        if entry.is_installed == Some(false) {
            continue;
        }
        if entry.install.as_ref().is_some_and(|i| i.is_dlc) {
            continue;
        }

        let exe = entry
            .install
            .as_ref()
            .and_then(|i| non_empty(i.executable.as_deref()))
            .map(PathBuf::from);

        let install_root = if let Some(folder) = non_empty(entry.folder_name.as_deref()) {
            PathBuf::from(folder)
        } else if let Some(ref exe_path) = exe {
            exe_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| exe_path.clone())
        } else {
            continue;
        };

        let app_name = non_empty(entry.app_name.as_deref()).map(str::to_string);
        let title = non_empty(entry.title.as_deref())
            .map(str::to_string)
            .or_else(|| app_name.clone())
            .unwrap_or_else(|| "Unknown Sideload Game".to_string());

        let proton_prefix = app_name
            .as_deref()
            .and_then(|id| read_heroic_wine_prefix(heroic_dir, id));

        out.push(RawDetectedGame {
            title,
            store: StoreKind::Heroic,
            install_root,
            store_app_id: app_name,
            store_build_id: None,
            proton_prefix,
            executable: exe,
        });
    }

    Ok(())
}

/// Reads `winePrefix` from `<heroic_dir>/GamesConfig/<app_name>.json`.
///
/// Supports both nested `{ "<app_name>": { "winePrefix": "..." } }` and flat
/// `{ "winePrefix": "..." }` Heroic config layouts.
pub fn read_heroic_wine_prefix(heroic_dir: &Path, app_name: &str) -> Option<PathBuf> {
    let cfg_path = heroic_dir
        .join("GamesConfig")
        .join(format!("{app_name}.json"));
    let content = fs::read_to_string(&cfg_path).ok()?;
    let json: serde_json::Value = serde_json::from_str(&content).ok()?;

    let prefix_str = json
        .get(app_name)
        .and_then(|v| v.get("winePrefix"))
        .and_then(|v| v.as_str())
        .or_else(|| json.get("winePrefix").and_then(|v| v.as_str()));

    non_empty(prefix_str).map(PathBuf::from)
}

fn non_empty(val: Option<&str>) -> Option<&str> {
    val.map(str::trim).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Platform;
    use tempfile::tempdir;

    #[test]
    fn scans_windows_epic_items_skipping_incomplete_and_dlc() {
        let tmp = tempdir().expect("tempdir");
        let manifests = tmp.path().join("Manifests");
        fs::create_dir_all(&manifests).expect("mkdir manifests");

        // Valid main game
        fs::write(
            manifests.join("hades.item"),
            r#"{
                "DisplayName": "Hades",
                "AppName": "Min",
                "MainGameAppName": "Min",
                "CatalogItemId": "cat-hades",
                "InstallLocation": "C:\\Games\\Hades",
                "AppVersionString": "1.38290",
                "LaunchExecutable": "x64\\Hades.exe",
                "bIsIncompleteInstall": false
            }"#,
        )
        .expect("write main item");

        // Incomplete install (skip)
        fs::write(
            manifests.join("incomplete.item"),
            r#"{
                "DisplayName": "Incomplete Game",
                "AppName": "IncApp",
                "MainGameAppName": "IncApp",
                "InstallLocation": "C:\\Games\\Inc",
                "bIsIncompleteInstall": true
            }"#,
        )
        .expect("write incomplete item");

        // DLC item (MainGameAppName != AppName -> skip)
        fs::write(
            manifests.join("dlc.item"),
            r#"{
                "DisplayName": "Hades Soundtrack",
                "AppName": "MinSoundtrack",
                "MainGameAppName": "Min",
                "InstallLocation": "C:\\Games\\Hades\\OST",
                "bIsIncompleteInstall": false
            }"#,
        )
        .expect("write dlc item");

        let mut ctx = ScanContext::empty(Platform::Windows);
        ctx.epic_manifest_dirs.push(manifests);

        let detected = EpicScanner.scan(&ctx).expect("scan epic");
        assert_eq!(detected.len(), 1);
        assert_eq!(detected[0].title, "Hades");
        assert_eq!(detected[0].store, StoreKind::Epic);
        assert_eq!(detected[0].store_app_id.as_deref(), Some("Min"));
        assert_eq!(detected[0].store_build_id.as_deref(), Some("1.38290"));
        assert_eq!(detected[0].install_root, PathBuf::from(r"C:\Games\Hades"));
        assert_eq!(
            detected[0].executable,
            Some(PathBuf::from(r"C:\Games\Hades").join("x64/Hades.exe"))
        );
    }

    #[test]
    fn scans_heroic_legendary_gog_sideload_and_resolves_wine_prefix() {
        let tmp = tempdir().expect("tempdir");
        let heroic = tmp.path().join("heroic");
        fs::create_dir_all(heroic.join("legendaryConfig/legendary")).expect("mkdir legendary");
        fs::create_dir_all(heroic.join("gog_store")).expect("mkdir gog_store");
        fs::create_dir_all(heroic.join("sideload_apps")).expect("mkdir sideload");
        fs::create_dir_all(heroic.join("GamesConfig")).expect("mkdir GamesConfig");

        // Legendary (Epic)
        fs::write(
            heroic.join("legendaryConfig/legendary/installed.json"),
            r#"{
                "Min": {
                    "title": "Hades",
                    "install_path": "/games/Hades",
                    "version": "1.38",
                    "is_dlc": false,
                    "executable": "x64/Hades.exe"
                },
                "MinDLC": {
                    "title": "Hades OST",
                    "install_path": "/games/HadesOST",
                    "is_dlc": true
                }
            }"#,
        )
        .expect("write legendary");

        // GOG Store + library.json
        fs::write(
            heroic.join("gog_store/installed.json"),
            r#"{
                "installed": [
                    {
                        "appName": "1495134320",
                        "install_path": "/games/Witcher3",
                        "version": "4.04",
                        "is_dlc": false
                    }
                ]
            }"#,
        )
        .expect("write gog installed");
        fs::write(
            heroic.join("gog_store/library.json"),
            r#"{
                "games": [
                    { "app_name": "1495134320", "title": "The Witcher 3" }
                ]
            }"#,
        )
        .expect("write gog library");

        // Sideload
        fs::write(
            heroic.join("sideload_apps/library.json"),
            r#"{
                "games": [
                    {
                        "app_name": "balatro-side",
                        "title": "Balatro",
                        "folder_name": "/games/Balatro",
                        "is_installed": true,
                        "install": {
                            "executable": "/games/Balatro/Balatro.exe",
                            "is_dlc": false
                        }
                    },
                    {
                        "app_name": "uninstalled-side",
                        "title": "Uninstalled",
                        "folder_name": "/games/Nope",
                        "is_installed": false
                    }
                ]
            }"#,
        )
        .expect("write sideload");

        // GamesConfig winePrefix (nested format for Min, flat format for balatro-side)
        fs::write(
            heroic.join("GamesConfig/Min.json"),
            r#"{ "Min": { "winePrefix": "/home/user/Games/Heroic/Prefixes/Hades" } }"#,
        )
        .expect("write Min cfg");
        fs::write(
            heroic.join("GamesConfig/balatro-side.json"),
            r#"{ "winePrefix": "/home/user/Games/Heroic/Prefixes/Balatro" }"#,
        )
        .expect("write balatro cfg");

        let mut ctx = ScanContext::empty(Platform::Linux);
        ctx.heroic_config_dirs.push(heroic);

        let mut detected = HeroicScanner.scan(&ctx).expect("scan heroic");
        detected.sort_by(|a, b| a.title.cmp(&b.title));

        assert_eq!(detected.len(), 3);

        assert_eq!(detected[0].title, "Balatro");
        assert_eq!(detected[0].install_root, PathBuf::from("/games/Balatro"));
        assert_eq!(
            detected[0].proton_prefix,
            Some(PathBuf::from("/home/user/Games/Heroic/Prefixes/Balatro"))
        );

        assert_eq!(detected[1].title, "Hades");
        assert_eq!(detected[1].store_app_id.as_deref(), Some("Min"));
        assert_eq!(
            detected[1].proton_prefix,
            Some(PathBuf::from("/home/user/Games/Heroic/Prefixes/Hades"))
        );

        assert_eq!(detected[2].title, "The Witcher 3");
        assert_eq!(detected[2].store_app_id.as_deref(), Some("1495134320"));
        assert_eq!(detected[2].store_build_id.as_deref(), Some("4.04"));
    }
}
