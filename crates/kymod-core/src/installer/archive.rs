//! Safe ZIP archive extraction with Zip-Slip, symlink, prefix-stripping,
//! variant-subdirectory, and exclusion-list handling.

use crate::core::error::{AppError, AppResult};
use crate::core::path_resolver::{normalize_rel_path, resolve_safe_path};
use std::fs::{self, File};
use std::io;
use std::path::{Component, Path, PathBuf};
use zip::ZipArchive;

/// Unix file mode bitmask for file type (S_IFMT) and symlink (S_IFLNK).
const UNIX_FILE_TYPE_MASK: u32 = 0o170_000;
const UNIX_SYMLINK_TYPE: u32 = 0o120_000;

/// Rules controlling how entries inside a mod ZIP archive are filtered and mapped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExtractSpec {
    /// Optional archive root prefix to strip (e.g. `"DemoIndo/"`).
    /// When non-empty, entries outside this prefix are skipped.
    pub strip_prefix: String,
    /// Optional variant subdirectory to strip after `strip_prefix`
    /// (e.g. `"variant_gamepad/"`).
    pub variant_subdir: Option<String>,
    /// Basenames or relative paths to exclude (ASCII case-insensitive).
    pub exclude_files: Vec<String>,
}

/// Extracts files from `zip_path` into `staging_dir` according to `spec`.
///
/// Security guarantees:
/// - Rejects any symlink entry (Unix mode `0o120000`).
/// - Rejects any Zip-Slip path traversal (`..`, absolute paths, drive letters)
///   before prefix stripping.
/// - Confines every extracted file inside `staging_dir` via `resolve_safe_path`.
///
/// Returns a sorted list of extracted relative `PathBuf`s (using forward-slash
/// normalized components).
pub fn extract_archive_safely(
    zip_path: &Path,
    staging_dir: &Path,
    spec: &ExtractSpec,
) -> AppResult<Vec<PathBuf>> {
    let file = File::open(zip_path)
        .map_err(|err| AppError::io(format!("opening archive {}", zip_path.display()), err))?;
    let mut archive = ZipArchive::new(file).map_err(|err| AppError::ArchiveInvalid {
        path: zip_path.display().to_string(),
        reason: err.to_string(),
    })?;

    fs::create_dir_all(staging_dir).map_err(|err| {
        AppError::io(
            format!("creating staging directory {}", staging_dir.display()),
            err,
        )
    })?;

    let prefix_segments = parse_prefix_segments(&spec.strip_prefix)?;
    let variant_segments = match spec.variant_subdir.as_deref() {
        Some(raw) if !raw.trim().is_empty() => parse_prefix_segments(raw)?,
        _ => Vec::new(),
    };
    let excluded_normalized: Vec<String> = spec
        .exclude_files
        .iter()
        .map(|s| s.trim().replace('\\', "/").to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    let mut extracted = Vec::new();

    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|err| AppError::ArchiveInvalid {
                path: zip_path.display().to_string(),
                reason: format!("reading entry #{index}: {err}"),
            })?;

        let is_symlink = entry.is_symlink()
            || entry
                .unix_mode()
                .is_some_and(|mode| (mode & UNIX_FILE_TYPE_MASK) == UNIX_SYMLINK_TYPE);
        if is_symlink {
            return Err(AppError::ArchiveInvalid {
                path: zip_path.display().to_string(),
                reason: format!("symlink entry '{}' is not allowed", entry.name()),
            });
        }

        let raw_name = entry.name().to_string();
        let trimmed = raw_name.trim_end_matches(['/', '\\']);
        if trimmed.is_empty() || trimmed == "." {
            continue;
        }

        // Validate every raw entry path against Zip-Slip before any filtering.
        let normalized = normalize_rel_path(trimmed).map_err(|err| match err {
            AppError::PathTraversal { path, .. } => AppError::PathTraversal {
                path,
                root: staging_dir.display().to_string(),
            },
            other => other,
        })?;

        let segments = path_to_segments(&normalized);

        let after_prefix = match strip_segments_ci(&segments, &prefix_segments) {
            Some(rest) => rest,
            None => continue,
        };

        let after_variant = match strip_segments_ci(after_prefix, &variant_segments) {
            Some(rest) => rest,
            None => continue,
        };

        if after_variant.is_empty() || entry.is_dir() {
            continue;
        }

        let rel_str = after_variant.join("/");
        let basename = after_variant
            .last()
            .map(String::as_str)
            .unwrap_or_default();

        if is_excluded(&rel_str, basename, &excluded_normalized) {
            continue;
        }

        let dest = resolve_safe_path(staging_dir, &rel_str)?;
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                AppError::io(
                    format!("creating staging parent directory {}", parent.display()),
                    err,
                )
            })?;
        }

        let mut out_file = File::create(&dest).map_err(|err| {
            AppError::io(format!("creating staged file {}", dest.display()), err)
        })?;
        io::copy(&mut entry, &mut out_file).map_err(|err| {
            AppError::io(
                format!(
                    "extracting '{}' from {} to {}",
                    raw_name,
                    zip_path.display(),
                    dest.display()
                ),
                err,
            )
        })?;

        extracted.push(PathBuf::from(rel_str));
    }

    extracted.sort();
    extracted.dedup();
    Ok(extracted)
}

