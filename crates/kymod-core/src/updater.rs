//! Pure-Rust application auto-updater foundation.
//!
//! Supports SemVer comparison, strict GitHub Releases API allowlisting,
//! platform-specific asset selection (Linux `.AppImage` and Windows NSIS `.exe`),
//! verified update staging, and atomic Linux `.AppImage` in-place replacement.

use crate::catalog::downloader::{
    download_verified_file, part_path_for, DownloadOptions, DownloadProgress, DownloadSummary,
    DOWNLOAD_CHUNK_SIZE,
};
use crate::catalog::url_guard::{validate_download_hop, UrlPolicy};
use crate::core::error::{AppError, AppResult};
use crate::core::hash::{is_valid_sha256_hex, verify_sha256};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::ffi::OsString;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use url::Url;

/// Official GitHub Releases API endpoint for KY-Mod Catalog.
pub const OFFICIAL_RELEASE_API_URL: &str =
    "https://api.github.com/repos/Milkyponi/KY-Mod-Catalog/releases/latest";

/// Official GitHub Releases web page URL for manual fallback downloads.
pub const OFFICIAL_RELEASES_PAGE_URL: &str =
    "https://github.com/Milkyponi/KY-Mod-Catalog/releases";

const OFFICIAL_RELEASE_API_HOST: &str = "api.github.com";
const OFFICIAL_RELEASE_API_PATH: &str = "/repos/Milkyponi/KY-Mod-Catalog/releases/latest";
const MAX_UPDATE_REDIRECTS: usize = 5;

/// Semantic version parsed from strings such as `"1.0.0"`, `"v1.2.3"`, or `"1.0.0-rc.1"`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl SemVer {
    /// Parses a SemVer string (with optional leading `v`/`V` and optional `-prerelease`).
    pub fn parse(raw: &str) -> AppResult<Self> {
        let trimmed = raw.trim();
        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);

        if without_v.is_empty() {
            return Err(AppError::Validation {
                field: "semver".to_string(),
                reason: "version string cannot be empty".to_string(),
            });
        }

        let (without_build, maybe_build) = match without_v.split_once('+') {
            Some((left, build)) => (left, Some(build)),
            None => (without_v, None),
        };
        if let Some(build) = maybe_build {
            if build.is_empty()
                || build.split('.').any(|seg| {
                    seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            {
                return Err(AppError::Validation {
                    field: "semver".to_string(),
                    reason: format!("invalid build metadata in version '{raw}'"),
                });
            }
        }

        let (core, pre) = match without_build.split_once('-') {
            Some((left, pre_str)) => {
                if pre_str.is_empty()
                    || pre_str.split('.').any(|seg| {
                        seg.is_empty()
                            || !seg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    })
                {
                    return Err(AppError::Validation {
                        field: "semver".to_string(),
                        reason: format!("invalid prerelease identifier in version '{raw}'"),
                    });
                }
                (left, Some(pre_str.to_string()))
            }
            None => (without_build, None),
        };

        let parts: Vec<&str> = core.split('.').collect();
        if parts.len() != 3 {
            return Err(AppError::Validation {
                field: "semver".to_string(),
                reason: format!("expected MAJOR.MINOR.PATCH, got '{raw}'"),
            });
        }

        let parse_num = |seg: &str| -> AppResult<u64> {
            if seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()) {
                return Err(AppError::Validation {
                    field: "semver".to_string(),
                    reason: format!("invalid numeric component '{seg}' in version '{raw}'"),
                });
            }
            seg.parse::<u64>().map_err(|err| AppError::Validation {
                field: "semver".to_string(),
                reason: format!("numeric overflow in version '{raw}': {err}"),
            })
        };

        Ok(Self {
            major: parse_num(parts[0])?,
            minor: parse_num(parts[1])?,
            patch: parse_num(parts[2])?,
            pre,
        })
    }
}

