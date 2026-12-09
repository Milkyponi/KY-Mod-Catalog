//! Game localization request submission IPC command with graceful GitHub Issue fallback.

use crate::state::{join_err_to_envelope, AppErrorEnvelope, AppState};
use kymod_core::AppError;
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tauri::State;

const FALLBACK_ISSUE_BASE: &str =
    "https://github.com/Milkyponi/ky-mod-catalog-data/issues/new";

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
struct EndpointSuccessBody {
    #[serde(default)]
    issue_url: Option<String>,
}

/// Submits a localization request for an unlisted game to `catalog.request_endpoint`,
/// falling back gracefully to a pre-filled GitHub Issue URL if the endpoint is
/// unavailable or returns a non-2xx response.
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
            ) {
                return Ok(resp);
            }
        }

        let fallback_url =
            build_github_fallback_url(clean_title, effective_store, clean_store_id, clean_note);

        Ok(GameRequestResponse {
            status: "fallback_url".to_string(),
            issue_url: Some(fallback_url),
            message: "Direct request endpoint is currently unavailable; open the pre-filled GitHub Issue link to submit your request.".to_string(),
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
) -> Option<GameRequestResponse> {
    let payload = GameRequestPayload {
        title,
        store_name,
        store_id,
        note,
        app_version: env!("CARGO_PKG_VERSION"),
    };
    let body = serde_json::to_string(&payload).ok()?;

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(8))
        .timeout_read(Duration::from_secs(8))
        .timeout_write(Duration::from_secs(8))
        .build();

    let resp = agent
        .post(endpoint_url)
        .set("Content-Type", "application/json")
        .set(
            "User-Agent",
            &format!("KY-Mod-Catalog/{}", env!("CARGO_PKG_VERSION")),
        )
        .send_string(&body)
        .ok()?;

    let status = resp.status();
    if !(200..300).contains(&status) {
        return None;
    }

    let issue_url = resp
        .into_string()
        .ok()
        .and_then(|raw| serde_json::from_str::<EndpointSuccessBody>(&raw).ok())
        .and_then(|parsed| parsed.issue_url)
        .filter(|u| !u.trim().is_empty());

    Some(GameRequestResponse {
        status: "submitted".to_string(),
        issue_url,
        message: format!("Localization request for '{title}' submitted successfully."),
    })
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
}
