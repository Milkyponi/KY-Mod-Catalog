//! Selective vanilla backup, third-party mod quarantine, atomic receipt
//! persistence, and anti-stale Restore Guard.

use crate::core::config::AppPaths;
use crate::core::error::{AppError, AppResult};
use crate::core::hash::sha256_file;
use crate::core::models::{InstallReceipt, InstallStrategy};
use crate::core::path_resolver::{resolve_case_insensitive, resolve_safe_path};
use crate::installer::tx::atomic_install_file;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Returns the canonical receipt path `<data_dir>/receipts/<game_id>.json`.
pub fn receipt_path(paths: &AppPaths, game_id: &str) -> PathBuf {
    paths.receipts_dir().join(format!("{game_id}.json"))
}

/// Loads an `InstallReceipt` for `game_id`, returning `Ok(None)` if not installed.
pub fn load_receipt(paths: &AppPaths, game_id: &str) -> AppResult<Option<InstallReceipt>> {
    let path = receipt_path(paths, game_id);
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            return Err(AppError::io(
                format!("reading receipt at {}", path.display()),
                err,
            ));
        }
    };

    let receipt: InstallReceipt =
        serde_json::from_slice(&bytes).map_err(|err| AppError::Serialization {
            detail: format!("parsing receipt at {}: {err}", path.display()),
        })?;
    Ok(Some(receipt))
}

/// Persists `receipt` atomically using a sibling `.tmp` file + `sync_all` + `rename`.
pub fn save_receipt(paths: &AppPaths, receipt: &InstallReceipt) -> AppResult<()> {
    let path = receipt_path(paths, &receipt.game_id);
    let parent = path.parent().ok_or_else(|| AppError::InvalidPath {
        path: path.display().to_string(),
        reason: "receipt path has no parent directory".to_string(),
    })?;

    fs::create_dir_all(parent).map_err(|err| {
        AppError::io(
            format!("creating receipts directory {}", parent.display()),
            err,
        )
    })?;

    let mut bytes = serde_json::to_vec_pretty(receipt).map_err(|err| AppError::Serialization {
        detail: err.to_string(),
    })?;
    bytes.push(b'\n');

    let tmp_path = parent.join(format!(
        ".{}.json.{}.tmp",
        receipt.game_id,
        std::process::id()
    ));

    write_and_sync(&tmp_path, &bytes)?;

    if let Err(rename_err) = fs::rename(&tmp_path, &path) {
        let fallback = write_and_sync(&path, &bytes);
        let _ = fs::remove_file(&tmp_path);
        fallback.map_err(|_| {
            AppError::io(
                format!(
                    "atomic rename {} -> {} failed (and fallback write failed)",
                    tmp_path.display(),
                    path.display()
                ),
                rename_err,
            )
        })?;
    }

    Ok(())
}

/// Deletes the persisted receipt for `game_id` (no-op if already absent).
pub fn delete_receipt(paths: &AppPaths, game_id: &str) -> AppResult<()> {
    let path = receipt_path(paths, game_id);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(AppError::io(
            format!("deleting receipt at {}", path.display()),
            err,
        )),
    }
}

/// Selectively backs up `src` into `<backup_root>/<rel>` ONLY if a backup does
/// not already exist there.
///
/// This guarantees upgrading a mod from v1.0 -> v1.1 never overwrites the
/// original vanilla backup.
pub fn backup_file_if_needed(src: &Path, backup_root: &Path, rel: &Path) -> AppResult<PathBuf> {
    let rel_str = rel.to_string_lossy().replace('\\', "/");
    let dest = resolve_safe_path(backup_root, &rel_str)?;
    if dest.is_file() {
        return Ok(dest);
    }

    atomic_install_file(src, &dest)?;
    Ok(dest)
}

/// Moves conflicting third-party files or directories from `game_root` into
/// `quarantine_root` (preserving relative structure). Never permanently deletes
/// user files.
pub fn quarantine_conflict_paths(
    game_root: &Path,
    matched_rel_paths: &[String],
    quarantine_root: &Path,
) -> AppResult<Vec<String>> {
    let mut normalized: Vec<String> = matched_rel_paths
        .iter()
        .map(|p| p.trim().replace('\\', "/").trim_matches('/').to_string())
        .filter(|p| !p.is_empty())
        .collect();
    normalized.sort();
    normalized.dedup();

    // If a parent folder is already scheduled for quarantine, skip its children.
    let mut top_level: Vec<String> = Vec::new();
    for candidate in normalized {
        let covered_by_parent = top_level.iter().any(|parent| {
            let prefix = format!("{parent}/");
            candidate.len() > prefix.len()
                && candidate[..prefix.len()].eq_ignore_ascii_case(&prefix)
        });
        if !covered_by_parent {
            top_level.push(candidate);
        }
    }

    let mut quarantined = Vec::new();
    for rel in top_level {
        let src = resolve_case_insensitive(game_root, &rel)?;
        if !src.exists() {
            continue;
        }

        let dest = resolve_safe_path(quarantine_root, &rel)?;
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                AppError::io(
                    format!("creating quarantine parent {}", parent.display()),
                    err,
                )
            })?;
        }

        move_path_safe(&src, &dest)?;
        quarantined.push(rel);
    }

    Ok(quarantined)
}

