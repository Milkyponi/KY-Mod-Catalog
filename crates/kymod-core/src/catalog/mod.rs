//! Remote catalog fetching, strict URL allowlist guarding, and verified
//! resumable archive downloading.

pub mod downloader;
pub mod fetcher;
pub mod url_guard;

pub use downloader::{
    download_verified_file, part_path_for, DownloadOptions, DownloadProgress, DownloadSummary,
    DOWNLOAD_CHUNK_SIZE,
};
pub use fetcher::{
    fetch_catalog, resolve_catalog_url, resolve_catalog_url_with, validate_catalog_entries,
    CatalogSource, FetchCatalogResult, KY_MOD_CATALOG_URL_ENV,
};
pub use url_guard::{
    validate_catalog_url, validate_cover_url, validate_download_hop, UrlPolicy,
};
