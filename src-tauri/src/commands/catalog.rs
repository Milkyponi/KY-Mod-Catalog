//! Catalog fetching & caching IPC command.

use crate::state::{
    catalog_source_str, join_err_to_envelope, load_all_receipts, AppErrorEnvelope, AppState,
};
use kymod_core::{Catalog, InstallReceipt};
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

/// Loads the localization catalog according to the automatic check setting and
/// refreshes local installation receipts from disk.
#[tauri::command]
pub async fn get_catalog(
    force_refresh: bool,
    state: State<'_, AppState>,
) -> Result<CatalogResponse, AppErrorEnvelope> {
    let app_state = state.inner().clone();

    tauri::async_runtime::spawn_blocking(move || {
        let fetched = app_state
            .load_catalog(force_refresh)
            .map_err(AppErrorEnvelope::from)?;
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
