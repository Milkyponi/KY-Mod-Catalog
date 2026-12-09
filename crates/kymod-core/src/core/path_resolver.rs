//! Cross-OS path normalization, anti-traversal / anti-symlink-escape resolution,
//! and Linux case-insensitive path matching for Windows/Proton game directories.

use crate::core::error::{AppError, AppResult};
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// Normalizes a relative manifest/archive path across OS conventions.
///
/// - Converts `\` separators to `/`.
/// - Rejects NUL bytes, empty paths, absolute paths (Unix `/` or UNC `\\`),
///   Windows drive letters (`C:...`), and `..` parent traversal segments.
/// - Collapses redundant `.` and repeated separators.
pub fn normalize_rel_path(raw: &str) -> AppResult<PathBuf> {
    if raw.is_empty() {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: "path cannot be empty".to_string(),
        });
    }

    if raw.contains('\0') {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: "path contains NUL byte".to_string(),
        });
    }

    let unified = raw.replace('\\', "/");

    if unified.starts_with('/') {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: "absolute paths are not allowed".to_string(),
        });
    }

    if has_windows_drive_prefix(&unified) {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: "Windows drive prefixes are not allowed".to_string(),
        });
    }

    let mut normalized = PathBuf::new();
    for segment in unified.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            return Err(AppError::PathTraversal {
                path: raw.to_string(),
                root: "<relative>".to_string(),
            });
        }
        if has_windows_drive_prefix(segment) {
            return Err(AppError::InvalidPath {
                path: raw.to_string(),
                reason: "drive-letter segment is not allowed".to_string(),
            });
        }
        normalized.push(segment);
    }

    if normalized.as_os_str().is_empty() {
        return Err(AppError::InvalidPath {
            path: raw.to_string(),
            reason: "path resolves to empty relative path".to_string(),
        });
    }

    Ok(normalized)
}

/// Resolves `rel` safely inside `root`, rejecting Zip-Slip traversal and any
/// symlink (including dangling symlinks) that escapes `root`.
pub fn resolve_safe_path(root: &Path, rel: &str) -> AppResult<PathBuf> {
    let normalized = normalize_rel_path(rel).map_err(|err| match err {
        AppError::PathTraversal { path, .. } => AppError::PathTraversal {
            path,
            root: root.display().to_string(),
        },
        other => other,
    })?;

    let canonical_root = canonicalize_if_exists(root)?;
    let mut current = root.to_path_buf();

    for component in normalized.components() {
        if let Component::Normal(seg) = component {
            current.push(seg);
            if let Some(ref canon_root) = canonical_root {
                verify_not_escaping(&current, canon_root, rel, root)?;
            }
        }
    }

    Ok(current)
}

/// Resolves `rel` inside `root` while matching existing directory entries
/// ASCII case-insensitively on case-sensitive filesystems (Linux/Proton).
///
/// - For each segment, if an exact on-disk match exists, it is reused directly.
/// - Otherwise, if an existing sibling entry matches ASCII case-insensitively,
///   its exact on-disk casing is reused to avoid creating duplicate files/dirs.
/// - For non-existent trailing segments, the requested casing is preserved.
/// - Rejects traversal and symlink escapes outside `root` identically to
///   `resolve_safe_path`.
pub fn resolve_case_insensitive(root: &Path, rel: &str) -> AppResult<PathBuf> {
    let normalized = normalize_rel_path(rel).map_err(|err| match err {
        AppError::PathTraversal { path, .. } => AppError::PathTraversal {
            path,
            root: root.display().to_string(),
        },
        other => other,
    })?;

    let canonical_root = canonicalize_if_exists(root)?;
    let mut current = root.to_path_buf();
    let mut parent_exists = root.is_dir();

    for component in normalized.components() {
        let Component::Normal(seg) = component else {
            continue;
        };

        if parent_exists {
            let exact = current.join(seg);
            let chosen = if path_entry_exists(&exact) {
                exact
            } else if let Some(matched) = find_case_insensitive_entry(&current, seg)? {
                current.join(matched)
            } else {
                parent_exists = false;
                exact
            };

            if let Some(ref canon_root) = canonical_root {
                verify_not_escaping(&chosen, canon_root, rel, root)?;
            }

            if parent_exists {
                parent_exists = chosen.is_dir();
            }
            current = chosen;
        } else {
            current.push(seg);
        }
    }

    Ok(current)
}