impl fmt::Display for SemVer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.pre {
            Some(pre) => write!(f, "{}.{}.{}-{}", self.major, self.minor, self.patch, pre),
            None => write!(f, "{}.{}.{}", self.major, self.minor, self.patch),
        }
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                // Stable release has higher precedence than any prerelease.
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut a_iter = a.split('.');
    let mut b_iter = b.split('.');

    loop {
        match (a_iter.next(), b_iter.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(sa), Some(sb)) => {
                let ord = match (sa.parse::<u64>(), sb.parse::<u64>()) {
                    (Ok(na), Ok(nb)) => na.cmp(&nb),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => sa.cmp(sb),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: Deserializer<'de>,
{
    let opt = Option::deserialize(deserializer)?;
    Ok(opt.unwrap_or_default())
}

/// Subset of the GitHub Releases API JSON payload (`/releases/latest`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub tag_name: String,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub body: String,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub html_url: String,
    #[serde(default)]
    pub assets: Vec<ReleaseAsset>,
}

/// Single downloadable asset entry in a GitHub Release payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub size: u64,
    pub browser_download_url: String,
    #[serde(default)]
    pub digest: Option<String>,
}

/// Selected platform release asset paired with its optional validated SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectedReleaseAsset<'a> {
    pub asset: &'a ReleaseAsset,
    pub expected_sha256: Option<String>,
}

/// Structured update check result serialized to the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub release_notes: String,
    pub published_at: Option<String>,
    pub release_page_url: String,
    pub asset_name: Option<String>,
    pub asset_size_bytes: Option<u64>,
    pub download_url: Option<String>,
    pub expected_sha256: Option<String>,
    pub can_auto_apply: bool,
}

/// Validates that `raw` is either the exact official GitHub Releases API URL
/// (`https://api.github.com/repos/Milkyponi/KY-Mod-Catalog/releases/latest`)
/// or an `http://127.0.0.1:<port>/...` loopback URL when `policy.allow_insecure_local_for_tests`
/// is enabled.
pub fn validate_release_api_url(raw: &str, policy: &UrlPolicy) -> AppResult<Url> {
    if raw.is_empty() {
        return Err(AppError::UrlRejected {
            url: raw.to_string(),
            reason: "release API URL cannot be empty".to_string(),
        });
    }

    if raw
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return Err(AppError::UrlRejected {
            url: raw.to_string(),
            reason: "release API URL contains forbidden characters".to_string(),
        });
    }

    let url = Url::parse(raw).map_err(|err| AppError::UrlRejected {
        url: raw.to_string(),
        reason: format!("malformed release API URL: {err}"),
    })?;

    if !url.username().is_empty() || url.password().is_some() {
        return Err(AppError::UrlRejected {
            url: raw.to_string(),
            reason: "URL userinfo is forbidden".to_string(),
        });
    }

    if policy.allow_insecure_local_for_tests
        && url.scheme() == "http"
        && matches!(url.host_str(), Some("127.0.0.1"))
    {
        return Ok(url);
    }

    if url.scheme() != "https" {
        return Err(AppError::UrlRejected {
            url: raw.to_string(),
            reason: format!("scheme '{}' is not permitted; HTTPS is required", url.scheme()),
        });
    }

    let host = url.host_str().ok_or_else(|| AppError::UrlRejected {
        url: raw.to_string(),
        reason: "release API URL missing host".to_string(),
    })?;

    if !host.eq_ignore_ascii_case(OFFICIAL_RELEASE_API_HOST) {
        return Err(AppError::UrlRejected {
            url: raw.to_string(),
            reason: format!("host '{host}' is not allowed for release checks"),
        });
    }

    if !url.path().eq_ignore_ascii_case(OFFICIAL_RELEASE_API_PATH) {
        return Err(AppError::UrlRejected {
            url: raw.to_string(),
            reason: format!(
                "path '{}' is not allowed (expected '{}')",
                url.path(),
                OFFICIAL_RELEASE_API_PATH
            ),
        });
    }

    if url.query().is_some() || url.fragment().is_some() {
        return Err(AppError::UrlRejected {
            url: raw.to_string(),
            reason: "release API URL must not include query parameters or fragments".to_string(),
        });
    }

    Ok(url)
}

