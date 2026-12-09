//! Strict URL allowlist and per-hop redirect guard.
//!
//! All network URLs (catalog manifests, mod archives, cover images, and every
//! redirect hop) are parsed with the `url` crate and validated against an
//! explicit host and path-prefix policy—never substring matching.

use crate::core::error::{AppError, AppResult};
use url::Url;

/// Host and path policy governing permitted catalog, download, and cover URLs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UrlPolicy {
    /// Hosts allowed for initial (hop 0) catalog and download URLs.
    pub allowed_initial_hosts: Vec<String>,
    /// Required leading path prefix on initial GitHub URLs (case-insensitive
    /// owner check on the first path segment; requires `/<owner>/<repo>/...`).
    pub allowed_initial_path_prefix: String,
    /// Hosts allowed on redirect hops (`hop > 0`), including GitHub release
    /// asset CDN domains.
    pub allowed_redirect_hosts: Vec<String>,
    /// Allows `http://127.0.0.1:<port>/...` exclusively for local mock-HTTP
    /// unit tests. Always `false` in production defaults.
    pub allow_insecure_local_for_tests: bool,
}

impl Default for UrlPolicy {
    fn default() -> Self {
        Self {
            allowed_initial_hosts: vec![
                "raw.githubusercontent.com".to_string(),
                "github.com".to_string(),
            ],
            allowed_initial_path_prefix: "/Milkyponi/".to_string(),
            allowed_redirect_hosts: vec![
                "raw.githubusercontent.com".to_string(),
                "github.com".to_string(),
                "objects.githubusercontent.com".to_string(),
                "release-assets.githubusercontent.com".to_string(),
            ],
            allow_insecure_local_for_tests: false,
        }
    }
}

impl UrlPolicy {
    /// Returns a policy with `allow_insecure_local_for_tests = true` for
    /// deterministic localhost mock-HTTP tests.
    pub fn for_local_tests() -> Self {
        Self {
            allow_insecure_local_for_tests: true,
            ..Self::default()
        }
    }

    fn expected_owner(&self) -> Option<&str> {
        let trimmed = self.allowed_initial_path_prefix.trim_matches('/');
        trimmed.split('/').next().filter(|seg| !seg.is_empty())
    }

    fn is_initial_host(&self, host: &str) -> bool {
        self.allowed_initial_hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(host))
    }

    fn is_redirect_host(&self, host: &str) -> bool {
        self.allowed_redirect_hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(host))
    }
}

fn reject(raw: &str, reason: impl Into<String>) -> AppError {
    AppError::UrlRejected {
        url: raw.to_string(),
        reason: reason.into(),
    }
}

fn is_loopback_127(url: &Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1"))
}

fn is_allowed_local_test_url(url: &Url, policy: &UrlPolicy) -> bool {
    policy.allow_insecure_local_for_tests && url.scheme() == "http" && is_loopback_127(url)
}

/// Checks raw URL string before `Url::parse` normalizes away `..` segments.
fn has_raw_dotdot_segment(raw: &str) -> bool {
    let Some(after_scheme) = raw.split_once("://").map(|(_, rest)| rest) else {
        return false;
    };
    let path_and_rest = match after_scheme.find('/') {
        Some(idx) => &after_scheme[idx..],
        None => return false,
    };
    let path_only = path_and_rest
        .split(['?', '#'])
        .next()
        .unwrap_or(path_and_rest);

    for seg in path_only.split('/') {
        if seg == ".." {
            return true;
        }
        let lower = seg.to_ascii_lowercase();
        if lower == "%2e%2e" || lower == ".%2e" || lower == "%2e." {
            return true;
        }
    }
    false
}

/// Performs common structural, scheme, userinfo, and traversal checks.
fn parse_and_check_basics(raw: &str, policy: &UrlPolicy) -> AppResult<Url> {
    if raw.is_empty() {
        return Err(reject(raw, "URL cannot be empty"));
    }

    if raw
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return Err(reject(
            raw,
            "URL contains forbidden whitespace, control characters, or backslashes",
        ));
    }

    if has_raw_dotdot_segment(raw) {
        return Err(reject(raw, "URL path contains forbidden '..' segment"));
    }

    let url = Url::parse(raw).map_err(|err| reject(raw, format!("malformed URL: {err}")))?;

    if !url.username().is_empty() || url.password().is_some() {
        return Err(reject(raw, "URL userinfo ('user@host') is forbidden"));
    }

    if url.host_str().is_none() {
        return Err(reject(raw, "URL must specify a valid host"));
    }

    if let Some(segments) = url.path_segments() {
        for seg in segments {
            if seg == ".." {
                return Err(reject(raw, "URL path contains forbidden '..' segment"));
            }
        }
    }

    let scheme_ok = url.scheme() == "https" || is_allowed_local_test_url(&url, policy);
    if !scheme_ok {
        return Err(reject(
            raw,
            format!("scheme '{}' is not permitted; HTTPS is required", url.scheme()),
        ));
    }

    Ok(url)
}

