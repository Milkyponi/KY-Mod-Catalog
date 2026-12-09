//! Streaming SHA-256 hashing and verification with constant memory usage.

use crate::core::error::{AppError, AppResult};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Fixed 64 KiB streaming buffer so multi-GB game archives hash in constant memory.
pub const HASH_BUFFER_SIZE: usize = 64 * 1024;

/// Computes the lowercase 64-character SHA-256 hex digest of an in-memory byte slice.
pub fn sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    encode_lower_hex(&hasher.finalize())
}

/// Computes the lowercase 64-character SHA-256 hex digest from any `Read` stream
/// using a fixed 64 KiB buffer.
pub fn sha256_reader<R: Read>(mut reader: R) -> AppResult<String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; HASH_BUFFER_SIZE];

    loop {
        let bytes_read = reader
            .read(&mut buf)
            .map_err(|err| AppError::io("reading stream for SHA-256", err))?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buf[..bytes_read]);
    }

    Ok(encode_lower_hex(&hasher.finalize()))
}

/// Computes the lowercase 64-character SHA-256 hex digest of a file on disk
/// using a fixed 64 KiB streaming buffer.
pub fn sha256_file(path: &Path) -> AppResult<String> {
    let file = File::open(path)
        .map_err(|err| AppError::io(format!("opening {} for SHA-256", path.display()), err))?;
    sha256_reader(file)
}

/// Returns `true` if `hex` is a valid 64-character ASCII hexadecimal SHA-256 digest.
pub fn is_valid_sha256_hex(hex: &str) -> bool {
    hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Verifies that `path` matches `expected_hex` (case-insensitive comparison).
///
/// Returns `Err(AppError::InvalidHashFormat)` if `expected_hex` is not a valid
/// 64-character hex string.
pub fn verify_sha256(path: &Path, expected_hex: &str) -> AppResult<bool> {
    if !is_valid_sha256_hex(expected_hex) {
        return Err(AppError::InvalidHashFormat {
            value: expected_hex.to_string(),
        });
    }

    let actual = sha256_file(path)?;
    Ok(actual.eq_ignore_ascii_case(expected_hex))
}

/// Verifies that `path` matches `expected_hex`, returning the computed digest on
/// success or `AppError::HashMismatch` on mismatch.
pub fn require_sha256(path: &Path, expected_hex: &str) -> AppResult<String> {
    if !is_valid_sha256_hex(expected_hex) {
        return Err(AppError::InvalidHashFormat {
            value: expected_hex.to_string(),
        });
    }

    let actual = sha256_file(path)?;
    if actual.eq_ignore_ascii_case(expected_hex) {
        Ok(actual)
    } else {
        Err(AppError::HashMismatch {
            path: path.display().to_string(),
            expected: expected_hex.to_ascii_lowercase(),
            actual,
        })
    }
}

fn encode_lower_hex(bytes: &[u8]) -> String {
    const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX_DIGITS[(byte >> 4) as usize] as char);
        out.push(HEX_DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    const EMPTY_SHA256: &str =
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const ABC_SHA256: &str =
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn hashes_known_vectors() {
        assert_eq!(sha256_bytes(b""), EMPTY_SHA256);
        assert_eq!(sha256_bytes(b"abc"), ABC_SHA256);
    }

    #[test]
    fn streaming_file_hash_matches_in_memory_hash_across_multiple_chunks() {
        let tmp = tempdir().expect("tempdir");
        let file_path = tmp.path().join("chunked.bin");

        // 200 KiB payload (> 3x the 64 KiB streaming buffer)
        let payload: Vec<u8> = (0..(200 * 1024)).map(|i| (i % 251) as u8).collect();
        fs::write(&file_path, &payload).expect("write payload");

        let expected = sha256_bytes(&payload);
        let actual = sha256_file(&file_path).expect("sha256_file");
        assert_eq!(actual, expected);

        // Case-insensitive verification
        let upper = expected.to_ascii_uppercase();
        assert!(verify_sha256(&file_path, &upper).expect("verify upper"));
        assert_eq!(
            require_sha256(&file_path, &upper).expect("require upper"),
            expected
        );
    }

    #[test]
    fn verify_sha256_rejects_invalid_hex_format_and_detects_mismatch() {
        let tmp = tempdir().expect("tempdir");
        let file_path = tmp.path().join("sample.txt");
        fs::write(&file_path, b"abc").expect("write sample");

        let bad_len = verify_sha256(&file_path, "deadbeef").expect_err("short hex");
        assert_eq!(bad_len.code(), "INVALID_HASH_FORMAT");

        let bad_char = verify_sha256(
            &file_path,
            "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
        )
        .expect_err("non-hex");
        assert_eq!(bad_char.code(), "INVALID_HASH_FORMAT");

        assert!(!verify_sha256(&file_path, EMPTY_SHA256).expect("mismatch returns false"));

        let mismatch_err =
            require_sha256(&file_path, EMPTY_SHA256).expect_err("require should error");
        assert_eq!(mismatch_err.code(), "HASH_MISMATCH");
    }
}