/// Extracts and validates a 64-char lowercase SHA-256 hex string from GitHub's
/// `digest` field (`"sha256:<64hex>"`).
pub fn extract_sha256_digest(digest: Option<&str>) -> Option<String> {
    let raw = digest?.trim();
    let (prefix, hex) = raw.split_once(':')?;
    if !prefix.eq_ignore_ascii_case("sha256") {
        return None;
    }
    let clean = hex.trim().to_ascii_lowercase();
    if is_valid_sha256_hex(&clean) {
        Some(clean)
    } else {
        None
    }
}

/// Selects the appropriate release asset for `target_os` (`"linux"` or `"windows"`).
///
/// - Linux: selects `.AppImage` (case-insensitive).
/// - Windows: prefers NSIS installer ending with `-setup.exe`, falling back to `.exe`,
///   and always skipping `.sig` / `.sha256` sidecar files.
pub fn select_platform_asset<'a>(
    assets: &'a [ReleaseAsset],
    target_os: &str,
) -> Option<SelectedReleaseAsset<'a>> {
    let is_sidecar = |lower: &str| {
        lower.ends_with(".sig")
            || lower.ends_with(".sha256")
            || lower.contains(".sig.")
            || lower.contains(".sha256.")
    };

    let chosen = if target_os.eq_ignore_ascii_case("linux") {
        assets.iter().find(|asset| {
            let lower = asset.name.to_ascii_lowercase();
            !is_sidecar(&lower) && lower.ends_with(".appimage")
        })
    } else if target_os.eq_ignore_ascii_case("windows") {
        assets
            .iter()
            .find(|asset| {
                let lower = asset.name.to_ascii_lowercase();
                !is_sidecar(&lower) && lower.ends_with("-setup.exe")
            })
            .or_else(|| {
                assets.iter().find(|asset| {
                    let lower = asset.name.to_ascii_lowercase();
                    !is_sidecar(&lower) && lower.ends_with(".exe")
                })
            })
    } else {
        None
    }?;

    let expected_sha256 = extract_sha256_digest(chosen.digest.as_deref());
    Some(SelectedReleaseAsset {
        asset: chosen,
        expected_sha256,
    })
}

