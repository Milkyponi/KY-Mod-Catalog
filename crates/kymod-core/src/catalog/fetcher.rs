//! Remote catalog fetcher with ETag conditional caching, offline fallback,
//! strict schema/URL validation, and `file://` local dry-run support.

use crate::catalog::url_guard::{
    validate_catalog_url, validate_cover_url, validate_download_hop, UrlPolicy,
};
use crate::core::error::{AppError, AppResult};
use crate::core::hash::is_valid_sha256_hex;
use crate::core::models::Catalog;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use url::Url;

/// Environment variable allowing creator dry-run override of the catalog URL
/// (including `file:///path/to/catalog.json`).
pub const KY_MOD_CATALOG_URL_ENV: &str = "KY_MOD_CATALOG_URL";

/// Maximum catalog JSON payload size accepted from network or disk (10 MiB).
pub const MAX_CATALOG_SIZE_BYTES: u64 = 10 * 1024 * 1024;

const MAX_CATALOG_REDIRECTS: usize = 5;
const CATALOG_CACHE_FILE: &str = "catalog.json";
const CATALOG_ETAG_FILE: &str = "catalog.etag";

/// Provenance of a fetched `Catalog`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogSource {
    Remote,
    NotModifiedCache,
    OfflineCache,
    LocalFile,
}

/// Outcome returned by [`fetch_catalog`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchCatalogResult {
    pub catalog: Catalog,
    pub source: CatalogSource,
    pub etag: Option<String>,
    pub warning: Option<String>,
}

/// Resolves the effective catalog URL, honoring `KY_MOD_CATALOG_URL` when set
/// and non-empty.
pub fn resolve_catalog_url(configured_url: &str) -> String {
    resolve_catalog_url_with(configured_url, |key| std::env::var(key).ok())
}

/// Testable helper for [`resolve_catalog_url`] with an injected env lookup.
pub fn resolve_catalog_url_with<F>(configured_url: &str, env_lookup: F) -> String
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(override_url) = env_lookup(KY_MOD_CATALOG_URL_ENV) {
        let trimmed = override_url.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    configured_url.to_string()
}

/// Validates all catalog entries against schema and security invariants:
/// - unique, non-empty game IDs
/// - valid 64-character hex `archiveSha256`
/// - valid `downloadUrl` at hop 0 via `url_guard`
/// - valid `coverImage` (when non-empty) via `url_guard`
pub fn validate_catalog_entries(catalog: &Catalog, policy: &UrlPolicy) -> AppResult<()> {
    let mut seen_ids = HashSet::with_capacity(catalog.games.len());

    for game in &catalog.games {
        let id = game.id.trim();
        if id.is_empty() {
            return Err(AppError::Validation {
                field: "games[].id".to_string(),
                reason: "game id cannot be empty".to_string(),
            });
        }
        if !seen_ids.insert(id.to_string()) {
            return Err(AppError::Validation {
                field: format!("games.{id}.id"),
                reason: format!("duplicate game id '{id}'"),
            });
        }

        if !is_valid_sha256_hex(&game.mod_spec.archive_sha256) {
            return Err(AppError::InvalidHashFormat {
                value: game.mod_spec.archive_sha256.clone(),
            });
        }

        validate_download_hop(&game.mod_spec.download_url, 0, policy)?;

        if !game.cover_image.trim().is_empty() {
            validate_cover_url(&game.cover_image, policy)?;
        }
    }

    Ok(())
}

/// Reads the disk cache without contacting the configured catalog source.
pub fn load_cached_catalog(cache_dir: &Path, policy: &UrlPolicy) -> AppResult<Catalog> {
    load_and_validate_catalog_file(&cache_dir.join(CATALOG_CACHE_FILE), policy)
}

