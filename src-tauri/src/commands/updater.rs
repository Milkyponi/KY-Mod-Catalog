//! Application auto-updater IPC commands (Linux `.AppImage` swap & Windows NSIS launcher).

use crate::state::{join_err_to_envelope, AppErrorEnvelope, AppState};
use kymod_core::{
    check_for_app_update, prepare_and_stage_update, AppError, UpdateCheckResult, UrlPolicy,
    OFFICIAL_RELEASE_API_URL,
};
use serde::Serialize;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, State};

const APP_UPDATE_PROGRESS_EVENT: &str = "app-update-progress";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateProgressEvent {
    pub stage: String,
    pub bytes_downloaded: u64,
    pub total_bytes: Option<u64>,
    pub percent: Option<u8>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyUpdateResponse {
    pub status: String,
    pub message: String,
    pub target_path: Option<String>,
}

fn current_target_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

fn emit_update_progress(app: &AppHandle, payload: AppUpdateProgressEvent) {
    let _ = app.emit(APP_UPDATE_PROGRESS_EVENT, payload);
}

fn schedule_graceful_exit(app: AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        app.exit(0);
    });
}

/// Checks GitHub Releases for a newer version of KY-Mod Catalog.
#[tauri::command]
pub async fn check_app_update() -> Result<UpdateCheckResult, AppErrorEnvelope> {
    tauri::async_runtime::spawn_blocking(move || {
        check_for_app_update(
            env!("CARGO_PKG_VERSION"),
            OFFICIAL_RELEASE_API_URL,
            current_target_os(),
            &UrlPolicy::default(),
        )
        .map_err(AppErrorEnvelope::from)
    })
    .await
    .map_err(join_err_to_envelope)?
}

