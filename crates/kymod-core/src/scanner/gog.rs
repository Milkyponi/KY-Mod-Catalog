//! GOG game scanner via `goggame-*.info` JSON manifests.
//!
//! Works across Windows GOG Galaxy, offline DRM-free installers, and Linux
//! without requiring Windows-only registry dependencies.

use crate::core::error::{AppError, AppResult};
use crate::core::models::StoreKind;
use crate::scanner::{GameStoreScanner, RawDetectedGame, ScanContext};
use serde::Deserialize;
use std::fs;
use std::path::Path;

/// Scanner for GOG game directories containing `goggame-*.info` manifests.
#[derive(Debug, Default)]
pub struct GogScanner;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GogGameInfo {
    #[serde(default)]
    game_id: Option<serde_json::Value>,
    #[serde(default)]
    root_game_id: Option<serde_json::Value>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    build_id: Option<String>,
    #[serde(default)]
    play_tasks: Vec<GogPlayTask>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GogPlayTask {
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    is_primary: Option<bool>,
}

impl GameStoreScanner for GogScanner {
    fn name(&self) -> &'static str {
        "gog"
    }

    fn store_kind(&self) -> StoreKind {
        StoreKind::Gog
    }

    fn scan(&self, ctx: &ScanContext) -> AppResult<Vec<RawDetectedGame>> {
        let mut results = Vec::new();
        let mut first_error: Option<AppError> = None;

        for root in &ctx.gog_roots {
            if !root.is_dir() {
                continue;
            }
            scan_gog_dir(root, true, &mut results, &mut first_error);
        }

        if results.is_empty() {
            if let Some(err) = first_error {
                return Err(err);
            }
        }

        Ok(results)
    }
}

fn scan_gog_dir(
    dir: &Path,
    recurse_one_level: bool,
    out: &mut Vec<RawDetectedGame>,
    first_error: &mut Option<AppError>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(err) => {
            if first_error.is_none() {
                *first_error = Some(AppError::io(
                    format!("reading GOG directory {}", dir.display()),
                    err,
                ));
            }
            return;
        }
    };

    for entry_res in entries {
        let Ok(entry) = entry_res else {
            continue;
        };
        let path = entry.path();
        if path.is_dir() {
            if recurse_one_level {
                scan_gog_dir(&path, false, out, first_error);
            }
            continue;
        }

        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = file_name.to_ascii_lowercase();
        if !(lower.starts_with("goggame-") && lower.ends_with(".info")) {
            continue;
        }

        match parse_gog_info_file(&path) {
            Ok(Some(game)) => out.push(game),
            Ok(None) => {}
            Err(err) => {
                if first_error.is_none() {
                    *first_error = Some(err);
                }
            }
        }
    }
}

fn value_to_id_string(val: &Option<serde_json::Value>) -> Option<String> {
    match val {
        Some(serde_json::Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Some(serde_json::Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

/// Parses a single `goggame-*.info` JSON file into a `RawDetectedGame`.
///
/// Returns `Ok(None)` for DLC manifests (`rootGameId != gameId`).
pub fn parse_gog_info_file(info_path: &Path) -> AppResult<Option<RawDetectedGame>> {
    let content = fs::read_to_string(info_path).map_err(|err| {
        AppError::io(format!("reading GOG info {}", info_path.display()), err)
    })?;

    let parsed: GogGameInfo =
        serde_json::from_str(&content).map_err(|err| AppError::ConfigParse {
            path: info_path.display().to_string(),
            detail: err.to_string(),
        })?;

    let game_id = value_to_id_string(&parsed.game_id);
    let root_game_id = value_to_id_string(&parsed.root_game_id);

    // Skip DLC manifests that belong to a different root game.
    if let (Some(gid), Some(rgid)) = (&game_id, &root_game_id) {
        if gid != rgid {
            return Ok(None);
        }
    }

    let install_root = info_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();

    let title = parsed
        .name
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
        .unwrap_or_else(|| "Unknown GOG Game".to_string());

    let executable = parsed
        .play_tasks
        .iter()
        .find(|t| t.is_primary == Some(true) && t.path.as_deref().is_some_and(|p| !p.trim().is_empty()))
        .or_else(|| {
            parsed
                .play_tasks
                .iter()
                .find(|t| t.path.as_deref().is_some_and(|p| !p.trim().is_empty()))
        })
        .and_then(|t| t.path.as_deref())
        .map(|rel| install_root.join(rel.replace('\\', "/")));

    let build_id = parsed
        .build_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    Ok(Some(RawDetectedGame {
        title,
        store: StoreKind::Gog,
        install_root,
        store_app_id: game_id,
        store_build_id: build_id,
        proton_prefix: None,
        executable,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Platform;
    use tempfile::tempdir;

    #[test]
    fn scans_gog_game_info_and_skips_dlc_manifest() {
        let tmp = tempdir().expect("tempdir");
        let game_dir = tmp.path().join("The Witcher 3 Wild Hunt GOTY");
        fs::create_dir_all(&game_dir).expect("mkdir game");

        fs::write(
            game_dir.join("goggame-1495134320.info"),
            r#"{
                "gameId": "1495134320",
                "rootGameId": "1495134320",
                "name": "The Witcher 3: Wild Hunt - Complete Edition",
                "buildId": "55890123",
                "playTasks": [
                    { "path": "bin\\x64\\witcher3.exe", "isPrimary": true }
                ]
            }"#,
        )
        .expect("write main info");

        // DLC manifest in same directory should be skipped
        fs::write(
            game_dir.join("goggame-1640424747.info"),
            r#"{
                "gameId": "1640424747",
                "rootGameId": "1495134320",
                "name": "Blood and Wine DLC"
            }"#,
        )
        .expect("write dlc info");

        let mut ctx = ScanContext::empty(Platform::Windows);
        ctx.gog_roots.push(tmp.path().to_path_buf());

        let detected = GogScanner.scan(&ctx).expect("scan gog");
        assert_eq!(detected.len(), 1);
        assert_eq!(
            detected[0].title,
            "The Witcher 3: Wild Hunt - Complete Edition"
        );
        assert_eq!(detected[0].store, StoreKind::Gog);
        assert_eq!(detected[0].store_app_id.as_deref(), Some("1495134320"));
        assert_eq!(detected[0].store_build_id.as_deref(), Some("55890123"));
        assert_eq!(detected[0].install_root, game_dir);
        assert_eq!(
            detected[0].executable,
            Some(game_dir.join("bin/x64/witcher3.exe"))
        );
    }
}