/// Fetches, validates, and caches `catalog.json`.
///
/// - `file://...` URLs load directly from the local filesystem for creator
///   dry-run testing (still validated via [`validate_catalog_entries`]).
/// - HTTP(S) URLs are validated FIRST via `url_guard`; untrusted URLs ALWAYS
///   return `Err(AppError::UrlRejected)` and never silently fall back to cache.
/// - Sends `If-None-Match` when a cached `catalog.etag` + `catalog.json` exist.
/// - On `304 Not Modified`, loads and validates the cached catalog.
/// - On `200 OK`, parses, validates, and atomically persists `catalog.json` and
///   `catalog.etag`.
/// - On network failure, falls back to a valid cached `catalog.json` with a
///   warning string if available.
pub fn fetch_catalog(
    url: &str,
    cache_dir: &Path,
    policy: &UrlPolicy,
) -> AppResult<FetchCatalogResult> {
    if url.len() >= 7 && url[..7].eq_ignore_ascii_case("file://") {
        return load_local_file_catalog(url, policy);
    }

    // Security gate: untrusted URLs must NEVER fall back to cache.
    let initial_url = validate_catalog_url(url, policy)?;

    let cache_json_path = cache_dir.join(CATALOG_CACHE_FILE);
    let cache_etag_path = cache_dir.join(CATALOG_ETAG_FILE);

    let cached_etag = if cache_json_path.is_file() {
        read_optional_etag(&cache_etag_path)
    } else {
        None
    };

    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .build();

    match send_catalog_get(&agent, &initial_url, cached_etag.as_deref(), policy) {
        Ok(CatalogHttpResponse::NotModified) => {
            let catalog = load_cached_catalog(cache_dir, policy)?;
            Ok(FetchCatalogResult {
                catalog,
                source: CatalogSource::NotModifiedCache,
                etag: cached_etag,
                warning: None,
            })
        }
        Ok(CatalogHttpResponse::Ok { body, etag }) => {
            let catalog: Catalog =
                serde_json::from_slice(&body).map_err(|err| AppError::Serialization {
                    detail: format!("failed to parse remote catalog JSON: {err}"),
                })?;
            validate_catalog_entries(&catalog, policy)?;

            write_atomic(cache_dir, &cache_json_path, &body)?;
            if let Some(ref tag) = etag {
                write_atomic(cache_dir, &cache_etag_path, tag.as_bytes())?;
            }

            Ok(FetchCatalogResult {
                catalog,
                source: CatalogSource::Remote,
                etag,
                warning: None,
            })
        }
        Err(AppError::UrlRejected { url, reason }) => Err(AppError::UrlRejected { url, reason }),
        Err(net_err) => {
            if cache_json_path.is_file() {
                if let Ok(catalog) = load_cached_catalog(cache_dir, policy) {
                    return Ok(FetchCatalogResult {
                        catalog,
                        source: CatalogSource::OfflineCache,
                        etag: cached_etag,
                        warning: Some(format!(
                            "Using cached catalog (network unavailable: {net_err})"
                        )),
                    });
                }
            }
            Err(net_err)
        }
    }
}

enum CatalogHttpResponse {
    NotModified,
    Ok { body: Vec<u8>, etag: Option<String> },
}

fn send_catalog_get(
    agent: &ureq::Agent,
    initial_url: &Url,
    if_none_match: Option<&str>,
    policy: &UrlPolicy,
) -> AppResult<CatalogHttpResponse> {
    let mut current_url = initial_url.clone();

    for hop in 0..=MAX_CATALOG_REDIRECTS {
        let mut req = agent
            .get(current_url.as_str())
            .set("User-Agent", "KY-Mod-Catalog/0.1");
        if let Some(etag) = if_none_match {
            req = req.set("If-None-Match", etag);
        }

        let response = match req.call() {
            Ok(resp) => resp,
            Err(ureq::Error::Status(code, _)) => {
                return Err(AppError::Network {
                    url: current_url.to_string(),
                    detail: format!("HTTP status {code}"),
                });
            }
            Err(ureq::Error::Transport(transport)) => {
                return Err(AppError::Network {
                    url: current_url.to_string(),
                    detail: transport.to_string(),
                });
            }
        };

        let status = response.status();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_CATALOG_REDIRECTS {
                return Err(AppError::Network {
                    url: current_url.to_string(),
                    detail: format!("exceeded maximum redirects ({MAX_CATALOG_REDIRECTS})"),
                });
            }
            let location = response.header("Location").ok_or_else(|| AppError::Network {
                url: current_url.to_string(),
                detail: format!("redirect status {status} missing Location header"),
            })?;
            let resolved = current_url
                .join(location)
                .map_err(|err| AppError::UrlRejected {
                    url: location.to_string(),
                    reason: format!("invalid redirect Location: {err}"),
                })?;
            current_url = validate_download_hop(resolved.as_str(), hop + 1, policy)?;
            continue;
        }

        if status == 304 {
            return Ok(CatalogHttpResponse::NotModified);
        }

        if status == 200 {
            let etag = response
                .header("ETag")
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());

            let mut reader = response
                .into_reader()
                .take(MAX_CATALOG_SIZE_BYTES.saturating_add(1));
            let mut body = Vec::new();
            reader
                .read_to_end(&mut body)
                .map_err(|err| AppError::Network {
                    url: current_url.to_string(),
                    detail: format!("failed reading response body: {err}"),
                })?;

            if (body.len() as u64) > MAX_CATALOG_SIZE_BYTES {
                return Err(AppError::Network {
                    url: current_url.to_string(),
                    detail: format!(
                        "catalog payload exceeds maximum allowed size ({MAX_CATALOG_SIZE_BYTES} bytes)"
                    ),
                });
            }

            return Ok(CatalogHttpResponse::Ok { body, etag });
        }

        return Err(AppError::Network {
            url: current_url.to_string(),
            detail: format!("unexpected HTTP status {status}"),
        });
    }

    Err(AppError::Network {
        url: initial_url.to_string(),
        detail: "redirect loop terminated unexpectedly".to_string(),
    })
}

