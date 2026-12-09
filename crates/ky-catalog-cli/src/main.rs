//! Creator QA & catalog management CLI (`ky-catalog-cli`).
//!
//! Subcommands:
//! - `validate-catalog <path>`: validates `catalog.json` schema, unique IDs,
//!   64-hex SHA-256 digests, and `url_guard` rules.
//! - `inspect-zip <zip_path>`: inspects archive entries for Zip-Slip traversal
//!   and symlinks, reporting exact archive size, SHA-256, and entry inventory.
//! - `hash-file <path>`: prints `size=<bytes>` and `sha256=<hex>`.
//! - `verify-urls <catalog.json>`: verifies every `downloadUrl` and `coverImage`
//!   live via `url_guard` + manual-redirect HTTP HEAD checks.

use kymod_core::{
    normalize_rel_path, sha256_file, validate_catalog_entries, validate_cover_url,
    validate_download_hop, AppError, AppResult, Catalog, UrlPolicy,
};
use serde::Serialize;
use std::fs::{self, File};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;
use zip::ZipArchive;

const MAX_VERIFY_REDIRECTS: usize = 5;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ZipInspectionSummary {
    status: &'static str,
    archive_path: String,
    archive_size_bytes: u64,
    archive_sha256: String,
    entry_count: usize,
    file_count: usize,
    total_uncompressed_bytes: u64,
    entries: Vec<String>,
    violations: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct UrlCheckOutcome {
    label: String,
    url: String,
    passed: bool,
    detail: String,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_usage();
        return if args.is_empty() {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        };
    }

    let ok = match args[0].as_str() {
        "validate-catalog" => {
            if args.len() != 2 {
                eprintln!("Usage: ky-catalog-cli validate-catalog <catalog.json>");
                return ExitCode::FAILURE;
            }
            cmd_validate_catalog(Path::new(&args[1]), &UrlPolicy::default())
        }
        "inspect-zip" => {
            if args.len() != 2 {
                eprintln!("Usage: ky-catalog-cli inspect-zip <archive.zip>");
                return ExitCode::FAILURE;
            }
            cmd_inspect_zip(Path::new(&args[1]))
        }
        "hash-file" => {
            if args.len() != 2 {
                eprintln!("Usage: ky-catalog-cli hash-file <file>");
                return ExitCode::FAILURE;
            }
            cmd_hash_file(Path::new(&args[1]))
        }
        "verify-urls" => {
            if args.len() != 2 {
                eprintln!("Usage: ky-catalog-cli verify-urls <catalog.json>");
                return ExitCode::FAILURE;
            }
            cmd_verify_urls(Path::new(&args[1]), &UrlPolicy::default())
        }
        other => {
            eprintln!("Unknown subcommand: '{other}'");
            print_usage();
            return ExitCode::FAILURE;
        }
    };

    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn print_usage() {
    println!(
        "ky-catalog-cli — Creator QA & catalog management tool\n\n\
         USAGE:\n\
         \x20 ky-catalog-cli validate-catalog <catalog.json>\n\
         \x20 ky-catalog-cli inspect-zip <archive.zip>\n\
         \x20 ky-catalog-cli hash-file <path>\n\
         \x20 ky-catalog-cli verify-urls <catalog.json>"
    );
}

fn load_catalog_from_disk(path: &Path) -> AppResult<Catalog> {
    let bytes = fs::read(path)
        .map_err(|err| AppError::io(format!("reading catalog {}", path.display()), err))?;
    serde_json::from_slice(&bytes).map_err(|err| AppError::Serialization {
        detail: format!("parsing catalog JSON at {}: {err}", path.display()),
    })
}

fn validate_catalog_file(path: &Path, policy: &UrlPolicy) -> AppResult<Catalog> {
    let catalog = load_catalog_from_disk(path)?;
    validate_catalog_entries(&catalog, policy)?;
    Ok(catalog)
}

fn cmd_validate_catalog(path: &Path, policy: &UrlPolicy) -> bool {
    match validate_catalog_file(path, policy) {
        Ok(catalog) => {
            println!(
                "[PASS] {} — schemaVersion={}, catalogVersion={}, games={}",
                path.display(),
                catalog.schema_version,
                catalog.catalog_version,
                catalog.games.len()
            );
            true
        }
        Err(err) => {
            eprintln!("[FAIL] {} — [{}] {}", path.display(), err.code(), err);
            false
        }
    }
}

fn inspect_zip_file(path: &Path) -> AppResult<ZipInspectionSummary> {
    let metadata = fs::metadata(path)
        .map_err(|err| AppError::io(format!("reading metadata for {}", path.display()), err))?;
    let archive_size_bytes = metadata.len();
    let archive_sha256 = sha256_file(path)?;

    let file = File::open(path)
        .map_err(|err| AppError::io(format!("opening archive {}", path.display()), err))?;
    let mut archive = ZipArchive::new(file).map_err(|err| AppError::ArchiveInvalid {
        path: path.display().to_string(),
        reason: err.to_string(),
    })?;

    let entry_count = archive.len();
    let mut file_count = 0usize;
    let mut total_uncompressed_bytes = 0u64;
    let mut entries = Vec::with_capacity(entry_count);
    let mut violations = Vec::new();

    for idx in 0..entry_count {
        let entry = archive.by_index(idx).map_err(|err| AppError::ArchiveInvalid {
            path: path.display().to_string(),
            reason: format!("failed reading entry #{idx}: {err}"),
        })?;
        let raw_name = entry.name().to_string();

        let is_unix_symlink = entry
            .unix_mode()
            .is_some_and(|mode| (mode & 0o170000) == 0o120000);
        if entry.is_symlink() || is_unix_symlink {
            violations.push(format!("symlink entry forbidden: '{raw_name}'"));
        }

        match normalize_rel_path(&raw_name) {
            Ok(normalized) => {
                entries.push(normalized.to_string_lossy().replace('\\', "/"));
            }
            Err(err) => {
                violations.push(format!(
                    "unsafe path '{raw_name}': [{}] {}",
                    err.code(),
                    err
                ));
            }
        }

        if !entry.is_dir() {
            file_count += 1;
            total_uncompressed_bytes = total_uncompressed_bytes.saturating_add(entry.size());
        }
    }

    let status = if violations.is_empty() {
        "PASS"
    } else {
        "FAIL"
    };

    Ok(ZipInspectionSummary {
        status,
        archive_path: path.display().to_string(),
        archive_size_bytes,
        archive_sha256,
        entry_count,
        file_count,
        total_uncompressed_bytes,
        entries,
        violations,
    })
}

fn cmd_inspect_zip(path: &Path) -> bool {
    match inspect_zip_file(path) {
        Ok(summary) => {
            match serde_json::to_string_pretty(&summary) {
                Ok(json) => println!("{json}"),
                Err(err) => {
                    eprintln!("[FAIL] failed serializing summary: {err}");
                    return false;
                }
            }
            if summary.violations.is_empty() {
                eprintln!(
                    "[PASS] {} — files={}, size={}, sha256={}",
                    path.display(),
                    summary.file_count,
                    summary.archive_size_bytes,
                    summary.archive_sha256
                );
                true
            } else {
                eprintln!(
                    "[FAIL] {} — {} violation(s) detected",
                    path.display(),
                    summary.violations.len()
                );
                false
            }
        }
        Err(err) => {
            eprintln!("[FAIL] {} — [{}] {}", path.display(), err.code(), err);
            false
        }
    }
}

fn cmd_hash_file(path: &Path) -> bool {
    let size = match fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(err) => {
            eprintln!("[FAIL] cannot read metadata for {}: {err}", path.display());
            return false;
        }
    };
    match sha256_file(path) {
        Ok(hash) => {
            println!("size={size}");
            println!("sha256={hash}");
            true
        }
        Err(err) => {
            eprintln!("[FAIL] {} — [{}] {}", path.display(), err.code(), err);
            false
        }
    }
}

