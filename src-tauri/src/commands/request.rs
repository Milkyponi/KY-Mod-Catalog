//! Game localization request submission IPC command synced with the
//! Cloudflare Worker contract (`created`, `upvoted`, HTTP `429` rate limit,
//! and graceful GitHub Issue URL fallback when unreachable).

use crate::state::{join_err_to_envelope, AppErrorEnvelope, AppState};
use kymod_core::AppError;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tauri::State;

const FALLBACK_ISSUE_BASE: &str =
    "https://github.com/Milkyponi/ky-mod-catalog-data/issues/new";

const RATE_LIMIT_MESSAGE: &str =
    "Terlalu banyak permintaan dalam waktu singkat. Coba lagi dalam beberapa menit.";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameRequestResponse {
    pub status: String,
    pub issue_url: Option<String>,
    pub message: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct GameRequestPayload<'a> {
    title: &'a str,
    store_name: &'a str,
    store_id: Option<&'a str>,
    note: Option<&'a str>,
    app_version: &'a str,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkerSuccessBody {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    issue_url: Option<String>,
    #[serde(default)]
    issue_number: Option<u64>,
    #[serde(default)]
    message: Option<String>,
}

/// Submits a localization request for an unlisted game to `catalog.request_endpoint`.
///
/// - Parses Worker `{ status: "created" | "upvoted", issueUrl, issueNumber, message }`.
/// - Returns a structured error on HTTP `429` rate limit (does not fall back).
/// - Falls back gracefully to a pre-filled GitHub Issue URL when the endpoint is
///   not configured or unreachable (network error / 5xx).
#[tauri::command]
pub async fn submit_game_request(
    title: String,
    store_name: String,
    store_id: Option<String>,
    note: Option<String>,
    state: State<'_, AppState>,
) -> Result<GameRequestResponse, AppErrorEnvelope> {
    let app_state = state.inner().clone();

    tauri::async_runtime::spawn_blocking(move || {
        let clean_title = title.trim();
        if clean_title.is_empty() {
            return Err(AppErrorEnvelope::from(AppError::Validation {
                field: "title".to_string(),
                reason: "game title cannot be empty".to_string(),
            }));
        }
        if clean_title.chars().count() > 120 {
            return Err(AppErrorEnvelope::from(AppError::Validation {
                field: "title".to_string(),
                reason: "game title cannot exceed 120 characters".to_string(),
            }));
        }

        let clean_note = note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(n) = clean_note {
            if n.chars().count() > 500 {
                return Err(AppErrorEnvelope::from(AppError::Validation {
                    field: "note".to_string(),
                    reason: "note cannot exceed 500 characters".to_string(),
                }));
            }
        }

        let clean_store = store_name.trim();
        let effective_store = if clean_store.is_empty() {
            "Unknown"
        } else {
            clean_store
        };
        let clean_store_id = store_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let endpoint = app_state
            .cached_catalog()
            .and_then(|c| c.catalog.request_endpoint)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        if let Some(ref url) = endpoint {
            if let Some(resp) = try_submit_to_endpoint(
                url,
                clean_title,
                effective_store,
                clean_store_id,
                clean_note,
            )
            .map_err(AppErrorEnvelope::from)?
            {
                return Ok(resp);
            }
        }

        let fallback_url =
            build_github_fallback_url(clean_title, effective_store, clean_store_id, clean_note);

        Ok(GameRequestResponse {
            status: "fallback_url".to_string(),
            issue_url: Some(fallback_url),
            message: "Endpoint request langsung sedang tidak tersedia; buka tautan GitHub Issue yang sudah terisi otomatis untuk mengirimkan permintaan Anda.".to_string(),
        })
    })
    .await
    .map_err(join_err_to_envelope)?
}

