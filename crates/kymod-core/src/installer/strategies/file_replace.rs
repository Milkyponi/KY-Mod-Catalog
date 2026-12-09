//! `file_replace` strategy: replaces game files in place using case-insensitive
//! resolution, selective first-time vanilla backup, and atomic transaction rollback.

use crate::core::error::{AppError, AppResult};
use crate::core::hash::sha256_file;
use crate::core::models::{FileAction, InstallReceipt, InstalledFileRecord};
use crate::core::path_resolver::{resolve_case_insensitive, resolve_safe_path};
use crate::installer::backup::backup_file_if_needed;
use crate::installer::tx::FileTransaction;
use std::fs;
use std::path::{Path, PathBuf};

/// Installs `staged_rel_files` from `staging_dir` into `game_root` using
/// selective backup into `backup_root` and atomic `FileTransaction`.
pub fn apply_file_replace(
    game_root: &Path,
    staging_dir: &Path,
    staged_rel_files: &[PathBuf],
    backup_root: &Path,
    tx_root: &Path,
    existing_receipt: Option<&InstallReceipt>,
) -> AppResult<Vec<InstalledFileRecord>> {
    let mut tx = FileTransaction::new(tx_root)?;
    let mut records = Vec::with_capacity(staged_rel_files.len());

    for rel in staged_rel_files {
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        let staged_src = resolve_safe_path(staging_dir, &rel_str)?;
        let target = resolve_case_insensitive(game_root, &rel_str)?;

        let installed_sha256 = sha256_file(&staged_src)?;

        // Preserve original_sha256 from existing receipt across upgrades!
        let prev_record = existing_receipt.and_then(|r| {
            r.files
                .iter()
                .find(|f| f.relative_path.eq_ignore_ascii_case(&rel_str))
        });

        let (action, original_sha256) = if target.is_file() {
            let backed_path = backup_file_if_needed(&target, backup_root, Path::new(&rel_str))?;
            let orig_hash = prev_record
                .and_then(|r| r.original_sha256.clone())
                .unwrap_or(sha256_file(&backed_path)?);
            tx.apply_file_replace(&staged_src, &target)?;
            (FileAction::Replaced, Some(orig_hash))
        } else {
            tx.apply_file_add(&staged_src, &target)?;
            (FileAction::Added, None)
        };

        records.push(InstalledFileRecord {
            relative_path: rel_str,
            action,
            original_sha256,
            installed_sha256,
        });
    }

    tx.commit()?;
    records.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
    Ok(records)
}

/// Restores files recorded in `receipt` from `backup_root` back into `game_root`
/// (and deletes any `Added` files) inside an atomic transaction.
pub fn restore_file_replace(
    game_root: &Path,
    backup_root: &Path,
    receipt: &InstallReceipt,
    tx_root: &Path,
) -> AppResult<()> {
    let mut tx = FileTransaction::new(tx_root)?;
    let mut added_to_remove = Vec::new();

    for rec in &receipt.files {
        let target = resolve_case_insensitive(game_root, &rec.relative_path)?;
        match rec.action {
            FileAction::Replaced => {
                let backup_file = resolve_safe_path(backup_root, &rec.relative_path)?;
                if !backup_file.is_file() {
                    return Err(AppError::NotFound {
                        resource: format!("backup file {}", backup_file.display()),
                    });
                }
                tx.apply_file_replace(&backup_file, &target)?;
            }
            FileAction::Added => {
                added_to_remove.push(target);
            }
            FileAction::Patched => {}
        }
    }

    tx.commit()?;

    for path in added_to_remove {
        if path.is_file() {
            let _ = fs::remove_file(&path);
            cleanup_empty_parents(&path, game_root);
        }
    }

    Ok(())
}

pub(crate) fn cleanup_empty_parents(file_path: &Path, stop_root: &Path) {
    let mut cur = file_path.parent();
    while let Some(dir) = cur {
        if dir == stop_root || !dir.starts_with(stop_root) {
            break;
        }
        if fs::remove_dir(dir).is_err() {
            break;
        }
        cur = dir.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::{InstallStrategy, StoreKind};
    use tempfile::tempdir;

    #[test]
    fn install_upgrade_preserves_vanilla_backup_and_restores_exact_bytes() {
        let tmp = tempdir().expect("tempdir");
        let game_root = tmp.path().join("game");
        let backup_root = tmp.path().join("backups/hades");
        let tx_root = tmp.path().join("tx");
        let stage_v1 = tmp.path().join("stage_v1");
        let stage_v2 = tmp.path().join("stage_v2");

        // Original vanilla file (mixed case on disk to test case-insensitive match!)
        let vanilla_path = game_root.join("Content/Text/EN/HelpText.sjson");
        fs::create_dir_all(vanilla_path.parent().expect("parent")).expect("mkdir game");
        fs::write(&vanilla_path, b"VANILLA_HELP_TEXT").expect("write vanilla");

        // Stage v1.0
        let rel = PathBuf::from("content/text/en/helptext.sjson");
        fs::create_dir_all(stage_v1.join("content/text/en")).expect("mkdir v1");
        fs::write(stage_v1.join(&rel), b"MOD_V1_INDO").expect("write v1");

        let recs_v1 = apply_file_replace(
            &game_root,
            &stage_v1,
            std::slice::from_ref(&rel),
            &backup_root,
            &tx_root,
            None,
        )
        .expect("install v1");

        assert_eq!(fs::read(&vanilla_path).expect("read v1"), b"MOD_V1_INDO");
        assert_eq!(recs_v1.len(), 1);
        assert_eq!(recs_v1[0].action, FileAction::Replaced);

        let receipt_v1 = InstallReceipt {
            schema_version: 1,
            game_id: "hades".to_string(),
            mod_version: "1.0.0".to_string(),
            variant_id: None,
            strategy: InstallStrategy::FileReplace,
            install_root: game_root.display().to_string(),
            store: StoreKind::Steam,
            store_build_id_at_install: None,
            installed_at: "2026-12-10T00:00:00Z".to_string(),
            backup_is_vanilla: true,
            backup_dir: Some(backup_root.display().to_string()),
            quarantined_items: Vec::new(),
            files: recs_v1,
        };

        // Upgrade to v1.1 -> backup MUST remain VANILLA_HELP_TEXT!
        fs::create_dir_all(stage_v2.join("content/text/en")).expect("mkdir v2");
        fs::write(stage_v2.join(&rel), b"MOD_V1_1_INDO").expect("write v2");

        let recs_v2 = apply_file_replace(
            &game_root,
            &stage_v2,
            std::slice::from_ref(&rel),
            &backup_root,
            &tx_root,
            Some(&receipt_v1),
        )
        .expect("upgrade v1.1");

        assert_eq!(fs::read(&vanilla_path).expect("read v2"), b"MOD_V1_1_INDO");
        assert_eq!(
            fs::read(backup_root.join(&rel)).expect("read backup"),
            b"VANILLA_HELP_TEXT"
        );

        let receipt_v2 = InstallReceipt {
            mod_version: "1.1.0".to_string(),
            files: recs_v2,
            ..receipt_v1
        };

        // Restore vanilla -> exact original bytes!
        restore_file_replace(&game_root, &backup_root, &receipt_v2, &tx_root).expect("restore");
        assert_eq!(
            fs::read(&vanilla_path).expect("read restored"),
            b"VANILLA_HELP_TEXT"
        );
    }
}
