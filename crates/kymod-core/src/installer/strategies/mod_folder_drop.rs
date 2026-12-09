//! `mod_folder_drop` strategy: non-destructively drops mod files into
//! `<game_root>/<target_subdir>`, selectively backing up any pre-existing file
//! at the same path and cleanly removing added files + empty dirs on restore.

use crate::core::error::{AppError, AppResult};
use crate::core::hash::sha256_file;
use crate::core::models::{FileAction, InstallReceipt, InstalledFileRecord};
use crate::core::path_resolver::{resolve_case_insensitive, resolve_safe_path};
use crate::installer::backup::backup_file_if_needed;
use crate::installer::strategies::file_replace::cleanup_empty_parents;
use crate::installer::tx::FileTransaction;
use std::fs;
use std::path::{Path, PathBuf};

/// Installs `staged_rel_files` into `<game_root>/<target_subdir>`.
///
/// Returned `InstalledFileRecord::relative_path` values are relative to `game_root`
/// (including `target_subdir` when non-empty) so the receipt & restore guard can
/// verify them directly against `game_root`.
pub fn apply_mod_folder_drop(
    game_root: &Path,
    target_subdir: &str,
    staging_dir: &Path,
    staged_rel_files: &[PathBuf],
    backup_root: &Path,
    tx_root: &Path,
    existing_receipt: Option<&InstallReceipt>,
) -> AppResult<Vec<InstalledFileRecord>> {
    let clean_sub = target_subdir.trim().replace('\\', "/");
    let clean_sub = clean_sub.trim_matches('/');

    let mut tx = FileTransaction::new(tx_root)?;
    let mut records = Vec::with_capacity(staged_rel_files.len());

    for rel in staged_rel_files {
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        let staged_src = resolve_safe_path(staging_dir, &rel_str)?;
        let game_rel = if clean_sub.is_empty() {
            rel_str.clone()
        } else {
            format!("{clean_sub}/{rel_str}")
        };

        let target = resolve_case_insensitive(game_root, &game_rel)?;
        let installed_sha256 = sha256_file(&staged_src)?;

        let prev_record = existing_receipt.and_then(|r| {
            r.files
                .iter()
                .find(|f| f.relative_path.eq_ignore_ascii_case(&game_rel))
        });

        let (action, original_sha256) = if target.is_file() {
            // If we previously added this file ourselves, keep FileAction::Added
            // so restore still deletes it cleanly instead of expecting a backup.
            if matches!(prev_record.map(|r| r.action), Some(FileAction::Added)) {
                tx.apply_file_replace(&staged_src, &target)?;
                (FileAction::Added, None)
            } else {
                let backed = backup_file_if_needed(&target, backup_root, Path::new(&game_rel))?;
                let orig_hash = prev_record
                    .and_then(|r| r.original_sha256.clone())
                    .unwrap_or(sha256_file(&backed)?);
                tx.apply_file_replace(&staged_src, &target)?;
                (FileAction::Replaced, Some(orig_hash))
            }
        } else {
            tx.apply_file_add(&staged_src, &target)?;
            (FileAction::Added, None)
        };

        records.push(InstalledFileRecord {
            relative_path: game_rel,
            action,
            original_sha256,
            installed_sha256,
        });
    }

    tx.commit()?;
    records.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    Ok(records)
}

/// Restores a `mod_folder_drop` installation: removes added files + empty
/// directories created under `game_root`, and restores any replaced files from
/// `backup_root`.
pub fn restore_mod_folder_drop(
    game_root: &Path,
    backup_root: &Path,
    receipt: &InstallReceipt,
    tx_root: &Path,
) -> AppResult<()> {
    let mut tx = FileTransaction::new(tx_root)?;
    let mut to_remove = Vec::new();

    for rec in &receipt.files {
        let target = resolve_case_insensitive(game_root, &rec.relative_path)?;
        match rec.action {
            FileAction::Added => to_remove.push(target),
            FileAction::Replaced => {
                let backup_file = resolve_safe_path(backup_root, &rec.relative_path)?;
                if !backup_file.is_file() {
                    return Err(AppError::NotFound {
                        resource: format!("backup file {}", backup_file.display()),
                    });
                }
                tx.apply_file_replace(&backup_file, &target)?;
            }
            FileAction::Patched => {}
        }
    }

    tx.commit()?;

    for path in to_remove {
        if path.is_file() {
            fs::remove_file(&path).map_err(|err| {
                AppError::io(format!("removing added mod file {}", path.display()), err)
            })?;
            cleanup_empty_parents(&path, game_root);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::{InstallStrategy, StoreKind};
    use tempfile::tempdir;

    #[test]
    fn mod_folder_drop_installs_and_cleans_up_on_restore() {
        let tmp = tempdir().expect("tempdir");
        let game_root = tmp.path().join("lies_of_p");
        let backup_root = tmp.path().join("backups/lies-of-p");
        let tx_root = tmp.path().join("tx");
        let staging = tmp.path().join("staging");

        fs::create_dir_all(game_root.join("LiesofP/Content/Paks")).expect("mkdir game");
        fs::write(
            game_root.join("LiesofP/Content/Paks/pakchunk0-Windows.pak"),
            b"VANILLA_BASE_PAK",
        )
        .expect("write vanilla pak");
        fs::create_dir_all(&staging).expect("mkdir staging");
        fs::write(staging.join("LiesOfP_Indo_P.pak"), b"PAK_PAYLOAD").expect("write staged");

        let recs = apply_mod_folder_drop(
            &game_root,
            "LiesofP/Content/Paks/~mods",
            &staging,
            &[PathBuf::from("LiesOfP_Indo_P.pak")],
            &backup_root,
            &tx_root,
            None,
        )
        .expect("drop install");

        let dropped = game_root.join("LiesofP/Content/Paks/~mods/LiesOfP_Indo_P.pak");
        assert_eq!(fs::read(&dropped).expect("read dropped"), b"PAK_PAYLOAD");
        assert_eq!(recs[0].action, FileAction::Added);
        assert_eq!(
            recs[0].relative_path,
            "LiesofP/Content/Paks/~mods/LiesOfP_Indo_P.pak"
        );

        let receipt = InstallReceipt {
            schema_version: 1,
            game_id: "lies-of-p".to_string(),
            mod_version: "1.0.0".to_string(),
            variant_id: None,
            strategy: InstallStrategy::ModFolderDrop,
            install_root: game_root.display().to_string(),
            store: StoreKind::Steam,
            store_build_id_at_install: None,
            installed_at: "2026-12-10T00:00:00Z".to_string(),
            backup_is_vanilla: true,
            backup_dir: Some(backup_root.display().to_string()),
            quarantined_items: Vec::new(),
            files: recs,
        };

        restore_mod_folder_drop(&game_root, &backup_root, &receipt, &tx_root)
            .expect("restore drop");
        assert!(!dropped.exists());
        assert!(
            !game_root.join("LiesofP/Content/Paks/~mods").exists(),
            "empty ~mods dir created by install should be cleaned up"
        );
        assert!(game_root.join("LiesofP/Content/Paks").is_dir());
    }
}