fn try_submit_to_endpoint(
    endpoint_url: &str,
    title: &str,
    store_name: &str,
    store_id: Option<&str>,
    note: Option<&str>,
) -> Result<Option<GameRequestResponse>, AppError> {
    let payload = GameRequestPayload {
        title,
        store_name,
        store_id,
        note,
        app_version: env!("CARGO_PKG_VERSION"),
    };
    let Ok(body) = serde_json::to_string(&payload) else {
        return Ok(None);
    };

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(8))
        .timeout_write(Duration::from_secs(8))
        .build();

    let resp = match agent
        .post(endpoint_url)
        .set("Content-Type", "application/json")
        .set(
            "User-Agent",
            &format!("KY-Mod-Catalog/{}", env!("CARGO_PKG_VERSION")),
        )
        .send_string(&body)
    {
        Ok(resp) => resp,
        Err(ureq::Error::Status(429, _)) => {
            return Err(AppError::Validation {
                field: "rateLimit".to_string(),
                reason: RATE_LIMIT_MESSAGE.to_string(),
            });
        }
        Err(ureq::Error::Status(_, _)) | Err(ureq::Error::Transport(_)) => {
            return Ok(None);
        }
    };

    let status_code = resp.status();
    if !(200..300).contains(&status_code) {
        return Ok(None);
    }

    let parsed = resp
        .into_string()
        .ok()
        .and_then(|raw| serde_json::from_str::<WorkerSuccessBody>(&raw).ok());

    let Some(worker) = parsed else {
        return Ok(Some(GameRequestResponse {
            status: "submitted".to_string(),
            issue_url: None,
            message: format!("Request game '{title}' berhasil dikirim ke katalog Milkyponi!"),
        }));
    };

    let issue_url = worker
        .issue_url
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty());

    let worker_status = worker
        .status
        .as_deref()
        .map(str::trim)
        .map(str::to_ascii_lowercase);

    match worker_status.as_deref() {
        Some("created") => {
            let message = match worker.issue_number {
                Some(n) => format!("Request game berhasil dikirim ke katalog Milkyponi (#{n})!"),
                None => "Request game berhasil dikirim ke katalog Milkyponi!".to_string(),
            };
            Ok(Some(GameRequestResponse {
                status: "created".to_string(),
                issue_url,
                message,
            }))
        }
        Some("upvoted") => {
            let message = match worker.issue_number {
                Some(n) => format!(
                    "Game ini sudah pernah direquest — suara Anda (+1 Vote) berhasil ditambahkan ke Issue #{n}!"
                ),
                None => {
                    "Game ini sudah pernah direquest — suara Anda (+1 Vote) berhasil ditambahkan!"
                        .to_string()
                }
            };
            Ok(Some(GameRequestResponse {
                status: "upvoted".to_string(),
                issue_url,
                message,
            }))
        }
        _ => {
            let message = worker
                .message
                .filter(|m| !m.trim().is_empty())
                .unwrap_or_else(|| {
                    format!("Request game '{title}' berhasil dikirim ke katalog Milkyponi!")
                });
            Ok(Some(GameRequestResponse {
                status: "submitted".to_string(),
                issue_url,
                message,
            }))
        }
    }
}