/// Anti-stale Restore Guard: prevents blindly restoring an older vanilla backup
/// over a game that has been updated or modified externally by Steam/Epic/GOG.
pub fn check_restore_guard(
    receipt: &InstallReceipt,
    current_store_build_id: Option<&str>,
    _game_root: &Path,
    target_root: &Path,
) -> AppResult<()> {
    if let (Some(at_install), Some(current)) = (
        receipt.store_build_id_at_install.as_deref(),
        current_store_build_id,
    ) {
        if !at_install.is_empty() && !current.is_empty() && at_install != current {
            return Err(AppError::StaleBackup {
                game_id: receipt.game_id.clone(),
                reason: format!(
                    "store build ID changed since install (installed on '{at_install}', current '{current}')"
                ),
            });
        }
    }

    match receipt.strategy {
        InstallStrategy::FileReplace
        | InstallStrategy::ModFolderDrop
        | InstallStrategy::UserAppdataDrop => {
            for record in &receipt.files {
                let target = resolve_case_insensitive(target_root, &record.relative_path)?;
                if !target.is_file() {
                    return Err(AppError::StaleBackup {
                        game_id: receipt.game_id.clone(),
                        reason: format!(
                            "installed file '{}' is missing on disk (game may have been updated or verified)",
                            record.relative_path
                        ),
                    });
                }

                let actual = sha256_file(&target)?;
                if !actual.eq_ignore_ascii_case(&record.installed_sha256) {
                    return Err(AppError::StaleBackup {
                        game_id: receipt.game_id.clone(),
                        reason: format!(
                            "installed file '{}' was modified externally (expected {}, found {})",
                            record.relative_path, record.installed_sha256, actual
                        ),
                    });
                }
            }
        }
        InstallStrategy::HeapsPakPatch
        | InstallStrategy::AgarWadPatch
        | InstallStrategy::RggParcPatch => {
            // Binary container patchers additionally verify container integrity
            // and patched entry checksums in their strategy restore routines.
        }
    }

    Ok(())
}