fn parse_prefix_segments(raw: &str) -> AppResult<Vec<String>> {
    let trimmed = raw.trim().trim_matches(['/', '\\']);
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    let normalized = normalize_rel_path(trimmed)?;
    Ok(path_to_segments(&normalized))
}

fn path_to_segments(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(seg) => Some(seg.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

fn strip_segments_ci<'a>(segments: &'a [String], prefix: &[String]) -> Option<&'a [String]> {
    if prefix.is_empty() {
        return Some(segments);
    }
    if segments.len() < prefix.len() {
        return None;
    }
    for (seg, pref) in segments.iter().zip(prefix.iter()) {
        if !seg.eq_ignore_ascii_case(pref) {
            return None;
        }
    }
    Some(&segments[prefix.len()..])
}

fn is_excluded(rel_path: &str, basename: &str, excluded_lower: &[String]) -> bool {
    let rel_lower = rel_path.to_ascii_lowercase();
    let base_lower = basename.to_ascii_lowercase();
    excluded_lower
        .iter()
        .any(|ex| ex == &base_lower || ex == &rel_lower)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    fn write_test_zip(path: &Path, entries: &[(&str, &[u8], Option<u32>)]) {
        let file = File::create(path).expect("create zip");
        let mut writer = ZipWriter::new(file);
        for (name, bytes, mode) in entries {
            let mut opts = SimpleFileOptions::default();
            if let Some(m) = mode {
                opts = opts.unix_permissions(*m);
            }
            writer.start_file(*name, opts).expect("start file");
            writer.write_all(bytes).expect("write bytes");
        }
        writer.finish().expect("finish zip");
    }

    #[test]
    fn extracts_with_strip_prefix_variant_subdir_and_excludes() {
        let tmp = tempdir().expect("tempdir");
        let zip_path = tmp.path().join("mod.zip");
        let staging = tmp.path().join("staging");

        write_test_zip(
            &zip_path,
            &[
                ("INSTALL.bat", b"echo no", None),
                ("PANDUAN.txt", b"readme", None),
                ("DemoIndo/variant_keyboard/Content/main.sjson", b"kb", None),
                (
                    "DemoIndo/variant_gamepad/Content/Text/en/main.sjson",
                    b"gp-text",
                    None,
                ),
                (
                    "DemoIndo/variant_gamepad/Content/Text/en/README.txt",
                    b"skip-me",
                    None,
                ),
                (
                    "DemoIndo/variant_gamepad/Content/Icons/btn.png",
                    b"gp-icon",
                    None,
                ),
            ],
        );

        let spec = ExtractSpec {
            strip_prefix: "demoindo/".to_string(),
            variant_subdir: Some("VARIANT_GAMEPAD/".to_string()),
            exclude_files: vec!["readme.txt".to_string()],
        };

        let extracted = extract_archive_safely(&zip_path, &staging, &spec).expect("extract");
        assert_eq!(
            extracted,
            vec![
                PathBuf::from("Content/Icons/btn.png"),
                PathBuf::from("Content/Text/en/main.sjson"),
            ]
        );
        assert_eq!(
            fs::read(staging.join("Content/Text/en/main.sjson")).expect("read"),
            b"gp-text"
        );
        assert!(!staging.join("INSTALL.bat").exists());
        assert!(!staging.join("Content/Text/en/README.txt").exists());
    }

    #[test]
    fn rejects_zip_slip_traversal() {
        let tmp = tempdir().expect("tempdir");
        let zip_path = tmp.path().join("evil.zip");
        let staging = tmp.path().join("staging");

        write_test_zip(&zip_path, &[("../escape.txt", b"pwned", None)]);

        let err = extract_archive_safely(&zip_path, &staging, &ExtractSpec::default())
            .expect_err("must reject zip slip");
        assert_eq!(err.code(), "PATH_TRAVERSAL");
    }

    #[test]
    fn rejects_unix_symlink_entries() {
        let tmp = tempdir().expect("tempdir");
        let zip_path = tmp.path().join("symlink.zip");
        let staging = tmp.path().join("staging");

        let file = File::create(&zip_path).expect("create zip");
        let mut writer = ZipWriter::new(file);
        writer
            .add_symlink("link_out", "/etc/passwd", SimpleFileOptions::default())
            .expect("add symlink");
        writer.finish().expect("finish zip");

        let err = extract_archive_safely(&zip_path, &staging, &ExtractSpec::default())
            .expect_err("must reject symlink");
        assert_eq!(err.code(), "ARCHIVE_INVALID");
    }
}