fn build_github_fallback_url(
    title: &str,
    store_name: &str,
    store_id: Option<&str>,
    note: Option<&str>,
) -> String {
    let issue_title = format!("[Game Request] {title}");
    let mut issue_body = format!(
        "### Game Localization Request\n\n- **Game Title:** {title}\n- **Store / Launcher:** {store_name}\n"
    );
    if let Some(id) = store_id {
        issue_body.push_str(&format!("- **Store App ID:** `{id}`\n"));
    }
    if let Some(n) = note {
        issue_body.push_str(&format!("\n### Notes\n{n}\n"));
    }
    issue_body.push_str(&format!(
        "\n---\n*Submitted via KY-Mod Catalog v{}*",
        env!("CARGO_PKG_VERSION")
    ));

    format!(
        "{FALLBACK_ISSUE_BASE}?labels=game-request&title={}&body={}",
        percent_encode(&issue_title),
        percent_encode(&issue_body)
    )
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let is_unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{:02X}", byte));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn spawn_mock_worker(status_line: &'static str, body: String) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut content_len = 0usize;
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).expect("read header");
                if n == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("Content-Length") {
                        content_len = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            if content_len > 0 {
                let mut discard = vec![0u8; content_len];
                let _ = reader.read_exact(&mut discard);
            }
            let resp = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).expect("write response");
        });
        (format!("http://127.0.0.1:{}/request", addr.port()), handle)
    }

    #[test]
    fn fallback_github_url_encodes_title_and_body() {
        let url = build_github_fallback_url(
            "Hades II: Early Access",
            "Steam",
            Some("1145350"),
            Some("Please add Bahasa Indonesia!"),
        );
        assert!(url.starts_with(FALLBACK_ISSUE_BASE));
        assert!(url.contains("labels=game-request"));
        assert!(url.contains("title=%5BGame%20Request%5D%20Hades%20II%3A%20Early%20Access"));
        assert!(url.contains("1145350"));
        assert!(url.contains("Please%20add%20Bahasa%20Indonesia%21"));
    }

    #[test]
    fn worker_created_response_formats_indonesian_confirmation() {
        let body = serde_json::json!({
            "status": "created",
            "issueUrl": "https://github.com/Milkyponi/ky-mod-catalog-data/issues/42",
            "issueNumber": 42,
            "message": "Created"
        })
        .to_string();
        let (url, server) = spawn_mock_worker("201 Created", body);

        let resp = try_submit_to_endpoint(&url, "Silksong", "Steam", Some("1030300"), None)
            .expect("should not error")
            .expect("should return Some");
        server.join().expect("server");

        assert_eq!(resp.status, "created");
        assert_eq!(
            resp.issue_url.as_deref(),
            Some("https://github.com/Milkyponi/ky-mod-catalog-data/issues/42")
        );
        assert_eq!(
            resp.message,
            "Request game berhasil dikirim ke katalog Milkyponi (#42)!"
        );
    }

    #[test]
    fn worker_upvoted_response_formats_indonesian_upvote_message() {
        let body = serde_json::json!({
            "status": "upvoted",
            "issueUrl": "https://github.com/Milkyponi/ky-mod-catalog-data/issues/17",
            "issueNumber": 17,
            "message": "Upvoted"
        })
        .to_string();
        let (url, server) = spawn_mock_worker("200 OK", body);

        let resp = try_submit_to_endpoint(&url, "Silksong", "Steam", Some("1030300"), None)
            .expect("should not error")
            .expect("should return Some");
        server.join().expect("server");

        assert_eq!(resp.status, "upvoted");
        assert_eq!(
            resp.issue_url.as_deref(),
            Some("https://github.com/Milkyponi/ky-mod-catalog-data/issues/17")
        );
        assert_eq!(
            resp.message,
            "Game ini sudah pernah direquest — suara Anda (+1 Vote) berhasil ditambahkan ke Issue #17!"
        );
    }

    #[test]
    fn worker_429_returns_structured_rate_limit_error_without_fallback() {
        let body = serde_json::json!({ "error": "rate_limited" }).to_string();
        let (url, server) = spawn_mock_worker("429 Too Many Requests", body);

        let err = try_submit_to_endpoint(&url, "Silksong", "Steam", None, None)
            .expect_err("429 must return error");
        server.join().expect("server");

        assert_eq!(err.code(), "VALIDATION_ERROR");
        assert!(err.to_string().contains(RATE_LIMIT_MESSAGE));
    }

    #[test]
    fn worker_503_returns_none_so_caller_uses_github_fallback() {
        let body = serde_json::json!({ "error": "unavailable" }).to_string();
        let (url, server) = spawn_mock_worker("503 Service Unavailable", body);

        let resp = try_submit_to_endpoint(&url, "Silksong", "Steam", None, None)
            .expect("503 should not error");
        server.join().expect("server");

        assert!(resp.is_none());
    }
}
