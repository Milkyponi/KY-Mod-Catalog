//! Streaming archive downloader with per-hop URL guard validation,
//! HTTP Range resume via `.part` sibling files, cooperative cancellation,
//! and mandatory SHA-256 verification before atomic commit.

use crate::catalog::url_guard::{validate_download_hop, UrlPolicy};
use crate::core::error::{AppError, AppResult};
use crate::core::hash::{is_valid_sha256_hex, require_sha256};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use url::Url;

/// Fixed 64 KiB streaming read/write chunk size.
pub const DOWNLOAD_CHUNK_SIZE: usize = 64 * 1024;

/// Progress snapshot emitted after each streamed chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub bytes_downloaded: u64,
    pub total_bytes: Option<u64>,
    pub resumed_from: u64,
}

/// Summary returned after a verified download is atomically committed to `dest_path`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadSummary {
    pub dest_path: PathBuf,
    pub bytes_written: u64,
    pub resumed_from: u64,
    pub sha256: String,
}

/// Configuration for [`download_verified_file`].
#[derive(Debug, Clone)]
pub struct DownloadOptions {
    pub max_redirects: usize,
    pub expected_sha256: String,
    pub cancel: Option<Arc<AtomicBool>>,
    pub policy: UrlPolicy,
}

impl DownloadOptions {
    /// Creates options with default `max_redirects = 5`, no cancel token, and
    /// the default production [`UrlPolicy`].
    pub fn new(expected_sha256: impl Into<String>) -> Self {
        Self {
            max_redirects: 5,
            expected_sha256: expected_sha256.into(),
            cancel: None,
            policy: UrlPolicy::default(),
        }
    }
}

/// Computes the `.part` sibling path for a target download destination
/// (e.g., `/cache/mod.zip` -> `/cache/mod.zip.part`).
pub fn part_path_for(dest_path: &Path) -> PathBuf {
    let mut os: OsString = dest_path.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

fn is_cancelled(cancel: &Option<Arc<AtomicBool>>) -> bool {
    cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::SeqCst))
}

fn parse_content_range_total(header: &str) -> Option<u64> {
    // Format: "bytes <start>-<end>/<total>" or "bytes <start>-<end>/*"
    let (_, total_part) = header.rsplit_once('/')?;
    let trimmed = total_part.trim();
    if trimmed == "*" {
        return None;
    }
    trimmed.parse::<u64>().ok()
}

fn parse_content_length(resp: &ureq::Response) -> Option<u64> {
    resp.header("Content-Length")
        .and_then(|v| v.trim().parse::<u64>().ok())
}

