//! Unified typed error definitions with structured JSON serialization for IPC.

use serde::ser::{SerializeStruct, Serializer};
use serde::Serialize;
use serde_json::{json, Value};
use thiserror::Error;

/// Convenience result alias for all `kymod-core` operations.
pub type AppResult<T> = Result<T, AppError>;

/// Unified error type returned by `kymod-core`.
///
/// Serializes as `{ "code": "...", "message": "...", "detail": ... }` so Tauri
/// IPC commands can forward structured errors directly to the frontend.
#[derive(Debug, Error)]
pub enum AppError {
    #[error("I/O error ({context}): {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },

    #[error("Failed to parse config at {path}: {detail}")]
    ConfigParse { path: String, detail: String },

    #[error("Config file at {path} exceeds maximum size ({size_bytes} > {max_bytes} bytes)")]
    ConfigTooLarge {
        path: String,
        size_bytes: u64,
        max_bytes: u64,
    },

    #[error("Unable to resolve application directory: {reason}")]
    ConfigPathUnavailable { reason: String },

    #[error("Invalid path '{path}': {reason}")]
    InvalidPath { path: String, reason: String },

    #[error("Path traversal rejected for '{path}' outside root '{root}'")]
    PathTraversal { path: String, root: String },

    #[error("Invalid SHA-256 hex digest '{value}': expected 64 hexadecimal characters")]
    InvalidHashFormat { value: String },

    #[error("SHA-256 mismatch for '{path}': expected {expected}, got {actual}")]
    HashMismatch {
        path: String,
        expected: String,
        actual: String,
    },

    #[error("Serialization error: {detail}")]
    Serialization { detail: String },

    #[error("Validation error for '{field}': {reason}")]
    Validation { field: String, reason: String },

    #[error("Resource not found: {resource}")]
    NotFound { resource: String },

    #[error("Network error for '{url}': {detail}")]
    Network { url: String, detail: String },

    #[error("URL rejected '{url}': {reason}")]
    UrlRejected { url: String, reason: String },

    #[error("Operation cancelled: {operation}")]
    Cancelled { operation: String },

    #[error("Invalid archive '{path}': {reason}")]
    ArchiveInvalid { path: String, reason: String },

    #[error("Game is currently running ({process}); close it before modifying files")]
    GameRunning { process: String },

    #[error("Write permission required for '{path}'")]
    PermissionRequired { path: String },

    #[error("Insufficient disk space at '{path}': need {required_bytes} bytes, only {available_bytes} bytes available")]
    InsufficientDiskSpace {
        path: String,
        required_bytes: u64,
        available_bytes: u64,
    },

    #[error("Installation blocked: {reason}")]
    InstallBlocked { reason: String },

    #[error("Stale backup for '{game_id}': {reason}")]
    StaleBackup { game_id: String, reason: String },

    #[error("Invalid PAK format at '{path}': {reason}")]
    PakFormat { path: String, reason: String },

    #[error("Unsupported installation strategy: {strategy}")]
    UnsupportedStrategy { strategy: String },
}

