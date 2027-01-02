//! Shared application state, structured IPC error envelope, and common helpers.

use kymod_core::catalog::fetcher::load_cached_catalog;
use kymod_core::{
    fetch_catalog, load_config, load_receipt, resolve_catalog_url, resolve_current_app_paths,
    AppConfig, AppError, AppPaths, Catalog, CatalogSource, InstallReceipt, StoreKind, UrlPolicy,
};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// Structured JSON error envelope returned by all Tauri IPC commands.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppErrorEnvelope {
    pub code: String,
    pub message: String,
    pub detail: Option<Value>,
}

impl AppErrorEnvelope {
    pub fn from_app_error(err: &AppError) -> Self {
        Self {
            code: err.code().to_string(),
            message: err.to_string(),
            detail: err.detail(),
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self {
            code: "INTERNAL_ERROR".to_string(),
            message: message.into(),
            detail: None,
        }
    }
}

impl From<AppError> for AppErrorEnvelope {
    fn from(err: AppError) -> Self {
        Self::from_app_error(&err)
    }
}

/// In-memory cached catalog snapshot.
#[derive(Debug, Clone)]
pub struct CachedCatalog {
    pub catalog: Catalog,
    pub source: CatalogSource,
    pub warning: Option<String>,
}

/// Thread-safe application state managed by Tauri.
#[derive(Debug, Clone)]
pub struct AppState {
    pub paths: AppPaths,
    pub config: Arc<Mutex<AppConfig>>,
    pub catalog: Arc<Mutex<Option<CachedCatalog>>>,
    pub active_downloads: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub detected_stores: Arc<Mutex<HashMap<String, StoreKind>>>,
}

impl AppState {
    /// Initializes application directories and loads persisted `config.json`.
    pub fn initialize() -> Result<Self, AppError> {
        let paths = resolve_current_app_paths()?;
        paths.ensure_dirs()?;
        let config = load_config(&paths.config_file())?;
        Ok(Self {
            paths,
            config: Arc::new(Mutex::new(config)),
            catalog: Arc::new(Mutex::new(None)),
            active_downloads: Arc::new(Mutex::new(HashMap::new())),
            detected_stores: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Acquires a mutex guard, recovering cleanly if poisoned instead of panicking.
    pub fn lock_unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        match mutex.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Clones the current `AppConfig`.
    pub fn current_config(&self) -> AppConfig {
        Self::lock_unpoisoned(&self.config).clone()
    }

    /// Returns a cloned cached catalog if already fetched in this session.
    pub fn cached_catalog(&self) -> Option<CachedCatalog> {
        Self::lock_unpoisoned(&self.catalog).clone()
    }

    /// Updates the in-memory cached catalog.
    pub fn set_cached_catalog(&self, cached: Option<CachedCatalog>) {
        let mut guard = Self::lock_unpoisoned(&self.catalog);
        *guard = cached;
    }

    /// Scans and installs use the same automatic check policy as startup.
    pub fn ensure_catalog(&self) -> Result<CachedCatalog, AppError> {
        self.load_catalog(false)
    }

    /// Only a manual refresh may bypass a disabled automatic check.
    pub fn load_catalog(&self, force_refresh: bool) -> Result<CachedCatalog, AppError> {
        if !force_refresh {
            if let Some(cached) = self.cached_catalog() {
                return Ok(cached);
            }
        }

        let cfg = self.current_config();
        let policy = UrlPolicy::default();
        let cached = if force_refresh || cfg.auto_check_catalog {
            let url = resolve_catalog_url(&cfg.catalog_url);
            let fetched = fetch_catalog(&url, &self.paths.cache_dir, &policy)?;
            CachedCatalog {
                catalog: fetched.catalog,
                source: fetched.source,
                warning: fetched.warning,
            }
        } else {
            let catalog = load_cached_catalog(&self.paths.cache_dir, &policy).map_err(|err| {
                AppError::Validation {
                    field: "catalogCache".into(),
                    reason: format!(
                        "Cache katalog tidak tersedia. Segarkan katalog secara manual. ({err})"
                    ),
                }
            })?;
            CachedCatalog {
                catalog,
                source: CatalogSource::OfflineCache,
                warning: None,
            }
        };
        self.set_cached_catalog(Some(cached.clone()));
        Ok(cached)
    }

    /// Records the last detected store kind for each game ID.
    pub fn update_detected_stores(&self, pairs: impl IntoIterator<Item = (String, StoreKind)>) {
        let mut guard = Self::lock_unpoisoned(&self.detected_stores);
        guard.clear();
        for (id, store) in pairs {
            guard.insert(id, store);
        }
    }

    /// Looks up the last detected `StoreKind` for `game_id`, if known.
    pub fn detected_store_for(&self, game_id: &str) -> Option<StoreKind> {
        Self::lock_unpoisoned(&self.detected_stores)
            .get(game_id)
            .copied()
    }
}

/// Formats `CatalogSource` into the exact snake_case string expected by the frontend.
pub fn catalog_source_str(source: CatalogSource) -> String {
    match source {
        CatalogSource::Remote => "remote".to_string(),
        CatalogSource::NotModifiedCache => "not_modified_cache".to_string(),
        CatalogSource::OfflineCache => "offline_cache".to_string(),
        CatalogSource::LocalFile => "local_file".to_string(),
    }
}

/// Loads all persisted `InstallReceipt` files from `<data_dir>/receipts/`.
pub fn load_all_receipts(paths: &AppPaths) -> BTreeMap<String, InstallReceipt> {
    let mut receipts = BTreeMap::new();
    let dir = paths.receipts_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return receipts;
    };

    for entry_res in entries {
        let Ok(entry) = entry_res else {
            continue;
        };
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || !name.ends_with(".json") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Ok(Some(receipt)) = load_receipt(paths, stem) {
            receipts.insert(receipt.game_id.clone(), receipt);
        }
    }

    receipts
}

/// Recursively computes total byte size of all files under `dir` (0 if absent).
pub fn dir_size_bytes(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total: u64 = 0;
    for entry_res in entries {
        let Ok(entry) = entry_res else {
            continue;
        };
        let path = entry.path();
        if path.is_dir() {
            total = total.saturating_add(dir_size_bytes(&path));
        } else if let Ok(meta) = entry.metadata() {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

/// Returns current UTC timestamp formatted as RFC 3339 (`YYYY-MM-DDTHH:MM:SSZ`)
/// using pure stdlib without external date/time dependencies.
pub fn utc_now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    // Howard Hinnant's civil_from_days algorithm (days since 1970-01-01).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Maps a `tauri::async_runtime::JoinError` into an `AppErrorEnvelope`.
pub fn join_err_to_envelope(err: tauri::Error) -> AppErrorEnvelope {
    AppErrorEnvelope::internal(format!("background task failed: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_now_rfc3339_has_valid_iso8601_shape() {
        let ts = utc_now_rfc3339();
        assert_eq!(ts.len(), 20);
        assert!(ts.ends_with('Z'));
        assert_eq!(&ts[4..5], "-");
        assert_eq!(&ts[7..8], "-");
        assert_eq!(&ts[10..11], "T");
        assert_eq!(&ts[13..14], ":");
        assert_eq!(&ts[16..17], ":");
    }

    fn write_catalog(path: &Path, version: &str) {
        let manifest = serde_json::json!({
            "schemaVersion": 1,
            "catalogVersion": version,
            "updatedAt": "",
            "minAppVersion": "1.0.0"
        });
        fs::write(path, manifest.to_string()).unwrap();
    }

    fn catalog_state(dir: &Path) -> AppState {
        let source = dir.join("source.json");
        write_catalog(&source, "2.0.0");
        let config = AppConfig {
            auto_check_catalog: false,
            catalog_url: tauri::Url::from_file_path(source).unwrap().to_string(),
            ..Default::default()
        };
        AppState {
            paths: AppPaths {
                config_dir: dir.join("config"),
                data_dir: dir.join("data"),
                cache_dir: dir.to_owned(),
            },
            config: Arc::new(Mutex::new(config)),
            catalog: Default::default(),
            active_downloads: Default::default(),
            detected_stores: Default::default(),
        }
    }

    #[test]
    fn disabled_auto_check_reads_only_the_disk_cache() {
        let dir = tempfile::tempdir().unwrap();
        let state = catalog_state(dir.path());
        write_catalog(&dir.path().join("catalog.json"), "1.0.0");
        let cached = state.ensure_catalog().unwrap();
        assert_eq!(cached.catalog.catalog_version, "1.0.0");
        assert_eq!(cached.source, CatalogSource::OfflineCache);
        assert!(cached.warning.is_none());

        let refreshed = state.load_catalog(true).unwrap();
        assert_eq!(refreshed.catalog.catalog_version, "2.0.0");
        assert_eq!(refreshed.source, CatalogSource::LocalFile);
        assert_eq!(
            state.ensure_catalog().unwrap().catalog.catalog_version,
            "2.0.0"
        );
    }

    #[test]
    fn disabled_auto_check_never_fetches_on_missing_or_invalid_cache() {
        let dir = tempfile::tempdir().unwrap();
        let state = catalog_state(dir.path());
        assert!(state.ensure_catalog().is_err());
        fs::write(dir.path().join("catalog.json"), "not json").unwrap();
        assert!(state.ensure_catalog().is_err());
        assert!(state.cached_catalog().is_none());

        AppState::lock_unpoisoned(&state.config).auto_check_catalog = true;
        assert_eq!(
            state.ensure_catalog().unwrap().source,
            CatalogSource::LocalFile
        );
    }
}