fn verify_single_url_head(
    agent: &ureq::Agent,
    raw_url: &str,
    is_cover: bool,
    policy: &UrlPolicy,
) -> AppResult<u16> {
    let mut current_url = if is_cover {
        validate_cover_url(raw_url, policy)?
    } else {
        validate_download_hop(raw_url, 0, policy)?
    };

    for hop in 0..=MAX_VERIFY_REDIRECTS {
        let resp = match agent
            .head(current_url.as_str())
            .set("User-Agent", "KY-Mod-Catalog-CLI/0.1")
            .call()
        {
            Ok(resp) => resp,
            Err(ureq::Error::Status(code, _)) => {
                return Err(AppError::Network {
                    url: current_url.to_string(),
                    detail: format!("HTTP {code}"),
                });
            }
            Err(ureq::Error::Transport(t)) => {
                return Err(AppError::Network {
                    url: current_url.to_string(),
                    detail: t.to_string(),
                });
            }
        };

        let status = resp.status();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == MAX_VERIFY_REDIRECTS {
                return Err(AppError::Network {
                    url: current_url.to_string(),
                    detail: format!("exceeded maximum redirects ({MAX_VERIFY_REDIRECTS})"),
                });
            }
            let location = resp.header("Location").ok_or_else(|| AppError::Network {
                url: current_url.to_string(),
                detail: format!("redirect {status} missing Location header"),
            })?;
            let resolved = current_url.join(location).map_err(|err| AppError::UrlRejected {
                url: location.to_string(),
                reason: format!("invalid redirect Location: {err}"),
            })?;
            current_url = validate_download_hop(resolved.as_str(), hop + 1, policy)?;
            continue;
        }

        if (200..300).contains(&status) {
            return Ok(status);
        }

        return Err(AppError::Network {
            url: current_url.to_string(),
            detail: format!("unexpected HTTP status {status}"),
        });
    }

    Err(AppError::Network {
        url: raw_url.to_string(),
        detail: "redirect loop terminated unexpectedly".to_string(),
    })
}