fn load_local_file_catalog(raw_url: &str, policy: &UrlPolicy) -> AppResult<FetchCatalogResult> {
    let parsed = Url::parse(raw_url).map_err(|err| AppError::UrlRejected {
        url: raw_url.to_string(),
        reason: format!("malformed file URL: {err}"),
    })?;
    let path: PathBuf = parsed
        .to_file_path()
        .map_err(|()| AppError::UrlRejected {
            url: raw_url.to_string(),
            reason: "file:// URL could not be converted to a local filesystem path".to_string(),
        })?;

    let catalog = load_and_validate_catalog_file(&path, policy)?;
    Ok(FetchCatalogResult {
        catalog,
        source: CatalogSource::LocalFile,
        etag: None,
        warning: None,
    })
}

fn load_and_validate_catalog_file(path: &Path, policy: &UrlPolicy) -> AppResult<Catalog> {
    let metadata = fs::metadata(path)
        .map_err(|err| AppError::io(format!("reading metadata for {}", path.display()), err))?;
    if metadata.len() > MAX_CATALOG_SIZE_BYTES {
        return Err(AppError::Validation {
            field: path.display().to_string(),
            reason: format!(
                "catalog file exceeds maximum allowed size ({MAX_CATALOG_SIZE_BYTES} bytes)"
            ),
        });
    }

    let bytes = fs::read(path)
        .map_err(|err| AppError::io(format!("reading catalog file {}", path.display()), err))?;
    let catalog: Catalog =
        serde_json::from_slice(&bytes).map_err(|err| AppError::Serialization {
            detail: format!("failed to parse catalog JSON at {}: {err}", path.display()),
        })?;
    validate_catalog_entries(&catalog, policy)?;
    Ok(catalog)
}

