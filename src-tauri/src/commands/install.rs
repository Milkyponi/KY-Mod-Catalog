//! Mod download, pre-install inspection, transactional installation, and
//! vanilla restore IPC commands.

use crate::state::{join_err_to_envelope, utc_now_rfc3339, AppErrorEnvelope, AppState};
use kymod_core::{
    download_verified_file, inspect_mod_archive, install_mod_from_archive, load_receipt,
    resolve_variant_subdir, restore_mod, verify_sha256, AppError, CatalogGame, DownloadOptions,
    HostDiskSpaceChecker, HostProcessChecker, InspectionReport, InstallContext, InstallDecision,
    InstallOptions, InstallReceipt, Platform, RestoreOptions, StoreKind,
};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{AppHandle, Emitter, State};

const INSTALL_PROGRESS_EVENT: &str = "install-progress";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallProgressEvent {
    pub game_id: String,
    pub stage: String,
    pub bytes_downloaded: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<u8>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareInstallResponse {
    pub game_id: String,
    pub archive_path: String,
    pub inspection: InspectionReport,
    pub mod_version: String,
    pub variant_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecuteInstallResponse {
    pub receipt: InstallReceipt,
    pub inspection: InspectionReport,
    pub quarantined_items: Vec<String>,
    pub platform_hints: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResponse {
    pub game_id: String,
    pub restored_files: usize,
    pub message: String,
}

/// RAII guard that removes a download cancel token from `AppState.active_downloads`
/// when the download task finishes or errors out.
struct ActiveDownloadGuard {
    map: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    game_id: String,
}

impl Drop for ActiveDownloadGuard {
    fn drop(&mut self) {
        let mut guard = AppState::lock_unpoisoned(&self.map);
        guard.remove(&self.game_id);
    }
}

/// Downloads (or reuses verified cached) mod archive and runs the Smart Pre-Install
/// Inspector against `game_root` without modifying any game files.
#[tauri::command]
pub async fn download_and_inspect_mod(
    game_id: String,
    game_root: String,
    variant_id: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<PrepareInstallResponse, AppErrorEnvelope> {
    let app_state = state.inner().clone();

    tauri::async_runtime::spawn_blocking(move || {
        let game = find_catalog_game(&app_state, &game_id)?;
        let (resolved_variant, _) =
            resolve_variant_subdir(&game, variant_id.as_deref()).map_err(AppErrorEnvelope::from)?;

        let safe_version = sanitize_filename_segment(&game.mod_spec.version);
        let dest_path = app_state
            .paths
            .cache_dir
            .join("downloads")
            .join(format!("{}-{}.zip", game.id, safe_version));

        let cancel_flag = Arc::new(AtomicBool::new(false));
        {
            let mut active = AppState::lock_unpoisoned(&app_state.active_downloads);
            active.insert(game.id.clone(), Arc::clone(&cancel_flag));
        }
        let _download_guard = ActiveDownloadGuard {
            map: Arc::clone(&app_state.active_downloads),
            game_id: game.id.clone(),
        };

        let expected_sha = &game.mod_spec.archive_sha256;
        let already_verified = dest_path.is_file()
            && verify_sha256(&dest_path, expected_sha).unwrap_or(false);

        if already_verified {
            let size = std::fs::metadata(&dest_path)
                .map(|m| m.len())
                .unwrap_or(game.mod_spec.archive_size_bytes);
            emit_progress(
                &app,
                InstallProgressEvent {
                    game_id: game.id.clone(),
                    stage: "cached".to_string(),
                    bytes_downloaded: size,
                    total_bytes: Some(size),
                    percent: Some(100),
                    message: "Using verified cached archive".to_string(),
                },
            );
        } else {
            emit_progress(
                &app,
                InstallProgressEvent {
                    game_id: game.id.clone(),
                    stage: "downloading".to_string(),
                    bytes_downloaded: 0,
                    total_bytes: Some(game.mod_spec.archive_size_bytes),
                    percent: Some(0),
                    message: format!("Downloading {} v{}...", game.title, game.mod_spec.version),
                },
            );

            let mut dl_opts = DownloadOptions::new(expected_sha.clone());
            dl_opts.cancel = Some(Arc::clone(&cancel_flag));

            let fallback_total = game.mod_spec.archive_size_bytes;
            let mut last_emit = Instant::now();
            let mut last_pct: Option<u8> = Some(0);
            let game_id_for_cb = game.id.clone();

            download_verified_file(&game.mod_spec.download_url, &dest_path, &dl_opts, |prog| {
                let total = prog.total_bytes.or(Some(fallback_total)).filter(|&t| t > 0);
                let pct = total.map(|t| {
                    let ratio = prog.bytes_downloaded.saturating_mul(100) / t;
                    ratio.min(100) as u8
                });

                let should_emit = pct != last_pct
                    || last_emit.elapsed().as_millis() >= 150
                    || total.is_some_and(|t| prog.bytes_downloaded >= t);

                if should_emit {
                    last_pct = pct;
                    last_emit = Instant::now();
                    emit_progress(
                        &app,
                        InstallProgressEvent {
                            game_id: game_id_for_cb.clone(),
                            stage: "downloading".to_string(),
                            bytes_downloaded: prog.bytes_downloaded,
                            total_bytes: total,
                            percent: pct,
                            message: "Downloading mod archive...".to_string(),
                        },
                    );
                }
            })
            .map_err(AppErrorEnvelope::from)?;
        }

        emit_progress(
            &app,
            InstallProgressEvent {
                game_id: game.id.clone(),
                stage: "inspecting".to_string(),
                bytes_downloaded: game.mod_spec.archive_size_bytes,
                total_bytes: Some(game.mod_spec.archive_size_bytes),
                percent: Some(100),
                message: "Inspecting target game directory...".to_string(),
            },
        );

        let process_checker = HostProcessChecker;
        let disk_checker = HostDiskSpaceChecker;
        let win_appdata = std::env::var("APPDATA").ok();
        let ctx = InstallContext {
            paths: &app_state.paths,
            platform: Platform::current(),
            proton_prefix: None,
            windows_appdata_env: win_appdata.as_deref(),
            process_checker: &process_checker,
            disk_checker: &disk_checker,
        };

        let inspection = inspect_mod_archive(
            &game,
            &dest_path,
            &ctx,
            Path::new(&game_root),
            resolved_variant.as_deref(),
        )
        .map_err(AppErrorEnvelope::from)?;

        Ok(PrepareInstallResponse {
            game_id: game.id,
            archive_path: dest_path.to_string_lossy().into_owned(),
            inspection,
            mod_version: game.mod_spec.version,
            variant_id: resolved_variant,
        })
    })
    .await
    .map_err(join_err_to_envelope)?
}

/// Signals cooperative cancellation for an in-flight mod download.
#[tauri::command]
pub fn cancel_download(
    game_id: String,
    state: State<'_, AppState>,
) -> Result<bool, AppErrorEnvelope> {
    let active = AppState::lock_unpoisoned(&state.active_downloads);
    if let Some(flag) = active.get(&game_id) {
        flag.store(true, Ordering::SeqCst);
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Executes the transactional mod installation after user confirmation of the
/// pre-install inspection report.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn execute_install_mod(
    game_id: String,
    game_root: String,
    proton_prefix: Option<String>,
    archive_path: String,
    variant_id: Option<String>,
    decision: String,
    store_build_id: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ExecuteInstallResponse, AppErrorEnvelope> {
    let app_state = state.inner().clone();

    tauri::async_runtime::spawn_blocking(move || {
        let parsed_decision = parse_install_decision(&decision)?;
        let game = find_catalog_game(&app_state, &game_id)?;

        emit_progress(
            &app,
            InstallProgressEvent {
                game_id: game.id.clone(),
                stage: "installing".to_string(),
                bytes_downloaded: game.mod_spec.archive_size_bytes,
                total_bytes: Some(game.mod_spec.archive_size_bytes),
                percent: Some(50),
                message: format!("Installing {} v{}...", game.title, game.mod_spec.version),
            },
        );

        let store = app_state
            .detected_store_for(&game.id)
            .unwrap_or(StoreKind::Manual);

        let proton_path = proton_prefix
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);

        let process_checker = HostProcessChecker;
        let disk_checker = HostDiskSpaceChecker;
        let win_appdata = std::env::var("APPDATA").ok();
        let ctx = InstallContext {
            paths: &app_state.paths,
            platform: Platform::current(),
            proton_prefix: proton_path.as_deref(),
            windows_appdata_env: win_appdata.as_deref(),
            process_checker: &process_checker,
            disk_checker: &disk_checker,
        };

        let opts = InstallOptions {
            game_root: PathBuf::from(&game_root),
            store,
            store_build_id,
            variant_id,
            decision: parsed_decision,
            timestamp: utc_now_rfc3339(),
        };

        let outcome = install_mod_from_archive(&game, Path::new(&archive_path), &ctx, &opts)
            .map_err(AppErrorEnvelope::from)?;

        let mut platform_hints = game.mod_spec.platform_hints.all.clone();
        if cfg!(target_os = "windows") {
            platform_hints.extend(game.mod_spec.platform_hints.windows.clone());
        } else {
            platform_hints.extend(game.mod_spec.platform_hints.linux.clone());
        }

        let quarantined_items = outcome.receipt.quarantined_items.clone();

        emit_progress(
            &app,
            InstallProgressEvent {
                game_id: game.id.clone(),
                stage: "done".to_string(),
                bytes_downloaded: game.mod_spec.archive_size_bytes,
                total_bytes: Some(game.mod_spec.archive_size_bytes),
                percent: Some(100),
                message: format!("Installed {} v{}", game.title, game.mod_spec.version),
            },
        );

        Ok(ExecuteInstallResponse {
            receipt: outcome.receipt,
            inspection: outcome.inspection,
            quarantined_items,
            platform_hints,
        })
    })
    .await
    .map_err(join_err_to_envelope)?
}

/// Restores a modded game back to its original vanilla files using the
/// Restore Guard.
#[tauri::command]
pub async fn restore_mod_vanilla(
    game_id: String,
    game_root: String,
    proton_prefix: Option<String>,
    current_store_build_id: Option<String>,
    force_restore: bool,
    state: State<'_, AppState>,
) -> Result<RestoreResponse, AppErrorEnvelope> {
    let app_state = state.inner().clone();

    tauri::async_runtime::spawn_blocking(move || {
        let game = find_catalog_game(&app_state, &game_id)?;
        let existing_receipt = load_receipt(&app_state.paths, &game.id)
            .map_err(AppErrorEnvelope::from)?
            .ok_or_else(|| {
                AppErrorEnvelope::from(AppError::NotFound {
                    resource: format!("install receipt for '{}'", game.id),
                })
            })?;

        let restored_files = existing_receipt.files.len();
        let proton_path = proton_prefix
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);

        let process_checker = HostProcessChecker;
        let disk_checker = HostDiskSpaceChecker;
        let win_appdata = std::env::var("APPDATA").ok();
        let ctx = InstallContext {
            paths: &app_state.paths,
            platform: Platform::current(),
            proton_prefix: proton_path.as_deref(),
            windows_appdata_env: win_appdata.as_deref(),
            process_checker: &process_checker,
            disk_checker: &disk_checker,
        };

        let opts = RestoreOptions {
            game_root: PathBuf::from(&game_root),
            current_store_build_id,
            force_restore,
            clear_receipt_only: false,
        };

        restore_mod(&game, &ctx, &opts).map_err(AppErrorEnvelope::from)?;

        Ok(RestoreResponse {
            game_id: game.id,
            restored_files,
            message: format!(
                "Restored {} vanilla file(s) for {}",
                restored_files, game.title
            ),
        })
    })
    .await
    .map_err(join_err_to_envelope)?
}

fn find_catalog_game(
    app_state: &AppState,
    game_id: &str,
) -> Result<CatalogGame, AppErrorEnvelope> {
    let cached = app_state.ensure_catalog().map_err(AppErrorEnvelope::from)?;
    cached
        .catalog
        .games
        .into_iter()
        .find(|g| g.id == game_id)
        .ok_or_else(|| {
            AppErrorEnvelope::from(AppError::NotFound {
                resource: format!("catalog game '{game_id}'"),
            })
        })
}

fn parse_install_decision(raw: &str) -> Result<InstallDecision, AppErrorEnvelope> {
    match raw.trim() {
        "allow_safe_only" => Ok(InstallDecision::AllowSafeOnly),
        "proceed_with_warning" => Ok(InstallDecision::ProceedWithWarning),
        "quarantine_conflicts_and_proceed" => Ok(InstallDecision::QuarantineConflictsAndProceed),
        other => Err(AppErrorEnvelope::from(AppError::Validation {
            field: "decision".to_string(),
            reason: format!(
                "invalid decision '{other}'; expected allow_safe_only, proceed_with_warning, or quarantine_conflicts_and_proceed"
            ),
        })),
    }
}

fn sanitize_filename_segment(input: &str) -> String {
    let out: String = input
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() {
        "unknown".to_string()
    } else {
        out
    }
}

fn emit_progress(app: &AppHandle, payload: InstallProgressEvent) {
    let _ = app.emit(INSTALL_PROGRESS_EVENT, payload);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_decisions_and_rejects_unknown() {
        assert_eq!(
            parse_install_decision("allow_safe_only").ok(),
            Some(InstallDecision::AllowSafeOnly)
        );
        assert_eq!(
            parse_install_decision("proceed_with_warning").ok(),
            Some(InstallDecision::ProceedWithWarning)
        );
        assert_eq!(
            parse_install_decision("quarantine_conflicts_and_proceed").ok(),
            Some(InstallDecision::QuarantineConflictsAndProceed)
        );
        let err = parse_install_decision("yolo").expect_err("unknown decision must fail");
        assert_eq!(err.code, "VALIDATION_ERROR");
    }
}