fn is_linux_appimage_writable() -> bool {
    let Some(raw) = std::env::var_os("APPIMAGE") else {
        return false;
    };
    let path = PathBuf::from(raw);
    let Ok(meta) = fs::metadata(&path) else {
        return false;
    };
    if !meta.is_file() || meta.permissions().readonly() {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    fs::metadata(parent)
        .map(|pm| pm.is_dir() && !pm.permissions().readonly())
        .unwrap_or(false)
}

/// Checks GitHub Releases API for a newer version of KY-Mod Catalog.
///
/// Gracefully handles HTTP `404` (repository has no published release yet) by
/// returning `update_available: false` without error.
pub fn check_for_app_update(
    current_version: &str,
    release_api_url: &str,
    target_os: &str,
    policy: &UrlPolicy,
) -> AppResult<UpdateCheckResult> {
    let current_ver = SemVer::parse(current_version)?;
    let validated_url = validate_release_api_url(release_api_url, policy)?;

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(15))
        .build();

    let user_agent = format!("KY-Mod-Catalog/{current_ver}");
    let resp = match agent
        .get(validated_url.as_str())
        .set("User-Agent", &user_agent)
        .set("Accept", "application/vnd.github+json")
        .call()
    {
        Ok(resp) => resp,
        Err(ureq::Error::Status(404, _)) => {
            return Ok(UpdateCheckResult {
                current_version: current_ver.to_string(),
                latest_version: current_ver.to_string(),
                update_available: false,
                release_notes: "Belum ada rilis publik yang dipublikasikan.".to_string(),
                published_at: None,
                release_page_url: OFFICIAL_RELEASES_PAGE_URL.to_string(),
                asset_name: None,
                asset_size_bytes: None,
                download_url: None,
                expected_sha256: None,
                can_auto_apply: false,
            });
        }
        Err(ureq::Error::Status(code, _)) => {
            return Err(AppError::Network {
                url: validated_url.to_string(),
                detail: format!("GitHub Releases API returned HTTP {code}"),
            });
        }
        Err(ureq::Error::Transport(transport)) => {
            return Err(AppError::Network {
                url: validated_url.to_string(),
                detail: transport.to_string(),
            });
        }
    };

    let raw_body = resp.into_string().map_err(|err| AppError::Network {
        url: validated_url.to_string(),
        detail: format!("failed to read release manifest body: {err}"),
    })?;

    let manifest: ReleaseManifest =
        serde_json::from_str(&raw_body).map_err(|err| AppError::Serialization {
            detail: format!("failed to parse GitHub release manifest: {err}"),
        })?;

    let latest_ver = SemVer::parse(&manifest.tag_name)?;
    let update_available = latest_ver > current_ver;
    let release_page_url = if manifest.html_url.trim().is_empty() {
        OFFICIAL_RELEASES_PAGE_URL.to_string()
    } else {
        manifest.html_url.trim().to_string()
    };

    let selected = select_platform_asset(&manifest.assets, target_os);
    let (asset_name, asset_size_bytes, download_url, expected_sha256) = match selected {
        Some(sel) => {
            let validated_asset_url =
                validate_download_hop(&sel.asset.browser_download_url, 0, policy)?;
            (
                Some(sel.asset.name.clone()),
                Some(sel.asset.size),
                Some(validated_asset_url.to_string()),
                sel.expected_sha256,
            )
        }
        None => (None, None, None, None),
    };

    let can_auto_apply = update_available
        && download_url.is_some()
        && if target_os.eq_ignore_ascii_case("linux") {
            is_linux_appimage_writable()
        } else if target_os.eq_ignore_ascii_case("windows") {
            asset_name
                .as_deref()
                .is_some_and(|n| n.to_ascii_lowercase().ends_with(".exe"))
        } else {
            false
        };

    Ok(UpdateCheckResult {
        current_version: current_ver.to_string(),
        latest_version: latest_ver.to_string(),
        update_available,
        release_notes: manifest.body.trim().to_string(),
        published_at: manifest.published_at,
        release_page_url,
        asset_name,
        asset_size_bytes,
        download_url,
        expected_sha256,
        can_auto_apply,
    })
}

fn validate_asset_filename(asset_name: &str) -> AppResult<&str> {
    let trimmed = asset_name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        return Err(AppError::InvalidPath {
            path: asset_name.to_string(),
            reason: "release asset filename contains invalid path characters".to_string(),
        });
    }
    Ok(trimmed)
}

/// Downloads and stages an update asset into `<cache_dir>/updates/<asset_name>`.
///
/// When `expected_sha256` is present, delegates to [`download_verified_file`]
/// (or reuses an already verified cached copy). When `expected_sha256` is absent,
/// streams the asset with per-hop URL guard validation and computes its SHA-256
/// digest before atomically committing `.part` to the destination path.
pub fn prepare_and_stage_update<F>(
    download_url: &str,
    asset_name: &str,
    expected_sha256: Option<&str>,
    cache_dir: &Path,
    policy: &UrlPolicy,
    mut on_progress: F,
) -> AppResult<DownloadSummary>
where
    F: FnMut(DownloadProgress),
{
    let clean_name = validate_asset_filename(asset_name)?;
    let updates_dir = cache_dir.join("updates");
    fs::create_dir_all(&updates_dir).map_err(|err| {
        AppError::io(
            format!("creating updates cache directory {}", updates_dir.display()),
            err,
        )
    })?;
    let dest_path = updates_dir.join(clean_name);

    if let Some(sha) = expected_sha256 {
        if dest_path.is_file() && verify_sha256(&dest_path, sha).unwrap_or(false) {
            let size = fs::metadata(&dest_path).map(|m| m.len()).unwrap_or(0);
            on_progress(DownloadProgress {
                bytes_downloaded: size,
                total_bytes: Some(size),
                resumed_from: size,
            });
            return Ok(DownloadSummary {
                dest_path,
                bytes_written: size,
                resumed_from: size,
                sha256: sha.to_ascii_lowercase(),
            });
        }

        let mut opts = DownloadOptions::new(sha);
        opts.policy = policy.clone();
        return download_verified_file(download_url, &dest_path, &opts, on_progress);
    }

    stream_update_without_expected_hash(download_url, &dest_path, policy, on_progress)
}

