//! Core library for KY-Mod Catalog.
//!
//! Pure Rust foundation with zero UI/Tauri dependencies and zero game-specific
//! hardcoding. All game metadata, installation strategies, and conflict rules
//! are data-driven via the catalog schema.

pub mod catalog;
pub mod core;
pub mod installer;
pub mod scanner;
pub mod updater;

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
pub use crate::installer::archive::{extract_archive_safely, ExtractSpec};
pub use crate::installer::backup::{
    backup_file_if_needed, check_restore_guard, delete_receipt, load_receipt,
    quarantine_conflict_paths, receipt_path, save_receipt,
};
pub use crate::installer::inspector::{find_glob_matches, glob_match_segment, inspect_target};
pub use crate::installer::preflight::{
    run_preflight, DiskSpaceChecker, HostDiskSpaceChecker, HostProcessChecker, PreflightRequest,
    ProcessChecker,
};
pub use crate::installer::strategies::heaps_pak::{
    adler32, inspect_pak_integrity, patch_heaps_pak, restore_heaps_pak, scan_pak_header,
    HeapsPakBackupMetadata, PakEntryMeta, PakHeader,
};
pub use crate::installer::tx::FileTransaction;
pub use crate::installer::{
    inspect_mod_archive, install_mod_from_archive, resolve_variant_subdir, restore_mod,
    InstallContext, InstallDecision, InstallOptions, InstallOutcome, RestoreOptions,
};
pub use crate::scanner::manual::{check_fingerprints, validate_manual_folder, ManualFolderMatch};
pub use crate::scanner::proton::{find_steam_proton_prefix, resolve_appdata_roaming};
pub use crate::scanner::{
    scan_library, slugify, GameStoreScanner, RawDetectedGame, ScanContext, ScanOutput, ScanWarning,
};
pub use crate::updater::{
    apply_linux_appimage_swap, check_for_app_update, extract_sha256_digest,
    prepare_and_stage_update, select_platform_asset, validate_release_api_url, ReleaseAsset,
    ReleaseManifest, SelectedReleaseAsset, SemVer, UpdateCheckResult, OFFICIAL_RELEASES_PAGE_URL,
    OFFICIAL_RELEASE_API_URL,
};