fn move_path_safe(src: &Path, dest: &Path) -> AppResult<()> {
    if fs::rename(src, dest).is_ok() {
        return Ok(());
    }

    // Cross-device fallback: copy recursively, then remove source.
    if src.is_dir() {
        copy_dir_recursive(src, dest)?;
        fs::remove_dir_all(src).map_err(|err| {
            AppError::io(
                format!("removing quarantined source dir {}", src.display()),
                err,
            )
        })?;
    } else {
        atomic_install_file(src, dest)?;
        fs::remove_file(src).map_err(|err| {
            AppError::io(
                format!("removing quarantined source file {}", src.display()),
                err,
            )
        })?;
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dest: &Path) -> AppResult<()> {
    fs::create_dir_all(dest)
        .map_err(|err| AppError::io(format!("creating dir {}", dest.display()), err))?;

    let entries = fs::read_dir(src)
        .map_err(|err| AppError::io(format!("reading dir {}", src.display()), err))?;

    for entry_res in entries {
        let entry = entry_res
            .map_err(|err| AppError::io(format!("iterating dir {}", src.display()), err))?;
        let src_child = entry.path();
        let dest_child = dest.join(entry.file_name());
        if src_child.is_dir() {
            copy_dir_recursive(&src_child, &dest_child)?;
        } else {
            atomic_install_file(&src_child, &dest_child)?;
        }
    }

    Ok(())
}

fn write_and_sync(target: &Path, bytes: &[u8]) -> AppResult<()> {
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(target)
        .map_err(|err| AppError::io(format!("opening {} for write", target.display()), err))?;
    file.write_all(bytes)
        .map_err(|err| AppError::io(format!("writing {}", target.display()), err))?;
    file.flush()
        .map_err(|err| AppError::io(format!("flushing {}", target.display()), err))?;
    file.sync_all()
        .map_err(|err| AppError::io(format!("syncing {}", target.display()), err))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::hash::sha256_bytes;
    use crate::core::models::{FileAction, InstalledFileRecord, StoreKind};
    use tempfile::tempdir;

    fn sample_receipt(game_root: &Path, installed_hash: &str) -> InstallReceipt {
        InstallReceipt {
            schema_version: 1,
            game_id: "demo".to_string(),
            mod_version: "1.0.0".to_string(),
            variant_id: None,
            strategy: InstallStrategy::FileReplace,
            install_root: game_root.display().to_string(),
            store: StoreKind::Steam,
            store_build_id_at_install: Some("10001".to_string()),
            installed_at: "2026-12-10T00:00:00Z".to_string(),
            backup_is_vanilla: true,
            backup_dir: None,
            quarantined_items: Vec::new(),
            files: vec![InstalledFileRecord {
                relative_path: "data/text.bin".to_string(),
                action: FileAction::Replaced,
                original_sha256: Some(sha256_bytes(b"vanilla")),
                installed_sha256: installed_hash.to_string(),
            }],
        }
    }

    #[test]
    fn backup_file_if_needed_never_overwrites_existing_vanilla_backup() {
        let tmp = tempdir().expect("tempdir");
        let src = tmp.path().join("game/text.bin");
        let backup_root = tmp.path().join("backups/demo");
        fs::create_dir_all(src.parent().expect("parent")).expect("mkdir");

        fs::write(&src, b"VANILLA_CONTENT").expect("write vanilla");
        let backed =
            backup_file_if_needed(&src, &backup_root, Path::new("text.bin")).expect("backup 1");
        assert_eq!(fs::read(&backed).expect("read"), b"VANILLA_CONTENT");

        // Simulate upgrade: game file is now mod v1.0, backup must remain vanilla!
        fs::write(&src, b"MOD_V1_CONTENT").expect("write mod");
        let backed2 =
            backup_file_if_needed(&src, &backup_root, Path::new("text.bin")).expect("backup 2");
        assert_eq!(fs::read(&backed2).expect("read"), b"VANILLA_CONTENT");
    }

    #[test]
    fn restore_guard_rejects_build_id_change_and_external_file_change() {
        let tmp = tempdir().expect("tempdir");
        let game_root = tmp.path().join("game");
        fs::create_dir_all(game_root.join("data")).expect("mkdir");
        fs::write(game_root.join("data/text.bin"), b"mod_v1").expect("write mod");

        let receipt = sample_receipt(&game_root, &sha256_bytes(b"mod_v1"));

        // Matching build id & hash passes.
        check_restore_guard(&receipt, Some("10001"), &game_root, &game_root)
            .expect("guard passes");

        // Changed Steam build ID triggers STALE_BACKUP.
        let err = check_restore_guard(&receipt, Some("10002"), &game_root, &game_root)
            .expect_err("must reject changed build id");
        assert_eq!(err.code(), "STALE_BACKUP");

        // External file overwrite triggers STALE_BACKUP even if build ID matches.
        fs::write(game_root.join("data/text.bin"), b"steam_patched_v2").expect("overwrite");
        let err2 = check_restore_guard(&receipt, Some("10001"), &game_root, &game_root)
            .expect_err("must reject externally modified file");
        assert_eq!(err2.code(), "STALE_BACKUP");
    }

    #[test]
    fn quarantine_moves_conflicting_mod_intact() {
        let tmp = tempdir().expect("tempdir");
        let game_root = tmp.path().join("game");
        let quarantine_root = tmp.path().join("quarantine/witcher3/ts");
        let conflict_file = game_root.join("mods/modIndoLama/content/en.w3strings");
        fs::create_dir_all(conflict_file.parent().expect("parent")).expect("mkdir");
        fs::write(&conflict_file, b"OLD_THIRD_PARTY_MOD").expect("write conflict");

        let moved = quarantine_conflict_paths(
            &game_root,
            &["mods/modIndoLama/content/en.w3strings".to_string()],
            &quarantine_root,
        )
        .expect("quarantine");

        assert_eq!(moved, vec!["mods/modIndoLama/content/en.w3strings"]);
        assert!(!conflict_file.exists());
        assert_eq!(
            fs::read(quarantine_root.join("mods/modIndoLama/content/en.w3strings"))
                .expect("read quarantined"),
            b"OLD_THIRD_PARTY_MOD"
        );
    }
}