fn has_windows_drive_prefix(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn canonicalize_if_exists(path: &Path) -> AppResult<Option<PathBuf>> {
    match fs::canonicalize(path) {
        Ok(canon) => Ok(Some(canon)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(AppError::io(
            format!("canonicalizing root {}", path.display()),
            err,
        )),
    }
}

fn path_entry_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn find_case_insensitive_entry(dir: &Path, target: &std::ffi::OsStr) -> AppResult<Option<OsString>> {
    let Some(target_str) = target.to_str() else {
        return Ok(None);
    };

    let read_dir = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(AppError::io(
                format!("reading directory {}", dir.display()),
                err,
            ));
        }
    };

    let mut matches: Vec<OsString> = Vec::new();
    for entry_res in read_dir {
        let entry = entry_res.map_err(|err| {
            AppError::io(format!("iterating directory {}", dir.display()), err)
        })?;
        let name = entry.file_name();
        if let Some(name_str) = name.to_str() {
            if name_str.eq_ignore_ascii_case(target_str) {
                matches.push(name);
            }
        }
    }

    matches.sort();
    Ok(matches.into_iter().next())
}

fn verify_not_escaping(
    candidate: &Path,
    canonical_root: &Path,
    original_rel: &str,
    original_root: &Path,
) -> AppResult<()> {
    let meta = match fs::symlink_metadata(candidate) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(AppError::io(
                format!("inspecting metadata for {}", candidate.display()),
                err,
            ));
        }
    };

    // First try canonicalizing existing targets (handles both regular paths and live symlinks).
    match fs::canonicalize(candidate) {
        Ok(canon_candidate) => {
            if !canon_candidate.starts_with(canonical_root) {
                return Err(AppError::PathTraversal {
                    path: original_rel.to_string(),
                    root: original_root.display().to_string(),
                });
            }
            return Ok(());
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && meta.file_type().is_symlink() => {
            // Dangling symlink: resolve its link target lexically against candidate's parent
            // and reject if it escapes canonical_root.
            let link_target = fs::read_link(candidate).map_err(|e| {
                AppError::io(format!("reading symlink {}", candidate.display()), e)
            })?;
            let resolved_target = if link_target.is_absolute() {
                lexical_normalize(&link_target)
            } else {
                let parent_canon = candidate
                    .parent()
                    .and_then(|p| fs::canonicalize(p).ok())
                    .unwrap_or_else(|| canonical_root.to_path_buf());
                lexical_normalize(&parent_canon.join(&link_target))
            };
            if !resolved_target.starts_with(canonical_root) {
                return Err(AppError::PathTraversal {
                    path: original_rel.to_string(),
                    root: original_root.display().to_string(),
                });
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(AppError::io(
                format!("canonicalizing {}", candidate.display()),
                err,
            ));
        }
    }

    Ok(())
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn normalizes_valid_relative_paths_and_backslashes() {
        assert_eq!(
            normalize_rel_path(r"Content\Subtitles\en\lines.csv").expect("normalize"),
            PathBuf::from("Content/Subtitles/en/lines.csv")
        );
        assert_eq!(
            normalize_rel_path("./a//b/./c/").expect("normalize"),
            PathBuf::from("a/b/c")
        );
    }

    #[test]
    fn rejects_empty_absolute_drive_nul_and_traversal() {
        let invalid_cases = [
            "",
            ".",
            "./",
            "///",
            "/etc/passwd",
            r"\\server\share\file",
            "C:/Windows/System32",
            r"D:\Games\file.pak",
            "a/b\0c",
        ];
        for raw in invalid_cases {
            let err = normalize_rel_path(raw).expect_err(&format!("expected error for {raw:?}"));
            assert_eq!(err.code(), "INVALID_PATH", "for input {raw:?}");
        }

        let traversal_cases = ["..", "../secret", "a/../../secret", r"a\..\b"];
        for raw in traversal_cases {
            let err = normalize_rel_path(raw).expect_err(&format!("expected traversal for {raw:?}"));
            assert_eq!(err.code(), "PATH_TRAVERSAL", "for input {raw:?}");
        }
    }

    #[test]
    fn resolve_safe_path_contains_within_root() {
        let tmp = tempdir().expect("tempdir");
        let resolved =
            resolve_safe_path(tmp.path(), r"Content\Text\en\main.sjson").expect("safe path");
        assert_eq!(resolved, tmp.path().join("Content/Text/en/main.sjson"));

        let err = resolve_safe_path(tmp.path(), "../outside.txt").expect_err("reject traversal");
        assert_eq!(err.code(), "PATH_TRAVERSAL");
    }

    #[cfg(unix)]
    #[test]
    fn resolve_safe_path_blocks_symlink_and_dangling_symlink_escapes() {
        use std::os::unix::fs::symlink;

        let outer = tempdir().expect("outer");
        let root = outer.path().join("game");
        let outside = outer.path().join("outside");
        fs::create_dir_all(&root).expect("mkdir game");
        fs::create_dir_all(&outside).expect("mkdir outside");

        // Live symlink escaping root
        symlink(&outside, root.join("escape_dir")).expect("symlink live");
        let err = resolve_safe_path(&root, "escape_dir/payload.txt")
            .expect_err("must block live symlink escape");
        assert_eq!(err.code(), "PATH_TRAVERSAL");

        // Dangling symlink pointing outside root
        symlink(outside.join("nonexistent_dir"), root.join("dangling_escape"))
            .expect("symlink dangling");
        let err = resolve_safe_path(&root, "dangling_escape/payload.txt")
            .expect_err("must block dangling symlink escape");
        assert_eq!(err.code(), "PATH_TRAVERSAL");

        // Internal symlink staying inside root is allowed
        let internal_target = root.join("real_subdir");
        fs::create_dir_all(&internal_target).expect("mkdir internal");
        symlink(&internal_target, root.join("link_subdir")).expect("symlink internal");
        let ok_path =
            resolve_safe_path(&root, "link_subdir/file.txt").expect("internal symlink ok");
        assert_eq!(ok_path, root.join("link_subdir/file.txt"));
    }

    #[test]
    fn resolve_case_insensitive_reuses_on_disk_casing_and_preserves_new_tail() {
        let tmp = tempdir().expect("tempdir");
        let existing_dir = tmp.path().join("Content").join("Subtitles").join("en");
        fs::create_dir_all(&existing_dir).expect("mkdir");
        fs::write(existing_dir.join("Dialogue.csv"), b"hello").expect("write file");

        // All-lowercase query resolves to exact on-disk casing
        let resolved_existing =
            resolve_case_insensitive(tmp.path(), "content/subtitles/en/dialogue.csv")
                .expect("resolve existing case-insensitively");
        assert_eq!(
            resolved_existing,
            tmp.path().join("Content/Subtitles/en/Dialogue.csv")
        );

        // Non-existent trailing segments preserve requested casing after matched prefix
        let resolved_new =
            resolve_case_insensitive(tmp.path(), r"CONTENT\subtitles\EN\NewFolder\NewFile.bin")
                .expect("resolve with new tail");
        assert_eq!(
            resolved_new,
            tmp.path().join("Content/Subtitles/en/NewFolder/NewFile.bin")
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_case_insensitive_also_blocks_symlink_escape() {
        use std::os::unix::fs::symlink;

        let outer = tempdir().expect("outer");
        let root = outer.path().join("game");
        let outside = outer.path().join("outside");
        fs::create_dir_all(&root).expect("mkdir game");
        fs::create_dir_all(&outside).expect("mkdir outside");

        symlink(&outside, root.join("Mods")).expect("symlink");
        let err = resolve_case_insensitive(&root, "mods/evil.pak")
            .expect_err("must block case-insensitive symlink escape");
        assert_eq!(err.code(), "PATH_TRAVERSAL");
    }
}