/// Downloads, verifies, and applies the latest KY-Mod Catalog release.
///
/// - Linux (running as `.AppImage`): atomically swaps the `.AppImage`, spawns the
///   updated binary detached, and schedules graceful app exit after 400ms.
/// - Linux (dev / non-AppImage build): returns `status: "open_release_page"` with
///   the official GitHub Releases URL.
/// - Windows: downloads the verified NSIS `.exe` installer into `<cache_dir>/updates/`,
///   launches it detached, and schedules graceful app exit after 400ms.
#[tauri::command]
pub async fn apply_app_update(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ApplyUpdateResponse, AppErrorEnvelope> {
    let app_state = state.inner().clone();
    let app_for_task = app.clone();

    tauri::async_runtime::spawn_blocking(move || {
        emit_update_progress(
            &app_for_task,
            AppUpdateProgressEvent {
                stage: "checking".to_string(),
                bytes_downloaded: 0,
                total_bytes: None,
                percent: Some(0),
                message: "Memeriksa rilis terbaru KY-Mod Catalog...".to_string(),
            },
        );

        let policy = UrlPolicy::default();
        let check = check_for_app_update(
            env!("CARGO_PKG_VERSION"),
            OFFICIAL_RELEASE_API_URL,
            current_target_os(),
            &policy,
        )
        .map_err(AppErrorEnvelope::from)?;

        if !check.update_available {
            return Ok(ApplyUpdateResponse {
                status: "open_release_page".to_string(),
                message: format!(
                    "Aplikasi sudah menggunakan versi terbaru (v{}).",
                    check.current_version
                ),
                target_path: Some(check.release_page_url),
            });
        }

        let (Some(download_url), Some(asset_name)) =
            (check.download_url.clone(), check.asset_name.clone())
        else {
            return Ok(ApplyUpdateResponse {
                status: "open_release_page".to_string(),
                message: "Paket installer untuk sistem ini tidak ditemukan pada rilis terbaru. Silakan unduh manual dari halaman rilis GitHub.".to_string(),
                target_path: Some(check.release_page_url),
            });
        };

        #[cfg(target_os = "linux")]
        {
            use kymod_core::apply_linux_appimage_swap;
            use std::path::PathBuf;

            let Some(appimage_env) = std::env::var_os("APPIMAGE") else {
                return Ok(ApplyUpdateResponse {
                    status: "open_release_page".to_string(),
                    message: "Pembaruan otomatis hanya aktif saat menjalankan paket .AppImage. Silakan unduh versi terbaru dari halaman rilis GitHub.".to_string(),
                    target_path: Some(check.release_page_url),
                });
            };
            let current_appimage_path = PathBuf::from(appimage_env);
            if !current_appimage_path.is_file() {
                return Ok(ApplyUpdateResponse {
                    status: "open_release_page".to_string(),
                    message: "Lokasi paket .AppImage aktif tidak dapat diakses. Silakan unduh versi terbaru secara manual dari halaman rilis GitHub.".to_string(),
                    target_path: Some(check.release_page_url),
                });
            }

            let staged = download_with_progress(
                &app_for_task,
                &download_url,
                &asset_name,
                check.expected_sha256.as_deref(),
                check.asset_size_bytes,
                &check.latest_version,
                &app_state.paths.cache_dir,
                &policy,
            )?;

            emit_update_progress(
                &app_for_task,
                AppUpdateProgressEvent {
                    stage: "applying".to_string(),
                    bytes_downloaded: staged.bytes_written,
                    total_bytes: Some(staged.bytes_written),
                    percent: Some(100),
                    message: "Menerapkan pembaruan .AppImage secara atomik...".to_string(),
                },
            );

            apply_linux_appimage_swap(&staged.dest_path, &current_appimage_path)
                .map_err(AppErrorEnvelope::from)?;

            Command::new(&current_appimage_path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|err| {
                    AppErrorEnvelope::from(AppError::io(
                        format!(
                            "launching updated AppImage {}",
                            current_appimage_path.display()
                        ),
                        err,
                    ))
                })?;

            schedule_graceful_exit(app_for_task.clone());

            Ok(ApplyUpdateResponse {
                status: "restarting".to_string(),
                message: format!(
                    "Pembaruan v{} berhasil diterapkan. Memulai ulang aplikasi...",
                    check.latest_version
                ),
                target_path: Some(current_appimage_path.to_string_lossy().into_owned()),
            })
        }

        #[cfg(target_os = "windows")]
        {
            let staged = download_with_progress(
                &app_for_task,
                &download_url,
                &asset_name,
                check.expected_sha256.as_deref(),
                check.asset_size_bytes,
                &check.latest_version,
                &app_state.paths.cache_dir,
                &policy,
            )?;

            emit_update_progress(
                &app_for_task,
                AppUpdateProgressEvent {
                    stage: "launching".to_string(),
                    bytes_downloaded: staged.bytes_written,
                    total_bytes: Some(staged.bytes_written),
                    percent: Some(100),
                    message: "Menjalankan installer pembaruan Windows...".to_string(),
                },
            );

            Command::new(&staged.dest_path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|err| {
                    AppErrorEnvelope::from(AppError::io(
                        format!("launching Windows installer {}", staged.dest_path.display()),
                        err,
                    ))
                })?;

            schedule_graceful_exit(app_for_task.clone());

            Ok(ApplyUpdateResponse {
                status: "installer_launched".to_string(),
                message: format!(
                    "Installer pembaruan v{} telah dijalankan. Aplikasi akan ditutup agar instalasi berjalan lancar.",
                    check.latest_version
                ),
                target_path: Some(staged.dest_path.to_string_lossy().into_owned()),
            })
        }

        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        {
            let _ = (&download_url, &asset_name, &app_state);
            Ok(ApplyUpdateResponse {
                status: "open_release_page".to_string(),
                message: "Silakan unduh pembaruan terbaru dari halaman rilis GitHub.".to_string(),
                target_path: Some(check.release_page_url),
            })
        }
    })
    .await
    .map_err(join_err_to_envelope)?
}

#[allow(clippy::too_many_arguments)]
fn download_with_progress(
    app: &AppHandle,
    download_url: &str,
    asset_name: &str,
    expected_sha256: Option<&str>,
    fallback_total: Option<u64>,
    latest_version: &str,
    cache_dir: &std::path::Path,
    policy: &UrlPolicy,
) -> Result<kymod_core::DownloadSummary, AppErrorEnvelope> {
    let mut last_emit = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);

    prepare_and_stage_update(
        download_url,
        asset_name,
        expected_sha256,
        cache_dir,
        policy,
        |progress| {
            let total = progress.total_bytes.or(fallback_total);
            let done = total.is_some_and(|t| progress.bytes_downloaded >= t);
            if !done && last_emit.elapsed() < Duration::from_millis(120) {
                return;
            }
            last_emit = Instant::now();
            let percent = total
                .and_then(|t| progress.bytes_downloaded.saturating_mul(100).checked_div(t))
                .map(|pct| pct.min(100) as u8);
            emit_update_progress(
                app,
                AppUpdateProgressEvent {
                    stage: "downloading".to_string(),
                    bytes_downloaded: progress.bytes_downloaded,
                    total_bytes: total,
                    percent,
                    message: format!("Mengunduh pembaruan KY-Mod Catalog v{latest_version}..."),
                },
            );
        },
    )
    .map_err(AppErrorEnvelope::from)
}