/// Verifies that `url` has at least `/<owner>/<repo>/<resource>` matching the
/// policy's owner prefix (case-insensitive on the owner segment).
fn check_owner_repo_path(raw: &str, url: &Url, policy: &UrlPolicy) -> AppResult<()> {
    let expected_owner = policy.expected_owner().ok_or_else(|| {
        reject(
            raw,
            "URL policy has empty allowed_initial_path_prefix owner",
        )
    })?;

    let segments: Vec<&str> = url
        .path_segments()
        .map(|iter| iter.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();

    if segments.len() < 3 {
        return Err(reject(
            raw,
            format!(
                "URL path must include '/{expected_owner}/<repo>/<resource>', got '{}'",
                url.path()
            ),
        ));
    }

    if !segments[0].eq_ignore_ascii_case(expected_owner) {
        return Err(reject(
            raw,
            format!(
                "repository owner '{}' is not allowed (expected '{}')",
                segments[0], expected_owner
            ),
        ));
    }

    Ok(())
}

/// Validates a remote catalog manifest URL (must be an allowed initial host
/// under the configured owner/repo path).
pub fn validate_catalog_url(raw: &str, policy: &UrlPolicy) -> AppResult<Url> {
    let url = parse_and_check_basics(raw, policy)?;

    if is_allowed_local_test_url(&url, policy) {
        return Ok(url);
    }

    let host = url
        .host_str()
        .ok_or_else(|| reject(raw, "URL missing host"))?;

    if !policy.is_initial_host(host) {
        return Err(reject(
            raw,
            format!("host '{host}' is not in allowed catalog hosts"),
        ));
    }

    check_owner_repo_path(raw, &url, policy)?;
    Ok(url)
}

/// Validates a download URL at redirect hop `hop`.
///
/// - At `hop == 0`: only `allowed_initial_hosts` with the required owner/repo
///   path prefix are allowed. CDN hosts (`objects.githubusercontent.com`,
///   `release-assets.githubusercontent.com`) are strictly rejected at `hop == 0`.
/// - At `hop > 0`: `allowed_redirect_hosts` are allowed. If a redirect points
///   back to an initial host (`github.com` / `raw.githubusercontent.com`), the
///   owner/repo path prefix is still enforced.
pub fn validate_download_hop(raw: &str, hop: usize, policy: &UrlPolicy) -> AppResult<Url> {
    let url = parse_and_check_basics(raw, policy)?;

    if is_allowed_local_test_url(&url, policy) {
        return Ok(url);
    }

    let host = url
        .host_str()
        .ok_or_else(|| reject(raw, "URL missing host"))?;

    if hop == 0 {
        if !policy.is_initial_host(host) {
            return Err(reject(
                raw,
                format!("initial download host '{host}' is not allowed"),
            ));
        }
        check_owner_repo_path(raw, &url, policy)?;
    } else {
        if !policy.is_redirect_host(host) {
            return Err(reject(
                raw,
                format!("redirect host '{host}' (hop {hop}) is not allowed"),
            ));
        }
        if policy.is_initial_host(host) {
            check_owner_repo_path(raw, &url, policy)?;
        }
    }

    Ok(url)
}

/// Validates a game cover image URL.
///
/// Strictly requires `https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/...`
/// with a `.webp`, `.png`, or `.jpg` file extension (ignoring query string).
pub fn validate_cover_url(raw: &str, policy: &UrlPolicy) -> AppResult<Url> {
    let url = parse_and_check_basics(raw, policy)?;

    let path_lower = url.path().to_ascii_lowercase();
    let has_allowed_ext = path_lower.ends_with(".webp")
        || path_lower.ends_with(".png")
        || path_lower.ends_with(".jpg");
    if !has_allowed_ext {
        return Err(reject(
            raw,
            "cover image URL must end with .webp, .png, or .jpg",
        ));
    }

    if is_allowed_local_test_url(&url, policy) {
        return Ok(url);
    }

    let host = url
        .host_str()
        .ok_or_else(|| reject(raw, "URL missing host"))?;
    if !host.eq_ignore_ascii_case("raw.githubusercontent.com") {
        return Err(reject(
            raw,
            format!("cover image host '{host}' must be raw.githubusercontent.com"),
        ));
    }

    let expected_owner = policy.expected_owner().ok_or_else(|| {
        reject(
            raw,
            "URL policy has empty allowed_initial_path_prefix owner",
        )
    })?;

    let segments: Vec<&str> = url
        .path_segments()
        .map(|iter| iter.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();

    if segments.len() < 3
        || !segments[0].eq_ignore_ascii_case(expected_owner)
        || !segments[1].eq_ignore_ascii_case("ky-mod-catalog-data")
    {
        return Err(reject(
            raw,
            format!(
                "cover image must live under '/{expected_owner}/ky-mod-catalog-data/...', got '{}'",
                url.path()
            ),
        ));
    }

    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_official_catalog_download_and_redirect_hops() {
        let policy = UrlPolicy::default();

        assert!(validate_catalog_url(
            "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/catalog.json",
            &policy
        )
        .is_ok());

        // Case-insensitive owner segment is permitted
        assert!(validate_download_hop(
            "https://github.com/milkyponi/HadesIndoLocalization/releases/download/v1.0/HadesIndo-v1.0.zip",
            0,
            &policy
        )
        .is_ok());

        // Official GitHub release CDN allowed ONLY on hop > 0
        assert!(validate_download_hop(
            "https://release-assets.githubusercontent.com/github-production-release-asset/12345/asset.zip?sig=abc",
            1,
            &policy
        )
        .is_ok());
        assert!(validate_download_hop(
            "https://objects.githubusercontent.com/github-production-release-asset/12345/asset.zip",
            2,
            &policy
        )
        .is_ok());
    }

    #[test]
    fn rejects_cdn_hosts_on_hop_zero() {
        let policy = UrlPolicy::default();

        let err1 = validate_download_hop(
            "https://release-assets.githubusercontent.com/asset.zip",
            0,
            &policy,
        )
        .expect_err("release-assets must be rejected at hop 0");
        assert_eq!(err1.code(), "URL_REJECTED");

        let err2 = validate_download_hop(
            "https://objects.githubusercontent.com/asset.zip",
            0,
            &policy,
        )
        .expect_err("objects.githubusercontent.com must be rejected at hop 0");
        assert_eq!(err2.code(), "URL_REJECTED");
    }

    #[test]
    fn rejects_foreign_owner_http_userinfo_traversal_and_bad_chars() {
        let policy = UrlPolicy::default();

        let bad_urls = [
            // Foreign org/owner
            "https://github.com/EvilOrg/HadesIndo/releases/download/v1.0/mod.zip",
            "https://raw.githubusercontent.com/EvilOrg/ky-mod-catalog-data/main/catalog.json",
            // Missing repo/resource segments
            "https://github.com/Milkyponi/",
            "https://github.com/Milkyponi/OnlyRepo",
            // Non-HTTPS
            "http://github.com/Milkyponi/HadesIndo/releases/download/v1.0/mod.zip",
            "http://127.0.0.1:8080/catalog.json",
            // Userinfo spoofing
            "https://github.com@evil.com/Milkyponi/HadesIndo/mod.zip",
            "https://user:pass@github.com/Milkyponi/HadesIndo/mod.zip",
            // Path traversal
            "https://github.com/Milkyponi/HadesIndo/../../EvilOrg/repo/mod.zip",
            "https://github.com/Milkyponi/HadesIndo/%2e%2e/evil.zip",
            // Backslashes and whitespace
            "https://github.com/Milkyponi/HadesIndo/a\\b.zip",
            "https://github.com/Milkyponi/HadesIndo/mod v1.zip",
        ];

        for bad in bad_urls {
            let err = validate_download_hop(bad, 0, &policy)
                .expect_err(&format!("expected rejection for {bad}"));
            assert_eq!(err.code(), "URL_REJECTED", "wrong code for {bad}");
        }
    }

    #[test]
    fn validates_cover_urls_strictly() {
        let policy = UrlPolicy::default();

        assert!(validate_cover_url(
            "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/covers/hades.webp",
            &policy
        )
        .is_ok());
        assert!(validate_cover_url(
            "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/covers/hades.PNG?v=2",
            &policy
        )
        .is_ok());
        assert!(validate_cover_url(
            "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/covers/hades.jpg",
            &policy
        )
        .is_ok());

        let bad_covers = [
            // Wrong extension
            "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/covers/hades.svg",
            "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/covers/hades.exe",
            // Wrong repo
            "https://raw.githubusercontent.com/Milkyponi/other-repo/main/covers/hades.webp",
            // Wrong host
            "https://github.com/Milkyponi/ky-mod-catalog-data/raw/main/covers/hades.webp",
            // Wrong owner
            "https://raw.githubusercontent.com/EvilOrg/ky-mod-catalog-data/main/covers/hades.webp",
        ];

        for bad in bad_covers {
            let err = validate_cover_url(bad, &policy)
                .expect_err(&format!("expected cover rejection for {bad}"));
            assert_eq!(err.code(), "URL_REJECTED", "wrong code for {bad}");
        }
    }
}
