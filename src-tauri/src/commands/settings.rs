//! Settings persistence, storage diagnostics, and OS folder opener IPC commands.

use crate::state::{
    dir_size_bytes, join_err_to_envelope, load_all_receipts, AppErrorEnvelope, AppState,
};
use kymod_core::{save_config, AppConfig, AppError};
use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsResponse {
    pub config: AppConfig,
    pub os: String,
    pub app_version: String,
    pub data_dir: String,
    pub backup_dir: String,
    pub quarantine_dir: String,
    pub cache_dir: String,
    pub backup_size_bytes: u64,
    pub installed_count: usize,
}

/// Returns current settings, resolved OS directories, backup disk usage, and
/// installed mod count.
#[tauri::command]
pub async fn get_settings(state: State<'_, AppState>) -> Result<SettingsResponse, AppErrorEnvelope> {
    let app_state = state.inner().clone();

    tauri::async_runtime::spawn_blocking(move || Ok(build_settings_response(&app_state)))
        .await
        .map_err(join_err_to_envelope)?
}

/// Validates and atomically persists updated `AppConfig`, returning the refreshed
/// `SettingsResponse`.
#[tauri::command]
pub async fn save_settings(
    config: AppConfig,
    state: State<'_, AppState>,
) -> Result<SettingsResponse, AppErrorEnvelope> {
    let app_state = state.inner().clone();

    tauri::async_runtime::spawn_blocking(move || {
        if config.catalog_url.trim().is_empty() {
            return Err(AppErrorEnvelope::from(AppError::Validation {
                field: "catalogUrl".to_string(),
                reason: "catalog URL cannot be empty".to_string(),
            }));
        }

        let catalog_url_changed = {
            let mut cfg_guard = AppState::lock_unpoisoned(&app_state.config);
            let changed = cfg_guard.catalog_url != config.catalog_url;
            save_config(&app_state.paths.config_file(), &config)
                .map_err(AppErrorEnvelope::from)?;
            *cfg_guard = config;
            changed
        };

        if catalog_url_changed {
            app_state.set_cached_catalog(None);
        }

        Ok(build_settings_response(&app_state))
    })
    .await
    .map_err(join_err_to_envelope)?
}

/// Opens a managed application directory (`data`, `backups`, `quarantine`) or a
/// verified `game` directory in the host OS file manager.
#[tauri::command]
pub async fn open_folder(
    kind: String,
    path: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), AppErrorEnvelope> {
    let target: PathBuf = match kind.trim() {
        "data" => {
            let dir = state.paths.data_dir.clone();
            fs::create_dir_all(&dir).map_err(|err| {
                AppErrorEnvelope::from(AppError::io(
                    format!("creating data directory {}", dir.display()),
                    err,
                ))
            })?;
            dir
        }
        "backups" => {
            let dir = state.paths.backups_dir();
            fs::create_dir_all(&dir).map_err(|err| {
                AppErrorEnvelope::from(AppError::io(
                    format!("creating backups directory {}", dir.display()),
                    err,
                ))
            })?;
            dir
        }
        "quarantine" => {
            let dir = state.paths.quarantine_dir();
            fs::create_dir_all(&dir).map_err(|err| {
                AppErrorEnvelope::from(AppError::io(
                    format!("creating quarantine directory {}", dir.display()),
                    err,
                ))
            })?;
            dir
        }
        "game" => {
            let raw = path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    AppErrorEnvelope::from(AppError::Validation {
                        field: "path".to_string(),
                        reason: "game folder path is required when kind is 'game'".to_string(),
                    })
                })?;
            let dir = PathBuf::from(raw);
            if !dir.exists() {
                return Err(AppErrorEnvelope::from(AppError::NotFound {
                    resource: format!("game directory '{}'", dir.display()),
                }));
            }
            if !dir.is_dir() {
                return Err(AppErrorEnvelope::from(AppError::InvalidPath {
                    path: dir.display().to_string(),
                    reason: "target path is not a directory".to_string(),
                }));
            }
            dir
        }
        other => {
            return Err(AppErrorEnvelope::from(AppError::Validation {
                field: "kind".to_string(),
                reason: format!(
                    "invalid folder kind '{other}'; expected data, backups, quarantine, or game"
                ),
            }));
        }
    };

    app.opener()
        .open_path(target.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|err| {
            AppErrorEnvelope::internal(format!(
                "failed to open folder '{}': {err}",
                target.display()
            ))
        })
}

fn build_settings_response(app_state: &AppState) -> SettingsResponse {
    let config = app_state.current_config();
    let backup_dir = app_state.paths.backups_dir();
    let quarantine_dir = app_state.paths.quarantine_dir();
    let backup_size_bytes = dir_size_bytes(&backup_dir);
    let installed_count = load_all_receipts(&app_state.paths).len();

    let os = if cfg!(target_os = "windows") {
        "windows".to_string()
    } else {
        "linux".to_string()
    };

    SettingsResponse {
        config,
        os,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        data_dir: app_state.paths.data_dir.to_string_lossy().into_owned(),
        backup_dir: backup_dir.to_string_lossy().into_owned(),
        quarantine_dir: quarantine_dir.to_string_lossy().into_owned(),
        cache_dir: app_state.paths.cache_dir.to_string_lossy().into_owned(),
        backup_size_bytes,
        installed_count,
    }
}
