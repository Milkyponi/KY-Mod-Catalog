//! Game library scanning & manual folder management IPC commands.

use crate::state::{
    join_err_to_envelope, load_all_receipts, utc_now_rfc3339, AppErrorEnvelope, AppState,
};
use kymod_core::{
    save_config, scan_library, slugify, validate_manual_folder, AppConfig, Catalog, CatalogGame,
    DetectedGame, InstallReceipt, ManualFolderMatch, ManualGameEntry, ScanContext, ScannerConfig,
    SemVer, StoreKind,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::State;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedGameView {
    pub id: String,
    pub title: String,
    pub store: StoreKind,
    pub store_id: Option<String>,
    pub install_path: String,
    pub proton_prefix: Option<String>,
    pub store_build_id: Option<String>,
    pub in_catalog: bool,
    pub catalog_game: Option<CatalogGame>,
    pub receipt: Option<InstallReceipt>,
    pub update_available: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryScanResponse {
    pub games: Vec<DetectedGameView>,
    pub warnings: Vec<String>,
    pub scanned_stores: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualFolderResponse {
    pub added: DetectedGameView,
    pub library: LibraryScanResponse,
}

/// Scans all enabled local game stores + manual folders and joins results with
/// the catalog and local install receipts.
#[tauri::command]
pub async fn scan_games(state: State<'_, AppState>) -> Result<LibraryScanResponse, AppErrorEnvelope> {
    let app_state = state.inner().clone();

    tauri::async_runtime::spawn_blocking(move || Ok(run_library_scan(&app_state)))
        .await
        .map_err(join_err_to_envelope)?
}

/// Validates a user-selected game folder, saves it into `config.manual_games`,
/// and returns both the added entry and refreshed library scan.
#[tauri::command]
pub async fn add_manual_folder(
    path: String,
    state: State<'_, AppState>,
) -> Result<ManualFolderResponse, AppErrorEnvelope> {
    let app_state = state.inner().clone();

    tauri::async_runtime::spawn_blocking(move || {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return Err(AppErrorEnvelope::from(kymod_core::AppError::Validation {
                field: "path".to_string(),
                reason: "folder path cannot be empty".to_string(),
            }));
        }

        let folder = PathBuf::from(trimmed);
        let (catalog, _warn) = load_catalog_or_empty(&app_state);
        let matched = validate_manual_folder(&folder, &catalog).map_err(AppErrorEnvelope::from)?;

        let canonical_str = canonical_string(&folder);
        let (game_id, fallback_title, matched_catalog_game) = match matched {
            ManualFolderMatch::Matched(game) => {
                let id = game.id.clone();
                let title = game.title.clone();
                (id, title, Some(*game))
            }
            ManualFolderMatch::Unlisted { suggested_title } => (
                format!("unlisted:{}", slugify(&suggested_title)),
                suggested_title,
                None,
            ),
        };

        // Persist deduplicated manual game entry into config.json.
        {
            let mut cfg_guard = AppState::lock_unpoisoned(&app_state.config);
            let already_present = cfg_guard
                .manual_games
                .iter()
                .any(|entry| paths_equivalent(&entry.install_root, &canonical_str));

            if !already_present {
                let mut updated: AppConfig = cfg_guard.clone();
                updated.manual_games.push(ManualGameEntry {
                    game_id: game_id.clone(),
                    install_root: canonical_str.clone(),
                    proton_prefix: None,
                    added_at: Some(utc_now_rfc3339()),
                });
                save_config(&app_state.paths.config_file(), &updated)
                    .map_err(AppErrorEnvelope::from)?;
                *cfg_guard = updated;
            }
        }

        let library = run_library_scan(&app_state);
        let added = library
            .games
            .iter()
            .find(|g| paths_equivalent(&g.install_path, &canonical_str))
            .cloned()
            .unwrap_or_else(|| {
                let receipts = load_all_receipts(&app_state.paths);
                let receipt = receipts.get(&game_id).cloned();
                let update_available =
                    mod_update_available(matched_catalog_game.as_ref(), receipt.as_ref());
                DetectedGameView {
                    id: game_id,
                    title: fallback_title,
                    store: StoreKind::Manual,
                    store_id: None,
                    install_path: canonical_str,
                    proton_prefix: None,
                    store_build_id: None,
                    in_catalog: matched_catalog_game.is_some(),
                    catalog_game: matched_catalog_game,
                    receipt,
                    update_available,
                }
            });

        Ok(ManualFolderResponse { added, library })
    })
    .await
    .map_err(join_err_to_envelope)?
}

/// Removes a manually added folder from `config.manual_games` and returns the
/// refreshed library scan.
#[tauri::command]
pub async fn remove_manual_folder(
    path: String,
    state: State<'_, AppState>,
) -> Result<LibraryScanResponse, AppErrorEnvelope> {
    let app_state = state.inner().clone();

    tauri::async_runtime::spawn_blocking(move || {
        let target = path.trim();
        {
            let mut cfg_guard = AppState::lock_unpoisoned(&app_state.config);
            let mut updated: AppConfig = cfg_guard.clone();
            let before = updated.manual_games.len();
            updated
                .manual_games
                .retain(|entry| !paths_equivalent(&entry.install_root, target));
            if updated.manual_games.len() != before {
                save_config(&app_state.paths.config_file(), &updated)
                    .map_err(AppErrorEnvelope::from)?;
                *cfg_guard = updated;
            }
        }

        Ok(run_library_scan(&app_state))
    })
    .await
    .map_err(join_err_to_envelope)?
}

fn load_catalog_or_empty(app_state: &AppState) -> (Catalog, Option<String>) {
    match app_state.ensure_catalog() {
        Ok(cached) => (cached.catalog, cached.warning),
        Err(err) => (
            Catalog {
                schema_version: 1,
                catalog_version: "0.0.0".to_string(),
                updated_at: String::new(),
                min_app_version: "0.1.0".to_string(),
                request_endpoint: None,
                games: Vec::new(),
            },
            Some(format!("Catalog unavailable during scan: {err}")),
        ),
    }
}

fn run_library_scan(app_state: &AppState) -> LibraryScanResponse {
    let cfg = app_state.current_config();
    let (catalog, catalog_warning) = load_catalog_or_empty(app_state);
    let ctx = ScanContext::from_current_host();
    let scan_output = scan_library(&ctx, &cfg.scanners, &cfg.manual_games, &catalog);
    let receipts = load_all_receipts(&app_state.paths);

    app_state.update_detected_stores(
        scan_output
            .games
            .iter()
            .map(|g| (g.game_id.clone(), g.store)),
    );

    let catalog_map: HashMap<&str, &CatalogGame> = catalog
        .games
        .iter()
        .map(|g| (g.id.as_str(), g))
        .collect();

    let games: Vec<DetectedGameView> = scan_output
        .games
        .into_iter()
        .map(|detected| to_detected_game_view(detected, &catalog_map, &receipts))
        .collect();

    let mut warnings: Vec<String> = Vec::new();
    if let Some(warn) = catalog_warning {
        warnings.push(warn);
    }
    for w in scan_output.warnings {
        warnings.push(format!("[{}] {}", w.scanner, w.message));
    }

    let scanned_stores = enabled_store_names(&cfg.scanners, !cfg.manual_games.is_empty());

    LibraryScanResponse {
        games,
        warnings,
        scanned_stores,
    }
}

fn mod_update_available(game: Option<&CatalogGame>, receipt: Option<&InstallReceipt>) -> bool {
    let (Some(game), Some(receipt)) = (game, receipt) else {
        return false;
    };
    let installed = SemVer::parse(&receipt.mod_version);
    let available = SemVer::parse(&game.mod_spec.version);
    matches!((installed, available), (Ok(current), Ok(latest)) if latest > current)
}

fn to_detected_game_view(
    detected: DetectedGame,
    catalog_map: &HashMap<&str, &CatalogGame>,
    receipts: &BTreeMap<String, InstallReceipt>,
) -> DetectedGameView {
    let catalog_game = catalog_map.get(detected.game_id.as_str()).map(|g| (*g).clone());
    let receipt = receipts.get(&detected.game_id).cloned();
    let update_available = mod_update_available(catalog_game.as_ref(), receipt.as_ref());

    DetectedGameView {
        id: detected.game_id,
        title: detected.title,
        store: detected.store,
        store_id: detected.store_app_id,
        install_path: detected.install_root,
        proton_prefix: detected.proton_prefix,
        store_build_id: detected.store_build_id,
        in_catalog: catalog_game.is_some(),
        catalog_game,
        receipt,
        update_available,
    }
}

fn enabled_store_names(scanners: &ScannerConfig, has_manual: bool) -> Vec<String> {
    let mut stores = Vec::new();
    if scanners.steam {
        stores.push("steam".to_string());
    }
    if scanners.epic {
        stores.push("epic".to_string());
    }
    if scanners.gog {
        stores.push("gog".to_string());
    }
    if scanners.heroic {
        stores.push("heroic".to_string());
    }
    if scanners.faugus {
        stores.push("faugus".to_string());
    }
    if scanners.lutris {
        stores.push("lutris".to_string());
    }
    if scanners.xbox_experimental {
        stores.push("xbox".to_string());
    }
    if has_manual {
        stores.push("manual".to_string());
    }
    stores
}

fn canonical_string(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn paths_equivalent(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let ca = canonical_string(Path::new(a));
    let cb = canonical_string(Path::new(b));
    if cfg!(target_os = "windows") {
        ca.eq_ignore_ascii_case(&cb)
    } else {
        ca == cb
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn library_only_advertises_newer_mod_versions() {
        let detected: DetectedGame = serde_json::from_value(json!({
            "gameId":"test","title":"Test","store":"manual","installRoot":"/test"
        }))
        .unwrap();
        for (installed, available, expected) in [
            ("1.10.0", "1.9.0", false),
            ("1.9.0", "1.10.0", true),
            ("V1.0.0", "1.0.0+build", false),
            ("1.0.0", "1.0.0-rc.1", false),
            ("1.0.0-rc.1", "1.0.0", true),
            ("unknown", "1.0.0", false),
            ("1.0.0", "unknown", false),
        ] {
            let game: CatalogGame = serde_json::from_value(json!({
                "id":"test","title":"Test","developer":"","coverImage":"",
                "mod":{
                    "version":available,"releasedAt":"","author":"","strategy":"file_replace",
                    "coverage":{"percent":100,"dialogueLang":"id","uiLang":"id","summary":""},
                    "downloadUrl":"","archiveSizeBytes":0,"archiveSha256":""
                }
            }))
            .unwrap();
            let receipt = serde_json::from_value(json!({
                "schemaVersion":1,"gameId":"test","modVersion":installed,
                "strategy":"file_replace","installRoot":"/test","store":"manual",
                "installedAt":"","backupIsVanilla":true
            }))
            .unwrap();
            let view = to_detected_game_view(
                detected.clone(),
                &HashMap::from([("test", &game)]),
                &BTreeMap::from([("test".to_string(), receipt)]),
            );
            assert_eq!(
                view.update_available, expected,
                "{installed} -> {available}"
            );
        }
    }
}