fn send_with_redirects(
    agent: &ureq::Agent,
    initial_url: &Url,
    range_start: u64,
    opts: &DownloadOptions,
) -> AppResult<(u16, Option<Box<ureq::Response>>, Url)> {
    let mut current_url = initial_url.clone();

    for hop in 0..=opts.max_redirects {
        if is_cancelled(&opts.cancel) {
            return Err(AppError::Cancelled {
                operation: format!("download {}", current_url),
            });
        }

        let mut req = agent
            .get(current_url.as_str())
            .set("User-Agent", "KY-Mod-Catalog/0.1");
        if range_start > 0 {
            req = req.set("Range", &format!("bytes={range_start}-"));
        }

        let resp = match req.call() {
            Ok(resp) => resp,
            Err(ureq::Error::Status(code, _)) => return Ok((code, None, current_url)),
            Err(ureq::Error::Transport(transport)) => {
                return Err(AppError::Network {
                    url: current_url.to_string(),
                    detail: transport.to_string(),
                });
            }
        };

        let status = resp.status();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if hop == opts.max_redirects {
                return Err(AppError::Network {
                    url: current_url.to_string(),
                    detail: format!("exceeded maximum redirects ({})", opts.max_redirects),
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
            current_url = validate_download_hop(resolved.as_str(), hop + 1, &opts.policy)?;
            continue;
        }
        return Ok((status, Some(Box::new(resp)), current_url));
    }

    Err(AppError::Network {
        url: initial_url.to_string(),
        detail: "redirect loop terminated unexpectedly".to_string(),
    })
}

/// Downloads `url` to `dest_path`, verifying every redirect hop, supporting
/// `.part` Range resume and cooperative cancellation, and verifying the final
/// SHA-256 before atomically moving `.part` to `dest_path`.
pub fn download_verified_file<F>(
    url: &str,
    dest_path: &Path,
    opts: &DownloadOptions,
    mut on_progress: F,
) -> AppResult<DownloadSummary>
where
    F: FnMut(DownloadProgress),
{
    // Fail fast on invalid SHA-256 before touching network or disk.
    if !is_valid_sha256_hex(&opts.expected_sha256) {
        return Err(AppError::InvalidHashFormat {
            value: opts.expected_sha256.clone(),
        });
    }

    if is_cancelled(&opts.cancel) {
        return Err(AppError::Cancelled {
            operation: format!("download {}", dest_path.display()),
        });
    }

    let initial_url = validate_download_hop(url, 0, &opts.policy)?;

    if let Some(parent) = dest_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|err| {
                AppError::io(
                    format!("creating download directory {}", parent.display()),
                    err,
                )
            })?;
        }
    }

    let part_path = part_path_for(dest_path);
    let mut existing_len = match fs::metadata(&part_path) {
        Ok(meta) if meta.is_file() => meta.len(),
        _ => 0,
    };

    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .build();

    let (mut status, mut maybe_resp, mut final_url) =
        send_with_redirects(&agent, &initial_url, existing_len, opts)?;

    // 416 Range Not Satisfiable -> truncate .part and retry once from byte 0.
    if status == 416 && existing_len > 0 {
        let _ = fs::remove_file(&part_path);
        existing_len = 0;
        let retry = send_with_redirects(&agent, &initial_url, 0, opts)?;
        status = retry.0;
        maybe_resp = retry.1;
        final_url = retry.2;
    }

    let response = match (status, maybe_resp) {
        (200 | 206, Some(resp)) => resp,
        (code, _) => {
            return Err(AppError::Network {
                url: final_url.to_string(),
                detail: format!("unexpected HTTP status {code}"),
            });
        }
    };

    let (mut file, resumed_from, total_bytes) = if status == 206 && existing_len > 0 {
        let total = response
            .header("Content-Range")
            .and_then(parse_content_range_total)
            .or_else(|| {
                parse_content_length(&response).map(|len| existing_len.saturating_add(len))
            });
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&part_path)
            .map_err(|err| {
                AppError::io(
                    format!("opening partial file {} for append", part_path.display()),
                    err,
                )
            })?;
        (file, existing_len, total)
    } else {
        let total = parse_content_length(&response);
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&part_path)
            .map_err(|err| {
                AppError::io(
                    format!("creating partial file {}", part_path.display()),
                    err,
                )
            })?;
        (file, 0, total)
    };

    let mut bytes_downloaded = resumed_from;
    let mut reader = response.into_reader();
    let mut buf = vec![0u8; DOWNLOAD_CHUNK_SIZE];

    loop {
        if is_cancelled(&opts.cancel) {
            let _ = file.flush();
            drop(file);
            return Err(AppError::Cancelled {
                operation: format!("download {}", dest_path.display()),
            });
        }

        let n = reader.read(&mut buf).map_err(|err| AppError::Network {
            url: final_url.to_string(),
            detail: format!("stream read interrupted: {err}"),
        })?;

        if n == 0 {
            break;
        }

        file.write_all(&buf[..n]).map_err(|err| {
            AppError::io(
                format!("writing downloaded chunk to {}", part_path.display()),
                err,
            )
        })?;

        bytes_downloaded = bytes_downloaded.saturating_add(n as u64);
        on_progress(DownloadProgress {
            bytes_downloaded,
            total_bytes,
            resumed_from,
        });
    }

    file.flush().map_err(|err| {
        AppError::io(format!("flushing partial file {}", part_path.display()), err)
    })?;
    file.sync_all().map_err(|err| {
        AppError::io(format!("syncing partial file {}", part_path.display()), err)
    })?;
    drop(file);

    // Mandatory SHA-256 verification before atomic commit.
    let actual_sha256 = match require_sha256(&part_path, &opts.expected_sha256) {
        Ok(hash) => hash,
        Err(err) => {
            let _ = fs::remove_file(&part_path);
            return Err(err);
        }
    };

    #[cfg(windows)]
    if dest_path.exists() {
        fs::remove_file(dest_path).map_err(|err| {
            AppError::io(
                format!("removing previous destination {}", dest_path.display()),
                err,
            )
        })?;
    }

    fs::rename(&part_path, dest_path).map_err(|err| {
        AppError::io(
            format!(
                "committing verified archive {} -> {}",
                part_path.display(),
                dest_path.display()
            ),
            err,
        )
    })?;

    Ok(DownloadSummary {
        dest_path: dest_path.to_path_buf(),
        bytes_written: bytes_downloaded,
        resumed_from,
        sha256: actual_sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::hash::sha256_bytes;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;
    use tempfile::tempdir;

    fn read_http_request(stream: &std::net::TcpStream) -> (String, Option<String>) {
        let mut reader = BufReader::new(stream.try_clone().expect("clone stream"));
        let mut request_line = String::new();
        reader.read_line(&mut request_line).expect("request line");
        let path = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or("/")
            .to_string();

        let mut range_header = None;
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).expect("header line");
            if n == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("Range") {
                    range_header = Some(v.trim().to_string());
                }
            }
        }
        (path, range_header)
    }

    #[test]
    fn full_download_verifies_sha256_and_commits_atomically() {
        let payload: Vec<u8> = (0..(150 * 1024)).map(|i| (i % 251) as u8).collect();
        let expected_sha = sha256_bytes(&payload);
        let server_payload = payload.clone();

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let (_path, _range) = read_http_request(&stream);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                server_payload.len()
            );
            stream.write_all(header.as_bytes()).expect("write header");
            stream.write_all(&server_payload).expect("write body");
        });

        let tmp = tempdir().expect("tempdir");
        let dest = tmp.path().join("mod.zip");
        let mut opts = DownloadOptions::new(&expected_sha);
        opts.policy = UrlPolicy::for_local_tests();

        let mut progress_events = Vec::new();
        let summary = download_verified_file(
            &format!("http://127.0.0.1:{}/mod.zip", addr.port()),
            &dest,
            &opts,
            |p| progress_events.push(p),
        )
        .expect("download should succeed");

        server.join().expect("server");
        assert_eq!(summary.sha256, expected_sha);
        assert_eq!(summary.bytes_written, payload.len() as u64);
        assert_eq!(summary.resumed_from, 0);
        assert!(dest.is_file());
        assert!(!part_path_for(&dest).exists());
        assert!(!progress_events.is_empty());
        assert_eq!(
            progress_events.last().expect("last progress").bytes_downloaded,
            payload.len() as u64
        );
    }

    #[test]
    fn resumes_from_partial_file_via_http_206() {
        let payload: Vec<u8> = (0..(128 * 1024)).map(|i| (i % 199) as u8).collect();
        let expected_sha = sha256_bytes(&payload);
        let split_at = 40 * 1024;
        let server_payload = payload.clone();

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let (_path, range) = read_http_request(&stream);
            assert_eq!(range.as_deref(), Some("bytes=40960-"));

            let tail = &server_payload[split_at..];
            let header = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                split_at,
                server_payload.len() - 1,
                server_payload.len(),
                tail.len()
            );
            stream.write_all(header.as_bytes()).expect("write header");
            stream.write_all(tail).expect("write tail");
        });

        let tmp = tempdir().expect("tempdir");
        let dest = tmp.path().join("resumed.zip");
        fs::write(part_path_for(&dest), &payload[..split_at]).expect("seed .part");

        let mut opts = DownloadOptions::new(&expected_sha);
        opts.policy = UrlPolicy::for_local_tests();

        let summary = download_verified_file(
            &format!("http://127.0.0.1:{}/resumed.zip", addr.port()),
            &dest,
            &opts,
            |_| {},
        )
        .expect("resume download");

        server.join().expect("server");
        assert_eq!(summary.resumed_from, split_at as u64);
        assert_eq!(summary.bytes_written, payload.len() as u64);
        assert_eq!(summary.sha256, expected_sha);
        assert_eq!(fs::read(&dest).expect("read final"), payload);
    }

    #[test]
    fn cancel_mid_download_preserves_part_file_and_returns_cancelled() {
        let payload = vec![0x42u8; 256 * 1024];
        let expected_sha = sha256_bytes(&payload);
        let server_payload = payload.clone();

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let _server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let (_path, _range) = read_http_request(&stream);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                server_payload.len()
            );
            let _ = stream.write_all(header.as_bytes());
            for chunk in server_payload.chunks(16 * 1024) {
                if stream.write_all(chunk).is_err() {
                    break;
                }
            }
        });

        let tmp = tempdir().expect("tempdir");
        let dest = tmp.path().join("cancelled.zip");
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_in_cb = Arc::clone(&cancel_flag);

        let mut opts = DownloadOptions::new(&expected_sha);
        opts.policy = UrlPolicy::for_local_tests();
        opts.cancel = Some(cancel_flag);

        let err = download_verified_file(
            &format!("http://127.0.0.1:{}/cancelled.zip", addr.port()),
            &dest,
            &opts,
            |_p| {
                // Cancel immediately after first chunk is written
                cancel_in_cb.store(true, Ordering::SeqCst);
            },
        )
        .expect_err("should cancel mid-download");

        assert_eq!(err.code(), "CANCELLED");
        assert!(!dest.exists());
        assert!(part_path_for(&dest).is_file());
        assert!(fs::metadata(part_path_for(&dest)).expect("meta").len() > 0);
    }

    #[test]
    fn redirect_chain_allows_valid_hop_and_blocks_untrusted_host() {
        let payload = b"redirected-payload-content".to_vec();
        let expected_sha = sha256_bytes(&payload);
        let server_payload = payload.clone();

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            // Serve 3 requests:
            // 1. /good-start -> 302 /final-asset
            // 2. /final-asset -> 200 payload
            // 3. /evil-start -> 302 https://evil.example.com/bad.zip
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().expect("accept");
                let (path, _range) = read_http_request(&stream);
                match path.as_str() {
                    "/good-start" => {
                        let resp = "HTTP/1.1 302 Found\r\nLocation: /final-asset\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        stream.write_all(resp.as_bytes()).expect("write 302");
                    }
                    "/final-asset" => {
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            server_payload.len()
                        );
                        stream.write_all(header.as_bytes()).expect("write 200");
                        stream.write_all(&server_payload).expect("write body");
                    }
                    "/evil-start" => {
                        let resp = "HTTP/1.1 302 Found\r\nLocation: https://evil.example.com/bad.zip\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        stream.write_all(resp.as_bytes()).expect("write evil 302");
                    }
                    other => panic!("unexpected path {other}"),
                }
            }
        });

        let tmp = tempdir().expect("tempdir");
        let mut opts = DownloadOptions::new(&expected_sha);
        opts.policy = UrlPolicy::for_local_tests();

        let good_dest = tmp.path().join("good.zip");
        let summary = download_verified_file(
            &format!("http://127.0.0.1:{}/good-start", addr.port()),
            &good_dest,
            &opts,
            |_| {},
        )
        .expect("valid redirect should succeed");
        assert_eq!(summary.sha256, expected_sha);

        let evil_dest = tmp.path().join("evil.zip");
        let err = download_verified_file(
            &format!("http://127.0.0.1:{}/evil-start", addr.port()),
            &evil_dest,
            &opts,
            |_| {},
        )
        .expect_err("untrusted redirect must be blocked");
        assert_eq!(err.code(), "URL_REJECTED");
        assert!(!evil_dest.exists());

        server.join().expect("server");
    }

    #[test]
    fn sha256_mismatch_deletes_part_file_and_returns_hash_mismatch() {
        let payload = b"corrupted-archive-bytes".to_vec();
        let wrong_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let server_payload = payload.clone();

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let (_path, _range) = read_http_request(&stream);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                server_payload.len()
            );
            stream.write_all(header.as_bytes()).expect("write header");
            stream.write_all(&server_payload).expect("write body");
        });

        let tmp = tempdir().expect("tempdir");
        let dest = tmp.path().join("corrupt.zip");
        let mut opts = DownloadOptions::new(wrong_sha);
        opts.policy = UrlPolicy::for_local_tests();

        let err = download_verified_file(
            &format!("http://127.0.0.1:{}/corrupt.zip", addr.port()),
            &dest,
            &opts,
            |_| {},
        )
        .expect_err("hash mismatch must error");

        server.join().expect("server");
        assert_eq!(err.code(), "HASH_MISMATCH");
        assert!(!dest.exists());
        assert!(!part_path_for(&dest).exists());
    }

    #[test]
    fn http_416_truncates_stale_part_and_retries_from_zero() {
        let payload = b"fresh-payload-after-416".to_vec();
        let expected_sha = sha256_bytes(&payload);
        let server_payload = payload.clone();

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");

        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().expect("accept");
                let (_path, range) = read_http_request(&stream);
                if range.is_some() {
                    let resp = "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    stream.write_all(resp.as_bytes()).expect("write 416");
                } else {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        server_payload.len()
                    );
                    stream.write_all(header.as_bytes()).expect("write 200");
                    stream.write_all(&server_payload).expect("write body");
                }
            }
        });

        let tmp = tempdir().expect("tempdir");
        let dest = tmp.path().join("retry.zip");
        // Seed a stale .part file larger than server's payload
        fs::write(part_path_for(&dest), vec![0xFFu8; 512]).expect("seed stale .part");

        let mut opts = DownloadOptions::new(&expected_sha);
        opts.policy = UrlPolicy::for_local_tests();

        let summary = download_verified_file(
            &format!("http://127.0.0.1:{}/retry.zip", addr.port()),
            &dest,
            &opts,
            |_| {},
        )
        .expect("416 retry should succeed");

        server.join().expect("server");
        assert_eq!(summary.resumed_from, 0);
        assert_eq!(summary.sha256, expected_sha);
        assert_eq!(fs::read(&dest).expect("read final"), payload);
    }
}
