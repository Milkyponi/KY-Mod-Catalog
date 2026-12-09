//! Tauri v2 application entry point and IPC command wiring for KY-Mod Catalog.

pub mod commands;
pub mod state;

use crate::state::AppState;
use tauri::Manager;

/// Builds and runs the KY-Mod Catalog Tauri desktop application.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app_state = match AppState::initialize() {
        Ok(state) => state,
        Err(err) => {
            eprintln!("Failed to initialize KY-Mod Catalog state: [{code}] {err}", code = err.code());
            std::process::exit(1);
        }
    };

    let build_result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(app_state)
        .invoke_handler(tauri::generate_handler![
            commands::catalog::get_catalog,
            commands::library::scan_games,
            commands::library::add_manual_folder,
            commands::library::remove_manual_folder,
            commands::install::download_and_inspect_mod,
            commands::install::cancel_download,
            commands::install::execute_install_mod,
            commands::install::restore_mod_vanilla,
            commands::settings::get_settings,
            commands::settings::save_settings,
            commands::settings::open_folder,
            commands::request::submit_game_request,
            commands::updater::check_app_update,
            commands::updater::apply_app_update,
        ])
        .run(tauri::generate_context!());

    if let Err(err) = build_result {
        eprintln!("Error while running KY-Mod Catalog: {err}");
        std::process::exit(1);
    }
}