fn verify_catalog_urls(catalog: &Catalog, policy: &UrlPolicy) -> Vec<UrlCheckOutcome> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(20))
        .build();

    let mut outcomes = Vec::new();
    for game in &catalog.games {
        let dl_url = &game.mod_spec.download_url;
        match verify_single_url_head(&agent, dl_url, false, policy) {
            Ok(status) => outcomes.push(UrlCheckOutcome {
                label: format!("{}:downloadUrl", game.id),
                url: dl_url.clone(),
                passed: true,
                detail: format!("HTTP {status}"),
            }),
            Err(err) => outcomes.push(UrlCheckOutcome {
                label: format!("{}:downloadUrl", game.id),
                url: dl_url.clone(),
                passed: false,
                detail: format!("[{}] {}", err.code(), err),
            }),
        }

        if !game.cover_image.trim().is_empty() {
            let cover_url = &game.cover_image;
            match verify_single_url_head(&agent, cover_url, true, policy) {
                Ok(status) => outcomes.push(UrlCheckOutcome {
                    label: format!("{}:coverImage", game.id),
                    url: cover_url.clone(),
                    passed: true,
                    detail: format!("HTTP {status}"),
                }),
                Err(err) => outcomes.push(UrlCheckOutcome {
                    label: format!("{}:coverImage", game.id),
                    url: cover_url.clone(),
                    passed: false,
                    detail: format!("[{}] {}", err.code(), err),
                }),
            }
        }
    }

    outcomes
}

