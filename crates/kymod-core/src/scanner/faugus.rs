//! Faugus Launcher scanner (`games.json`).
//!
//! Reads `~/.local/share/faugus-launcher/games.json` (and Flatpak equivalents),
//! skips hidden entries, derives `install_root` from `path`, and preserves the
//! per-game Wine/UMU `prefix` for `user_appdata_drop` mods.

use crate::core::error::{AppError, AppResult};
use crate::core::models::StoreKind;
use crate::scanner::{GameStoreScanner, RawDetectedGame, ScanContext};
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};

/// Scanner for Linux Faugus Launcher (`games.json`).
#[derive(Debug, Default)]
pub struct FaugusScanner;

#[derive(Debug, Deserialize)]
struct FaugusGameEntry {
    #[serde(default)]
    gameid: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    prefix: Option<String>,
    #[serde(default)]
    hidden: bool,
}

impl GameStoreScanner for FaugusScanner {
    fn name(&self) -> &'static str {
        "faugus"
    }

    fn store_kind(&self) -> StoreKind {
        StoreKind::Faugus
    }

    fn scan(&self, ctx: &ScanContext) -> AppResult<Vec<RawDetectedGame>> {
        let mut results = Vec::new();

        for data_dir in &ctx.faugus_data_dirs {
            let games_file = data_dir.join("games.json");
            if !games_file.is_file() {
                continue;
            }

            let content = fs::read_to_string(&games_file).map_err(|err| {
                AppError::io(
                    format!("reading Faugus games list {}", games_file.display()),
                    err,
                )
            })?;

            let entries: Vec<FaugusGameEntry> =
                serde_json::from_str(&content).map_err(|err| AppError::ConfigParse {
                    path: games_file.display().to_string(),
                    detail: err.to_string(),
                })?;

            for entry in entries {
                if entry.hidden {
                    continue;
                }
                let Some(raw_path) = entry
                    .path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    continue;
                };

                let (install_root, executable) = derive_install_root_and_exe(Path::new(raw_path));
                let title = entry
                    .title
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        install_root
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| "Unknown Faugus Game".to_string());

                let proton_prefix = entry
                    .prefix
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from);

                let store_app_id = entry
                    .gameid
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);

                results.push(RawDetectedGame {
                    title,
                    store: StoreKind::Faugus,
                    install_root,
                    store_app_id,
                    store_build_id: None,
                    proton_prefix,
                    executable,
                });
            }
        }

        Ok(results)
    }
}

fn derive_install_root_and_exe(path: &Path) -> (PathBuf, Option<PathBuf>) {
    if path.is_dir() {
        return (path.to_path_buf(), None);
    }

    let looks_like_file = path.is_file()
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "exe" | "bat" | "cmd" | "sh" | "lnk" | "appimage" | "bin"
                )
            });

    if looks_like_file {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| path.to_path_buf());
        (parent, Some(path.to_path_buf()))
    } else {
        (path.to_path_buf(), None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Platform;
    use tempfile::tempdir;

    #[test]
    fn parses_faugus_games_json_skips_hidden_and_preserves_prefix() {
        let tmp = tempdir().expect("tempdir");
        let game_dir = tmp.path().join("Games/Balatro");
        let exe_path = game_dir.join("Balatro.exe");
        let prefix_dir = tmp.path().join("Prefixes/Balatro");
        let dir_only_game = tmp.path().join("Games/DeadCells");
        fs::create_dir_all(&game_dir).expect("mkdir balatro");
        fs::create_dir_all(&prefix_dir).expect("mkdir prefix");
        fs::create_dir_all(&dir_only_game).expect("mkdir deadcells");
        fs::write(&exe_path, b"MZ").expect("write exe");

        let faugus_dir = tmp.path().join("faugus-launcher");
        fs::create_dir_all(&faugus_dir).expect("mkdir faugus");
        let games_json = serde_json::json!([
            {
                "gameid": "balatro-faugus",
                "title": "Balatro",
                "path": exe_path.to_string_lossy(),
                "prefix": prefix_dir.to_string_lossy(),
                "hidden": false
            },
            {
                "gameid": "dead-cells-faugus",
                "title": "Dead Cells",
                "path": dir_only_game.to_string_lossy(),
                "prefix": "",
                "hidden": false
            },
            {
                "gameid": "hidden-tool",
                "title": "Hidden Tool",
                "path": exe_path.to_string_lossy(),
                "prefix": prefix_dir.to_string_lossy(),
                "hidden": true
            },
            {
                "gameid": "empty-path",
                "title": "Empty Path",
                "path": "   ",
                "prefix": "",
                "hidden": false
            }
        ]);
        fs::write(
            faugus_dir.join("games.json"),
            serde_json::to_string_pretty(&games_json).expect("ser"),
        )
        .expect("write games.json");

        let mut ctx = ScanContext::empty(Platform::Linux);
        ctx.faugus_data_dirs.push(faugus_dir);

        let detected = FaugusScanner.scan(&ctx).expect("scan faugus");
        assert_eq!(detected.len(), 2);

        assert_eq!(detected[0].title, "Balatro");
        assert_eq!(detected[0].store, StoreKind::Faugus);
        assert_eq!(detected[0].install_root, game_dir);
        assert_eq!(detected[0].executable, Some(exe_path));
        assert_eq!(detected[0].proton_prefix, Some(prefix_dir));
        assert_eq!(detected[0].store_app_id.as_deref(), Some("balatro-faugus"));

        assert_eq!(detected[1].title, "Dead Cells");
        assert_eq!(detected[1].install_root, dir_only_game);
        assert_eq!(detected[1].executable, None);
        assert_eq!(detected[1].proton_prefix, None);
    }
}
