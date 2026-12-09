//! `user_appdata_drop` strategy: installs localization files into the user's
//! Roaming AppData directory (Windows `%APPDATA%\<subdir>` or Linux Wine/Proton/
//! Faugus prefix `drive_c/users/<user>/AppData/Roaming/<subdir>`).

use crate::core::config::Platform;
use crate::core::error::{AppError, AppResult};
use crate::core::models::{InstallReceipt, InstalledFileRecord};
use crate::installer::strategies::mod_folder_drop::{
    apply_mod_folder_drop, restore_mod_folder_drop,
};
use crate::scanner::proton::resolve_appdata_roaming;
use std::fs;
use std::path::{Path, PathBuf};

/// Resolves the target AppData directory for `user_appdata_drop`.
pub fn resolve_appdata_target(
    platform: Platform,
    proton_prefix: Option<&Path>,
    windows_appdata_env: Option<&str>,
    appdata_subdir: Option<&str>,
) -> AppResult<PathBuf> {
    let subdir = appdata_subdir
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Validation {
            field: "appdataSubdir".to_string(),
            reason: "user_appdata_drop strategy requires non-empty appdataSubdir".to_string(),
        })?;

    resolve_appdata_roaming(platform, proton_prefix, windows_appdata_env, subdir)
}

/// Installs `staged_rel_files` into the resolved AppData target directory,
/// creating it if missing.
pub fn apply_user_appdata_drop(
    target_dir: &Path,
    staging_dir: &Path,
    staged_rel_files: &[PathBuf],
    backup_root: &Path,
    tx_root: &Path,
    existing_receipt: Option<&InstallReceipt>,
) -> AppResult<Vec<InstalledFileRecord>> {
    fs::create_dir_all(target_dir).map_err(|err| {
        AppError::io(
            format!("creating AppData target dir {}", target_dir.display()),
            err,
        )
    })?;

    apply_mod_folder_drop(
        target_dir,
        "",
        staging_dir,
        staged_rel_files,
        backup_root,
        tx_root,
        existing_receipt,
    )
}

/// Restores a `user_appdata_drop` installation from `target_dir`.
pub fn restore_user_appdata_drop(
    target_dir: &Path,
    backup_root: &Path,
    receipt: &InstallReceipt,
    tx_root: &Path,
) -> AppResult<()> {
    restore_mod_folder_drop(target_dir, backup_root, receipt, tx_root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::{FileAction, InstallStrategy, StoreKind};
    use tempfile::tempdir;

    #[test]
    fn installs_and_restores_into_mock_linux_faugus_proton_prefix() {
        let tmp = tempdir().expect("tempdir");
        let prefix = tmp.path().join("faugus_balatro");
        fs::create_dir_all(prefix.join("drive_c/users/milkyponi/AppData/Roaming/Balatro"))
            .expect("mkdir prefix");

        let staging = tmp.path().join("staging");
        let backup_root = tmp.path().join("backups/balatro");
        let tx_root = tmp.path().join("tx");
        fs::create_dir_all(&staging).expect("mkdir staging");
        fs::write(staging.join("id.lua"), b"return { lang = 'id' }").expect("write id.lua");

        let target_dir = resolve_appdata_target(
            Platform::Linux,
            Some(&prefix),
            None,
            Some("Balatro/localization"),
        )
        .expect("resolve appdata target");

        assert_eq!(
            target_dir,
            prefix.join("drive_c/users/milkyponi/AppData/Roaming/Balatro/localization")
        );

        let recs = apply_user_appdata_drop(
            &target_dir,
            &staging,
            &[PathBuf::from("id.lua")],
            &backup_root,
            &tx_root,
            None,
        )
        .expect("install appdata drop");

        let installed = target_dir.join("id.lua");
        assert_eq!(
            fs::read(&installed).expect("read id.lua"),
            b"return { lang = 'id' }"
        );
        assert_eq!(recs[0].action, FileAction::Added);

        let receipt = InstallReceipt {
            schema_version: 1,
            game_id: "balatro".to_string(),
            mod_version: "1.0.0".to_string(),
            variant_id: None,
            strategy: InstallStrategy::UserAppdataDrop,
            install_root: target_dir.display().to_string(),
            store: StoreKind::Faugus,
            store_build_id_at_install: None,
            installed_at: "2026-12-10T00:00:00Z".to_string(),
            backup_is_vanilla: true,
            backup_dir: Some(backup_root.display().to_string()),
            quarantined_items: Vec::new(),
            files: recs,
        };

        restore_user_appdata_drop(&target_dir, &backup_root, &receipt, &tx_root)
            .expect("restore appdata drop");
        assert!(!installed.exists());
    }
}
