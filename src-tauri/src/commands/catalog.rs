//! Catalog fetching & caching IPC command.

use crate::state::{
    catalog_source_str, join_err_to_envelope, load_all_receipts, AppErrorEnvelope, AppState,
    CachedCatalog,
};
use kymod_core::{fetch_catalog, resolve_catalog_url, Catalog, InstallReceipt, UrlPolicy};
use serde::Serialize;
use std::collections::BTreeMap;
use tauri::State;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogResponse {
    pub catalog: Catalog,
    pub source: String,
    pub warning: Option<String>,
    pub receipts: BTreeMap<String, InstallReceipt>,
}

/// Fetches the remote localization catalog (with ETag & offline fallback) and
/// refreshes local installation receipts from disk.
#[tauri::command]
pub async fn get_catalog(
    force_refresh: bool,
    state: State<'_, AppState>,
) -> Result<CatalogResponse, AppErrorEnvelope> {
    let app_state = state.inner().clone();

    tauri::async_runtime::spawn_blocking(move || {
        if !force_refresh {
            if let Some(cached) = app_state.cached_catalog() {
                let receipts = load_all_receipts(&app_state.paths);
                return Ok(CatalogResponse {
                    catalog: cached.catalog,
                    source: catalog_source_str(cached.source),
                    warning: cached.warning,
                    receipts,
                });
            }
        }

        let cfg = app_state.current_config();
        let url = resolve_catalog_url(&cfg.catalog_url);
        let fetched = fetch_catalog(&url, &app_state.paths.cache_dir, &UrlPolicy::default())
            .map_err(AppErrorEnvelope::from)?;

        let cached = CachedCatalog {
            catalog: fetched.catalog.clone(),
            source: fetched.source,
            warning: fetched.warning.clone(),
        };
        app_state.set_cached_catalog(Some(cached));

        let receipts = load_all_receipts(&app_state.paths);
        Ok(CatalogResponse {
            catalog: fetched.catalog,
            source: catalog_source_str(fetched.source),
            warning: fetched.warning,
            receipts,
        })
    })
    .await
    .map_err(join_err_to_envelope)?
}
