//! Core library for KY-Mod Catalog.
//!
//! Pure Rust foundation with zero UI/Tauri dependencies and zero game-specific
//! hardcoding. All game metadata, installation strategies, and conflict rules
//! are data-driven via the catalog schema.

pub mod catalog;
pub mod core;
pub mod scanner;

pub use crate::catalog::{
    download_verified_file, fetch_catalog, part_path_for, resolve_catalog_url,
    resolve_catalog_url_with, validate_catalog_entries, validate_catalog_url, validate_cover_url,
    validate_download_hop, CatalogSource, DownloadOptions, DownloadProgress, DownloadSummary,
    FetchCatalogResult, UrlPolicy, DOWNLOAD_CHUNK_SIZE, KY_MOD_CATALOG_URL_ENV,
};

pub use crate::core::config::{
    load_config, resolve_app_paths, resolve_current_app_paths, save_config, AppPaths, Platform,
    KY_MOD_DATA_DIR_ENV, MAX_CONFIG_SIZE_BYTES,
};
pub use crate::core::error::{AppError, AppResult};
pub use crate::core::hash::{
    is_valid_sha256_hex, require_sha256, sha256_bytes, sha256_file, sha256_reader, verify_sha256,
    HASH_BUFFER_SIZE,
};
pub use crate::core::models::{
    AppConfig, Catalog, CatalogGame, ConflictMatch, ConflictRule, ConflictSeverity, DetectedGame,
    FileAction, FileInspectionDetail, GameFingerprints, InspectionReport, InspectionStatus,
    InstallReceipt, InstallStrategy, InstalledFileRecord, ManualGameEntry, ModCoverage, ModSpec,
    ModVariant, PlatformHints, ScannerConfig, StoreIds, StoreKind,
};
pub use crate::core::path_resolver::{
    normalize_rel_path, resolve_case_insensitive, resolve_safe_path,
};
pub use crate::scanner::manual::{check_fingerprints, validate_manual_folder, ManualFolderMatch};
pub use crate::scanner::proton::{find_steam_proton_prefix, resolve_appdata_roaming};
pub use crate::scanner::{
    scan_library, slugify, GameStoreScanner, RawDetectedGame, ScanContext, ScanOutput, ScanWarning,
};