fn cmd_verify_urls(path: &Path, policy: &UrlPolicy) -> bool {
    let catalog = match load_catalog_from_disk(path) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("[FAIL] {} — [{}] {}", path.display(), err.code(), err);
            return false;
        }
    };

    let outcomes = verify_catalog_urls(&catalog, policy);
    let mut passed = 0usize;
    let mut failed = 0usize;

    for outcome in &outcomes {
        if outcome.passed {
            passed += 1;
            println!(
                "[PASS] {} ({}) -> {}",
                outcome.label, outcome.url, outcome.detail
            );
        } else {
            failed += 1;
            eprintln!(
                "[FAIL] {} ({}) -> {}",
                outcome.label, outcome.url, outcome.detail
            );
        }
    }

    println!(
        "Summary: total={}, passed={}, failed={}",
        outcomes.len(),
        passed,
        failed
    );
    failed == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn write_test_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = File::create(path).expect("create zip");
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default();
        for (name, content) in entries {
            writer.start_file(*name, opts).expect("start file");
            writer.write_all(content).expect("write entry");
        }
        writer.finish().expect("finish zip");
    }

    #[test]
    fn inspect_zip_passes_clean_archive_and_catches_zip_slip() {
        let tmp = tempdir().expect("tempdir");

        let clean_zip = tmp.path().join("clean.zip");
        write_test_zip(
            &clean_zip,
            &[
                ("HadesIndo/Content/Text/en/main.sjson", b"hello"),
                ("HadesIndo/README.txt", b"readme"),
            ],
        );

        let clean_report = inspect_zip_file(&clean_zip).expect("inspect clean zip");
        assert_eq!(clean_report.status, "PASS");
        assert!(clean_report.violations.is_empty());
        assert_eq!(clean_report.file_count, 2);
        assert_eq!(clean_report.total_uncompressed_bytes, 11);
        assert_eq!(clean_report.archive_sha256.len(), 64);

        let evil_zip = tmp.path().join("evil.zip");
        write_test_zip(
            &evil_zip,
            &[
                ("safe/file.txt", b"ok"),
                ("../evil.txt", b"pwned"),
            ],
        );

        let evil_report = inspect_zip_file(&evil_zip).expect("inspect evil zip");
        assert_eq!(evil_report.status, "FAIL");
        assert_eq!(evil_report.violations.len(), 1);
        assert!(evil_report.violations[0].contains("../evil.txt"));
    }

    #[test]
    fn validate_catalog_passes_valid_and_rejects_invalid() {
        let tmp = tempdir().expect("tempdir");
        let policy = UrlPolicy::default();

        let valid_json = r#"{
  "schemaVersion": 1,
  "catalogVersion": "1.0.0",
  "updatedAt": "2026-12-09T00:00:00Z",
  "minAppVersion": "1.0.0",
  "games": [
    {
      "id": "hades",
      "title": "Hades",
      "developer": "Supergiant Games",
      "coverImage": "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/covers/hades.webp",
      "tags": ["Roguelike"],
      "storeIds": { "steam": "1145360" },
      "fingerprints": { "requiredFiles": ["Content/main.sjson"], "processNames": ["Hades.exe"] },
      "mod": {
        "version": "1.0.0",
        "releasedAt": "2026-10-17",
        "author": "Milky Brain",
        "coverage": {
          "percent": 100,
          "dialogueLang": "Bahasa Indonesia",
          "uiLang": "English",
          "summary": "Full dialogue"
        },
        "strategy": "file_replace",
        "downloadUrl": "https://github.com/Milkyponi/HadesIndoLocalization/releases/download/v1.0/HadesIndo-v1.0.zip",
        "archiveSizeBytes": 12345,
        "archiveSha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "stripPrefix": "HadesIndo/",
        "targetSubdir": "",
        "excludeFiles": ["README.txt"]
      }
    }
  ]
}"#;
        let valid_path = tmp.path().join("valid.json");
        fs::write(&valid_path, valid_json).expect("write valid");
        let parsed = validate_catalog_file(&valid_path, &policy).expect("valid catalog passes");
        assert_eq!(parsed.games[0].mod_spec.exclude_files, vec!["README.txt"]);

        let invalid_json = valid_json.replace(
            "https://github.com/Milkyponi/HadesIndoLocalization/releases/download/v1.0/HadesIndo-v1.0.zip",
            "https://github.com/EvilOrg/HadesIndoLocalization/releases/download/v1.0/HadesIndo-v1.0.zip",
        );
        let invalid_path = tmp.path().join("invalid.json");
        fs::write(&invalid_path, invalid_json).expect("write invalid");
        let err = validate_catalog_file(&invalid_path, &policy)
            .expect_err("foreign repo URL must fail");
        assert_eq!(err.code(), "URL_REJECTED");
    }

    #[test]
    fn verify_urls_checks_head_with_redirect_guard() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            // Expect 3 HEAD requests: /mod.zip -> 302 /cdn.zip, /cdn.zip -> 200, /cover.webp -> 200
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut reader = BufReader::new(stream.try_clone().expect("clone"));
                let mut req_line = String::new();
                reader.read_line(&mut req_line).expect("req line");
                let path = req_line.split_whitespace().nth(1).unwrap_or("/");
                loop {
                    let mut line = String::new();
                    let n = reader.read_line(&mut line).expect("hdr");
                    if n == 0 || line == "\r\n" || line == "\n" {
                        break;
                    }
                }
                let resp = match path {
                    "/mod.zip" => {
                        "HTTP/1.1 302 Found\r\nLocation: /cdn.zip\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    }
                    "/cdn.zip" | "/cover.webp" => {
                        "HTTP/1.1 200 OK\r\nContent-Length: 123\r\nConnection: close\r\n\r\n"
                    }
                    other => panic!("unexpected path {other}"),
                };
                stream.write_all(resp.as_bytes()).expect("write resp");
            }
        });

        let catalog_json = format!(
            r#"{{
  "schemaVersion": 1,
  "catalogVersion": "1.0.0",
  "updatedAt": "2026-12-09T00:00:00Z",
  "minAppVersion": "1.0.0",
  "games": [
    {{
      "id": "demo",
      "title": "Demo",
      "developer": "Studio",
      "coverImage": "http://127.0.0.1:{0}/cover.webp",
      "tags": [],
      "storeIds": {{}},
      "fingerprints": {{}},
      "mod": {{
        "version": "1.0.0",
        "releasedAt": "2026-12-09",
        "author": "Milky",
        "coverage": {{ "percent": 100, "dialogueLang": "ID", "uiLang": "EN", "summary": "ok" }},
        "strategy": "file_replace",
        "downloadUrl": "http://127.0.0.1:{0}/mod.zip",
        "archiveSizeBytes": 123,
        "archiveSha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
      }}
    }}
  ]
}}"#,
            addr.port()
        );
        let catalog: Catalog = serde_json::from_str(&catalog_json).expect("parse");
        let outcomes = verify_catalog_urls(&catalog, &UrlPolicy::for_local_tests());
        server.join().expect("server");

        assert_eq!(outcomes.len(), 2);
        assert!(outcomes.iter().all(|o| o.passed));
    }
}