fn stream_update_without_expected_hash<F>(
    download_url: &str,
    dest_path: &Path,
    policy: &UrlPolicy,
    mut on_progress: F,
) -> AppResult<DownloadSummary>
where
    F: FnMut(DownloadProgress),
{
    let mut current_url = validate_download_hop(download_url, 0, policy)?;

    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .build();

    let mut response = None;
    for hop in 0..=MAX_UPDATE_REDIRECTS {
        let resp = match agent
            .get(current_url.as_str())
            .set("User-Agent", "KY-Mod-Catalog-Updater")
            .call()
        {
            Ok(r) => r,
            Err(ureq::Error::Status(code, _)) => {
                return Err(AppError::Network {
                    url: current_url.to_string(),
                    detail: format!("unexpected HTTP status {code}"),
                });
            }
            Err(ureq::Error::Transport(transport)) => {
                return Err(AppError::Network {
                    url: current_url.to_string(),
                    detail: transport.to_string(),
                });
            }
        };

        let status = resp.status();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_UPDATE_REDIRECTS {
                return Err(AppError::Network {
                    url: current_url.to_string(),
                    detail: format!("exceeded maximum redirects ({MAX_UPDATE_REDIRECTS})"),
                });
            }
            let location = resp.header("Location").ok_or_else(|| AppError::Network {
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

        if status != 200 {
            return Err(AppError::Network {
                url: current_url.to_string(),
                detail: format!("unexpected HTTP status {status}"),
            });
        }
        response = Some(resp);
        break;
    }

    let resp = response.ok_or_else(|| AppError::Network {
        url: current_url.to_string(),
        detail: "update download ended without response".to_string(),
    })?;

    let total_bytes = resp
        .header("Content-Length")
        .and_then(|v| v.trim().parse::<u64>().ok());

    let part_path = part_path_for(dest_path);
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&part_path)
        .map_err(|err| {
            AppError::io(
                format!("creating staged update file {}", part_path.display()),
                err,
            )
        })?;

    let mut hasher = Sha256::new();
    let mut reader = resp.into_reader();
    let mut buf = vec![0u8; DOWNLOAD_CHUNK_SIZE];
    let mut bytes_downloaded: u64 = 0;

    loop {
        let n = reader.read(&mut buf).map_err(|err| AppError::Network {
            url: current_url.to_string(),
            detail: format!("update stream read interrupted: {err}"),
        })?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|err| {
            AppError::io(
                format!("writing staged update chunk to {}", part_path.display()),
                err,
            )
        })?;
        hasher.update(&buf[..n]);
        bytes_downloaded = bytes_downloaded.saturating_add(n as u64);
        on_progress(DownloadProgress {
            bytes_downloaded,
            total_bytes,
            resumed_from: 0,
        });
    }

    file.flush().map_err(|err| {
        AppError::io(
            format!("flushing staged update file {}", part_path.display()),
            err,
        )
    })?;
    file.sync_all().map_err(|err| {
        AppError::io(
            format!("syncing staged update file {}", part_path.display()),
            err,
        )
    })?;
    drop(file);

    #[cfg(windows)]
    if dest_path.exists() {
        fs::remove_file(dest_path).map_err(|err| {
            AppError::io(
                format!("removing previous staged update {}", dest_path.display()),
                err,
            )
        })?;
    }

    fs::rename(&part_path, dest_path).map_err(|err| {
        AppError::io(
            format!(
                "committing staged update {} -> {}",
                part_path.display(),
                dest_path.display()
            ),
            err,
        )
    })?;

    let digest = hasher.finalize();
    let mut sha256 = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut sha256, "{byte:02x}");
    }

    Ok(DownloadSummary {
        dest_path: dest_path.to_path_buf(),
        bytes_written: bytes_downloaded,
        resumed_from: 0,
        sha256,
    })
}