fn read_optional_etag(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn write_atomic(dir: &Path, target: &Path, data: &[u8]) -> AppResult<()> {
    fs::create_dir_all(dir)
        .map_err(|err| AppError::io(format!("creating cache directory {}", dir.display()), err))?;

    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("catalog");
    let tmp_path = dir.join(format!(".{file_name}.{}.tmp", std::process::id()));

    {
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp_path)
            .map_err(|err| {
                AppError::io(format!("creating temp cache file {}", tmp_path.display()), err)
            })?;
        file.write_all(data).map_err(|err| {
            AppError::io(format!("writing temp cache file {}", tmp_path.display()), err)
        })?;
        file.sync_all().map_err(|err| {
            AppError::io(format!("syncing temp cache file {}", tmp_path.display()), err)
        })?;
    }

    #[cfg(windows)]
    if target.exists() {
        fs::remove_file(target)
            .map_err(|err| AppError::io(format!("removing old {}", target.display()), err))?;
    }

    fs::rename(&tmp_path, target).map_err(|err| {
        let _ = fs::remove_file(&tmp_path);
        AppError::io(
            format!(
                "atomically replacing {} from {}",
                target.display(),
                tmp_path.display()
            ),
            err,
        )
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;
    use tempfile::tempdir;

    fn sample_catalog_json(sha256: &str, download_url: &str) -> String {
        format!(
            r#"{{
  "schemaVersion": 1,
  "catalogVersion": "1.0.0",
  "updatedAt": "2026-12-09T00:00:00Z",
  "minAppVersion": "1.0.0",
  "games": [
    {{
      "id": "hades",
      "title": "Hades",
      "developer": "Supergiant Games",
      "coverImage": "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/covers/hades.webp",
      "tags": ["Roguelike"],
      "storeIds": {{ "steam": "1145360" }},
      "fingerprints": {{ "requiredFiles": ["Content/main.sjson"], "processNames": ["Hades.exe"] }},
      "mod": {{
        "version": "1.0.0",
        "releasedAt": "2026-10-17",
        "author": "Milky Brain",
        "coverage": {{
          "percent": 100,
          "dialogueLang": "Bahasa Indonesia",
          "uiLang": "English",
          "summary": "Full dialogue"
        }},
        "strategy": "file_replace",
        "downloadUrl": "{download_url}",
        "archiveSizeBytes": 12345,
        "archiveSha256": "{sha256}",
        "stripPrefix": "HadesIndo/",
        "targetSubdir": ""
      }}
    }}
  ]
}}"#
        )
    }

    const VALID_SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const VALID_DL: &str =
        "https://github.com/Milkyponi/HadesIndoLocalization/releases/download/v1.0/HadesIndo-v1.0.zip";

    #[test]
    fn resolves_env_override_or_falls_back_to_configured_url() {
        let configured = "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/catalog.json";
        assert_eq!(
            resolve_catalog_url_with(configured, |_| None),
            configured
        );
        assert_eq!(
            resolve_catalog_url_with(configured, |_| Some("   ".to_string())),
            configured
        );
        assert_eq!(
            resolve_catalog_url_with(configured, |_| Some("file:///tmp/catalog.json".to_string())),
            "file:///tmp/catalog.json"
        );
    }

    #[test]
    fn loads_valid_local_file_url_and_rejects_bad_sha256() {
        let tmp = tempdir().expect("tempdir");
        let policy = UrlPolicy::default();

        let valid_path = tmp.path().join("catalog.json");
        fs::write(&valid_path, sample_catalog_json(VALID_SHA, VALID_DL)).expect("write catalog");
        let file_url = Url::from_file_path(&valid_path).expect("file url");

        let res = fetch_catalog(file_url.as_str(), tmp.path(), &policy).expect("fetch local");
        assert_eq!(res.source, CatalogSource::LocalFile);
        assert_eq!(res.catalog.games.len(), 1);
        assert_eq!(res.catalog.games[0].id, "hades");

        // Invalid SHA-256 must fail validation
        let bad_path = tmp.path().join("bad_catalog.json");
        fs::write(&bad_path, sample_catalog_json("not-a-valid-sha", VALID_DL)).expect("write bad");
        let bad_url = Url::from_file_path(&bad_path).expect("bad file url");
        let err = fetch_catalog(bad_url.as_str(), tmp.path(), &policy)
            .expect_err("invalid sha256 must fail");
        assert_eq!(err.code(), "INVALID_HASH_FORMAT");
    }

    #[test]
    fn http_200_saves_etag_then_304_hits_cache_then_offline_falls_back() {
        let tmp = tempdir().expect("tempdir");
        let cache_dir = tmp.path().join("cache");
        let policy = UrlPolicy::for_local_tests();
        let body = sample_catalog_json(VALID_SHA, VALID_DL);
        let body_for_server = body.clone();

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().expect("local addr");

        let server_thread = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
                let mut if_none_match = None;

                loop {
                    let mut line = String::new();
                    let n = reader.read_line(&mut line).expect("read header");
                    if n == 0 || line == "\r\n" || line == "\n" {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("If-None-Match") {
                            if_none_match = Some(v.trim().to_string());
                        }
                    }
                }

                if if_none_match.as_deref() == Some("\"v1-etag\"") {
                    let resp = "HTTP/1.1 304 Not Modified\r\nETag: \"v1-etag\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    stream.write_all(resp.as_bytes()).expect("write 304");
                } else {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"v1-etag\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body_for_server.len(),
                        body_for_server
                    );
                    stream.write_all(resp.as_bytes()).expect("write 200");
                }
            }
        });

        let url = format!("http://127.0.0.1:{}/catalog.json", addr.port());

        // 1st request -> 200 OK, saves catalog.json & catalog.etag
        let first = fetch_catalog(&url, &cache_dir, &policy).expect("first fetch");
        assert_eq!(first.source, CatalogSource::Remote);
        assert_eq!(first.etag.as_deref(), Some("\"v1-etag\""));
        assert!(cache_dir.join("catalog.json").is_file());
        assert!(cache_dir.join("catalog.etag").is_file());

        // 2nd request -> sends If-None-Match, gets 304 Not Modified
        let second = fetch_catalog(&url, &cache_dir, &policy).expect("second fetch");
        assert_eq!(second.source, CatalogSource::NotModifiedCache);
        assert_eq!(second.etag.as_deref(), Some("\"v1-etag\""));
        assert_eq!(second.catalog.games[0].id, "hades");

        server_thread.join().expect("server thread");

        // 3rd request -> server is now closed/unreachable, falls back to OfflineCache
        let third = fetch_catalog(&url, &cache_dir, &policy).expect("offline fallback");
        assert_eq!(third.source, CatalogSource::OfflineCache);
        assert!(third.warning.is_some());
        assert_eq!(third.catalog.games[0].id, "hades");
    }

    #[test]
    fn untrusted_url_never_falls_back_to_cache() {
        let tmp = tempdir().expect("tempdir");
        let cache_dir = tmp.path().join("cache");
        fs::create_dir_all(&cache_dir).expect("mkdir");
        fs::write(
            cache_dir.join("catalog.json"),
            sample_catalog_json(VALID_SHA, VALID_DL),
        )
        .expect("seed cache");

        let policy = UrlPolicy::default();
        let err = fetch_catalog(
            "https://evil.example.com/Milkyponi/ky-mod-catalog-data/catalog.json",
            &cache_dir,
            &policy,
        )
        .expect_err("untrusted URL must error even with cache present");
        assert_eq!(err.code(), "URL_REJECTED");
    }
}