impl AppError {
    /// Helper to wrap a `std::io::Error` with contextual information.
    pub fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        Self::Io {
            context: context.into(),
            source,
        }
    }

    /// Machine-readable error code for IPC and UI handling.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io { .. } => "IO_ERROR",
            Self::ConfigParse { .. } => "CONFIG_PARSE_ERROR",
            Self::ConfigTooLarge { .. } => "CONFIG_TOO_LARGE",
            Self::ConfigPathUnavailable { .. } => "CONFIG_PATH_UNAVAILABLE",
            Self::InvalidPath { .. } => "INVALID_PATH",
            Self::PathTraversal { .. } => "PATH_TRAVERSAL",
            Self::InvalidHashFormat { .. } => "INVALID_HASH_FORMAT",
            Self::HashMismatch { .. } => "HASH_MISMATCH",
            Self::Serialization { .. } => "SERIALIZATION_ERROR",
            Self::Validation { .. } => "VALIDATION_ERROR",
            Self::NotFound { .. } => "NOT_FOUND",
            Self::Network { .. } => "NETWORK_ERROR",
            Self::UrlRejected { .. } => "URL_REJECTED",
            Self::Cancelled { .. } => "CANCELLED",
            Self::ArchiveInvalid { .. } => "ARCHIVE_INVALID",
            Self::GameRunning { .. } => "GAME_RUNNING",
            Self::PermissionRequired { .. } => "PERMISSION_REQUIRED",
            Self::InsufficientDiskSpace { .. } => "INSUFFICIENT_DISK_SPACE",
            Self::InstallBlocked { .. } => "INSTALL_BLOCKED",
            Self::StaleBackup { .. } => "STALE_BACKUP",
            Self::PakFormat { .. } => "PAK_FORMAT_ERROR",
            Self::UnsupportedStrategy { .. } => "UNSUPPORTED_STRATEGY",
        }
    }

    /// Structured JSON detail payload for diagnostics and UI rendering.
    pub fn detail(&self) -> Option<Value> {
        match self {
            Self::Io { context, source } => Some(json!({
                "context": context,
                "kind": format!("{:?}", source.kind()),
            })),
            Self::ConfigParse { path, detail } => Some(json!({
                "path": path,
                "detail": detail,
            })),
            Self::ConfigTooLarge {
                path,
                size_bytes,
                max_bytes,
            } => Some(json!({
                "path": path,
                "sizeBytes": size_bytes,
                "maxBytes": max_bytes,
            })),
            Self::ConfigPathUnavailable { reason } => Some(json!({
                "reason": reason,
            })),
            Self::InvalidPath { path, reason } => Some(json!({
                "path": path,
                "reason": reason,
            })),
            Self::PathTraversal { path, root } => Some(json!({
                "path": path,
                "root": root,
            })),
            Self::InvalidHashFormat { value } => Some(json!({
                "value": value,
            })),
            Self::HashMismatch {
                path,
                expected,
                actual,
            } => Some(json!({
                "path": path,
                "expected": expected,
                "actual": actual,
            })),
            Self::Serialization { detail } => Some(json!({
                "detail": detail,
            })),
            Self::Validation { field, reason } => Some(json!({
                "field": field,
                "reason": reason,
            })),
            Self::NotFound { resource } => Some(json!({
                "resource": resource,
            })),
            Self::Network { url, detail } => Some(json!({
                "url": url,
                "detail": detail,
            })),
            Self::UrlRejected { url, reason } => Some(json!({
                "url": url,
                "reason": reason,
            })),
            Self::Cancelled { operation } => Some(json!({
                "operation": operation,
            })),
            Self::ArchiveInvalid { path, reason } => Some(json!({
                "path": path,
                "reason": reason,
            })),
            Self::GameRunning { process } => Some(json!({
                "process": process,
            })),
            Self::PermissionRequired { path } => Some(json!({
                "path": path,
            })),
            Self::InsufficientDiskSpace {
                path,
                required_bytes,
                available_bytes,
            } => Some(json!({
                "path": path,
                "requiredBytes": required_bytes,
                "availableBytes": available_bytes,
            })),
            Self::InstallBlocked { reason } => Some(json!({
                "reason": reason,
            })),
            Self::StaleBackup { game_id, reason } => Some(json!({
                "gameId": game_id,
                "reason": reason,
            })),
            Self::PakFormat { path, reason } => Some(json!({
                "path": path,
                "reason": reason,
            })),
            Self::UnsupportedStrategy { strategy } => Some(json!({
                "strategy": strategy,
            })),
        }
    }
}

impl Serialize for AppError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("AppError", 3)?;
        state.serialize_field("code", self.code())?;
        state.serialize_field("message", &self.to_string())?;
        state.serialize_field("detail", &self.detail())?;
        state.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_structured_error_envelope() {
        let err = AppError::PathTraversal {
            path: "../etc/passwd".to_string(),
            root: "/games/demo".to_string(),
        };

        let value = serde_json::to_value(&err).expect("serialize AppError");
        assert_eq!(value["code"], "PATH_TRAVERSAL");
        assert!(value["message"]
            .as_str()
            .expect("message string")
            .contains("../etc/passwd"));
        assert_eq!(value["detail"]["path"], "../etc/passwd");
        assert_eq!(value["detail"]["root"], "/games/demo");
    }

    #[test]
    fn serializes_io_error_with_kind() {
        let io_err = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
        let err = AppError::io("writing target", io_err);

        let value = serde_json::to_value(&err).expect("serialize AppError");
        assert_eq!(value["code"], "IO_ERROR");
        assert_eq!(value["detail"]["context"], "writing target");
        assert_eq!(value["detail"]["kind"], "PermissionDenied");
    }
}