fn append_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut os: OsString = path.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// Atomically replaces `current_appimage_path` with `staged_path`.
///
/// Stages a sibling `<appimage>.new`, applies executable permissions (`0o755` on Unix),
/// backs up the current binary to `<appimage>.bak`, renames `.new` into place, and
/// restores `.bak` automatically if the swap fails.
pub fn apply_linux_appimage_swap(
    staged_path: &Path,
    current_appimage_path: &Path,
) -> AppResult<()> {
    if !staged_path.is_file() {
        return Err(AppError::NotFound {
            resource: format!("staged update binary '{}'", staged_path.display()),
        });
    }
    if !current_appimage_path.is_file() {
        return Err(AppError::NotFound {
            resource: format!("current AppImage '{}'", current_appimage_path.display()),
        });
    }

    let new_path = append_suffix(current_appimage_path, ".new");
    let bak_path = append_suffix(current_appimage_path, ".bak");

    fs::copy(staged_path, &new_path).map_err(|err| {
        AppError::io(
            format!(
                "staging new AppImage {} -> {}",
                staged_path.display(),
                new_path.display()
            ),
            err,
        )
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o755);
        if let Err(err) = fs::set_permissions(&new_path, perms) {
            let _ = fs::remove_file(&new_path);
            return Err(AppError::io(
                format!("setting executable mode 0755 on {}", new_path.display()),
                err,
            ));
        }
    }

    if bak_path.exists() {
        let _ = fs::remove_file(&bak_path);
    }

    if let Err(err) = fs::rename(current_appimage_path, &bak_path) {
        let _ = fs::remove_file(&new_path);
        return Err(AppError::io(
            format!(
                "backing up current AppImage {} -> {}",
                current_appimage_path.display(),
                bak_path.display()
            ),
            err,
        ));
    }

    if let Err(err) = fs::rename(&new_path, current_appimage_path) {
        // Attempt automatic rollback from .bak before returning the error.
        let _ = fs::rename(&bak_path, current_appimage_path);
        let _ = fs::remove_file(&new_path);
        return Err(AppError::io(
            format!(
                "replacing AppImage {} -> {}",
                new_path.display(),
                current_appimage_path.display()
            ),
            err,
        ));
    }

    let _ = fs::remove_file(&bak_path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::hash::sha256_bytes;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;
    use tempfile::tempdir;

    fn read_http_request(stream: &std::net::TcpStream) -> String {
        let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
        let mut req_line = String::new();
        reader.read_line(&mut req_line).expect("read request line");
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).expect("read header");
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
        }
        req_line
    }

    #[test]
    fn semver_parsing_and_ordering_follow_spec() {
        let v010 = SemVer::parse("0.1.0").expect("parse 0.1.0");
        let v100 = SemVer::parse("1.0.0").expect("parse 1.0.0");
        let vv100 = SemVer::parse("v1.0.0").expect("parse v1.0.0");
        let v100_rc1 = SemVer::parse("1.0.0-rc.1").expect("parse 1.0.0-rc.1");
        let v100_rc2 = SemVer::parse("1.0.0-rc.2").expect("parse 1.0.0-rc.2");
        let v100_beta = SemVer::parse("1.0.0-beta.10").expect("parse 1.0.0-beta.10");

        assert!(v010 < v100);
        assert!(v100_rc1 < v100);
        assert!(v100_rc1 < v100_rc2);
        assert!(v100_beta < v100_rc1);
        assert_eq!(v100, vv100);

        for invalid in ["", "1.0", "1.0.0.0", "v1.2.x", "1.0.0-", "1.0.0-alpha..1"] {
            let err = SemVer::parse(invalid).expect_err(&format!("expected invalid: {invalid}"));
            assert_eq!(err.code(), "VALIDATION_ERROR");
        }
    }

    #[test]
    fn selects_platform_assets_and_extracts_sha256_digest() {
        let digest_linux = format!("sha256:{}", "a".repeat(64));
        let digest_win = format!("SHA256:{}", "B".repeat(64));
        let assets = vec![
            ReleaseAsset {
                name: "KY-Mod-Catalog_1.0.0_x64-setup.exe.sig".to_string(),
                size: 128,
                browser_download_url: "https://github.com/Milkyponi/KY-Mod-Catalog/releases/download/v1.0.0/setup.exe.sig".to_string(),
                digest: None,
            },
            ReleaseAsset {
                name: "KY-Mod-Catalog_1.0.0_amd64.AppImage".to_string(),
                size: 52_000_000,
                browser_download_url: "https://github.com/Milkyponi/KY-Mod-Catalog/releases/download/v1.0.0/KY-Mod-Catalog_1.0.0_amd64.AppImage".to_string(),
                digest: Some(digest_linux),
            },
            ReleaseAsset {
                name: "KY-Mod-Catalog_1.0.0_x64-setup.exe".to_string(),
                size: 18_500_000,
                browser_download_url: "https://github.com/Milkyponi/KY-Mod-Catalog/releases/download/v1.0.0/KY-Mod-Catalog_1.0.0_x64-setup.exe".to_string(),
                digest: Some(digest_win),
            },
        ];

        let linux = select_platform_asset(&assets, "linux").expect("linux asset");
        assert!(linux.asset.name.ends_with(".AppImage"));
        assert_eq!(linux.expected_sha256, Some("a".repeat(64)));

        let win = select_platform_asset(&assets, "windows").expect("windows asset");
        assert!(win.asset.name.ends_with("-setup.exe"));
        assert_eq!(win.expected_sha256, Some("b".repeat(64)));
    }

    #[test]
    fn check_for_app_update_handles_http_200_update_available() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let port = addr.port();

        let body = serde_json::json!({
            "tag_name": "v1.2.0",
            "body": "Perbaikan pemindai Faugus dan dukungan update otomatis.",
            "published_at": "2026-12-10T10:00:00Z",
            "html_url": "https://github.com/Milkyponi/KY-Mod-Catalog/releases/tag/v1.2.0",
            "assets": [
                {
                    "name": "KY-Mod-Catalog_1.2.0_amd64.AppImage",
                    "size": 42000000,
                    "browser_download_url": format!("http://127.0.0.1:{port}/KY-Mod-Catalog_1.2.0_amd64.AppImage"),
                    "digest": format!("sha256:{}", "c".repeat(64))
                },
                {
                    "name": "KY-Mod-Catalog_1.2.0_x64-setup.exe",
                    "size": 16000000,
                    "browser_download_url": format!("http://127.0.0.1:{port}/KY-Mod-Catalog_1.2.0_x64-setup.exe"),
                    "digest": format!("sha256:{}", "d".repeat(64))
                }
            ]
        })
        .to_string();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _ = read_http_request(&stream);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).expect("write 200");
        });

        let result = check_for_app_update(
            "0.1.0",
            &format!("http://127.0.0.1:{port}/repos/Milkyponi/KY-Mod-Catalog/releases/latest"),
            "windows",
            &UrlPolicy::for_local_tests(),
        )
        .expect("check should succeed");

        server.join().expect("server");
        assert!(result.update_available);
        assert_eq!(result.current_version, "0.1.0");
        assert_eq!(result.latest_version, "1.2.0");
        assert_eq!(
            result.asset_name.as_deref(),
            Some("KY-Mod-Catalog_1.2.0_x64-setup.exe")
        );
        assert_eq!(result.expected_sha256, Some("d".repeat(64)));
        assert!(result.can_auto_apply);
    }

    #[test]
    fn check_for_app_update_handles_http_404_gracefully() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _ = read_http_request(&stream);
            let body = r#"{"message":"Not Found"}"#;
            let resp = format!(
                "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).expect("write 404");
        });

        let result = check_for_app_update(
            "0.1.0",
            &format!(
                "http://127.0.0.1:{}/repos/Milkyponi/KY-Mod-Catalog/releases/latest",
                addr.port()
            ),
            "linux",
            &UrlPolicy::for_local_tests(),
        )
        .expect("404 should return graceful no-release result");

        server.join().expect("server");
        assert!(!result.update_available);
        assert_eq!(result.current_version, "0.1.0");
        assert_eq!(result.latest_version, "0.1.0");
        assert_eq!(
            result.release_notes,
            "Belum ada rilis publik yang dipublikasikan."
        );
        assert!(!result.can_auto_apply);
    }

    #[test]
    fn rejects_untrusted_release_api_urls() {
        let policy = UrlPolicy::default();
        assert!(validate_release_api_url(OFFICIAL_RELEASE_API_URL, &policy).is_ok());

        for bad in [
            "https://api.github.com/repos/EvilOrg/KY-Mod-Catalog/releases/latest",
            "https://evil.example.com/repos/Milkyponi/KY-Mod-Catalog/releases/latest",
            "http://api.github.com/repos/Milkyponi/KY-Mod-Catalog/releases/latest",
            "http://127.0.0.1:8080/releases/latest",
            "https://api.github.com/repos/Milkyponi/KY-Mod-Catalog/releases/latest?foo=bar",
        ] {
            let err = check_for_app_update("0.1.0", bad, "linux", &policy)
                .expect_err(&format!("expected rejection for {bad}"));
            assert_eq!(err.code(), "URL_REJECTED");
        }
    }

    #[test]
    fn prepare_and_stage_update_downloads_and_verifies_asset() {
        let payload = b"fake-appimage-binary-payload-v1.2.0".to_vec();
        let expected_sha = sha256_bytes(&payload);
        let server_payload = payload.clone();

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let _ = read_http_request(&stream);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                server_payload.len()
            );
            stream.write_all(header.as_bytes()).expect("write header");
            stream.write_all(&server_payload).expect("write body");
        });

        let tmp = tempdir().expect("tempdir");
        let summary = prepare_and_stage_update(
            &format!("http://127.0.0.1:{}/app.AppImage", addr.port()),
            "KY-Mod-Catalog_1.2.0_amd64.AppImage",
            Some(&expected_sha),
            tmp.path(),
            &UrlPolicy::for_local_tests(),
            |_| {},
        )
        .expect("stage update");

        server.join().expect("server");
        assert_eq!(summary.sha256, expected_sha);
        assert_eq!(fs::read(&summary.dest_path).expect("read staged"), payload);
    }

    #[test]
    fn linux_appimage_swap_replaces_target_bytes_and_sets_executable_mode() {
        let tmp = tempdir().expect("tempdir");
        let current = tmp.path().join("KY-Mod-Catalog.AppImage");
        let staged = tmp.path().join("staged.AppImage");

        fs::write(&current, b"old-appimage-v0.1.0").expect("write old");
        fs::write(&staged, b"new-appimage-v1.2.0-bytes").expect("write staged");

        apply_linux_appimage_swap(&staged, &current).expect("swap should succeed");

        assert_eq!(
            fs::read(&current).expect("read swapped"),
            b"new-appimage-v1.2.0-bytes"
        );
        assert!(!append_suffix(&current, ".new").exists());
        assert!(!append_suffix(&current, ".bak").exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&current)
                .expect("meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o755);
        }
    }
}
