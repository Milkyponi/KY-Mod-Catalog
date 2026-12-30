//! Transactional mod installer orchestrator.
//!
//! Connects Preflight -> Safe Archive Extraction -> Smart Pre-Install Inspector
//! -> Decision Gate -> Selective Backup / Quarantine -> Strategy Apply -> Atomic
//! `InstallReceipt` commit, plus Restore Guarded uninstall/restore.

pub mod archive;
pub mod backup;
pub mod inspector;
pub mod preflight;
pub mod strategies;
pub mod tx;

use crate::core::config::{AppPaths, Platform};
use crate::core::error::{AppError, AppResult};
use crate::core::models::{
    resolve_target_wad_rel, CatalogGame, ConflictSeverity, InstallReceipt, InstallStrategy,
    InspectionReport, InspectionStatus, StoreKind,
};
use crate::core::path_resolver::{resolve_case_insensitive, resolve_safe_path};
use crate::installer::archive::{extract_archive_safely, ExtractSpec};
use crate::installer::backup::{
    check_restore_guard, delete_receipt, load_receipt, quarantine_conflict_paths, save_receipt,
};
use crate::installer::inspector::inspect_target;
use crate::installer::preflight::{
    run_preflight, DiskSpaceChecker, PreflightRequest, ProcessChecker,
};
use crate::installer::strategies::agar_wad::{patch_agar_wad, restore_agar_wad};
use crate::installer::strategies::file_replace::{apply_file_replace, restore_file_replace};
use crate::installer::strategies::heaps_pak::{
    patch_heaps_pak, restore_heaps_pak, HEAPS_PAK_BACKUP_FILENAME,
};
use crate::installer::strategies::mod_folder_drop::{
    apply_mod_folder_drop, restore_mod_folder_drop,
};
use crate::installer::strategies::rgg_parc::{patch_rgg_parc, restore_rgg_parc};
use crate::installer::strategies::user_appdata_drop::{
    apply_user_appdata_drop, resolve_appdata_target, restore_user_appdata_drop,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static STAGING_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Decision gate policy supplied by the caller/UI after viewing `InspectionReport`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallDecision {
    /// Proceed only when inspection status is `Safe` or `CleanUpgrade`.
    AllowSafeOnly,
    /// Proceed on `Safe`, `CleanUpgrade`, or `WarnModified`.
    ProceedWithWarning,
    /// Quarantine all matched warning-tier conflicting third-party mods and proceed.
    /// Still refuses `BlockedIncompatible`.
    QuarantineConflictsAndProceed,
}

/// Runtime environment & injectable checkers for install/restore operations.
pub struct InstallContext<'a> {
    pub paths: &'a AppPaths,
    pub platform: Platform,
    pub proton_prefix: Option<&'a Path>,
    pub windows_appdata_env: Option<&'a str>,
    pub process_checker: &'a dyn ProcessChecker,
    pub disk_checker: &'a dyn DiskSpaceChecker,
}

/// Options for `install_mod_from_archive`.
#[derive(Debug, Clone)]
pub struct InstallOptions {
    pub game_root: PathBuf,
    pub store: StoreKind,
    pub store_build_id: Option<String>,
    pub variant_id: Option<String>,
    pub decision: InstallDecision,
    pub timestamp: String,
}

/// Options for `restore_mod`.
#[derive(Debug, Clone)]
pub struct RestoreOptions {
    pub game_root: PathBuf,
    pub current_store_build_id: Option<String>,
    pub force_restore: bool,
    pub clear_receipt_only: bool,
}

/// Combined outcome returned by `install_mod_from_archive`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
    pub inspection: InspectionReport,
    pub receipt: InstallReceipt,
}

/// RAII temporary staging directory inside `<cache_dir>/staging/` that always
/// removes itself on drop.
struct TempStagingDir {
    path: PathBuf,
}

impl TempStagingDir {
    fn new(cache_dir: &Path, label: &str) -> AppResult<Self> {
        let seq = STAGING_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = cache_dir
            .join("staging")
            .join(format!("{label}_{}_{seq}", std::process::id()));
        fs::create_dir_all(&path).map_err(|err| {
            AppError::io(format!("creating staging dir {}", path.display()), err)
        })?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempStagingDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Resolves the selected variant ID and archive subdirectory for `game`.
pub fn resolve_variant_subdir(
    game: &CatalogGame,
    requested_variant_id: Option<&str>,
) -> AppResult<(Option<String>, Option<String>)> {
    if game.mod_spec.variants.is_empty() {
        return Ok((None, None));
    }

    if let Some(req_id) = requested_variant_id {
        let variant = game
            .mod_spec
            .variants
            .iter()
            .find(|v| v.id.eq_ignore_ascii_case(req_id))
            .ok_or_else(|| AppError::Validation {
                field: "variantId".to_string(),
                reason: format!("unknown variant '{req_id}' for game '{}'", game.id),
            })?;
        let subdir = if variant.archive_subdir.trim().is_empty() {
            None
        } else {
            Some(variant.archive_subdir.clone())
        };
        return Ok((Some(variant.id.clone()), subdir));
    }

    if let Some(default_var) = game.mod_spec.variants.iter().find(|v| v.is_default) {
        let subdir = if default_var.archive_subdir.trim().is_empty() {
            None
        } else {
            Some(default_var.archive_subdir.clone())
        };
        return Ok((Some(default_var.id.clone()), subdir));
    }

    let first = &game.mod_spec.variants[0];
    let subdir = if first.archive_subdir.trim().is_empty() {
        None
    } else {
        Some(first.archive_subdir.clone())
    };
    Ok((Some(first.id.clone()), subdir))
}

/// Extracts `archive_path` into a temporary staging directory and runs the Smart
/// Pre-Install Inspector without modifying the game directory.
pub fn inspect_mod_archive(
    game: &CatalogGame,
    archive_path: &Path,
    ctx: &InstallContext<'_>,
    game_root: &Path,
    variant_id: Option<&str>,
) -> AppResult<InspectionReport> {
    let (_, variant_subdir) = resolve_variant_subdir(game, variant_id)?;
    let staging = TempStagingDir::new(&ctx.paths.cache_dir, &format!("inspect_{}", game.id))?;
    let spec = ExtractSpec {
        strip_prefix: game.mod_spec.strip_prefix.clone(),
        variant_subdir,
        exclude_files: game.mod_spec.exclude_files.clone(),
    };

    let staged_files = extract_archive_safely(archive_path, staging.path(), &spec)?;
    let existing_receipt = load_receipt(ctx.paths, &game.id)?;
    let inspect_root = resolve_inspection_root(game, ctx, game_root)?;

    inspect_target(game, &inspect_root, &staged_files, existing_receipt.as_ref())
}

/// Executes the full transactional 6-stage installation pipeline from a verified
/// local archive.
pub fn install_mod_from_archive(
    game: &CatalogGame,
    archive_path: &Path,
    ctx: &InstallContext<'_>,
    opts: &InstallOptions,
) -> AppResult<InstallOutcome> {
    let backup_dir = ctx.paths.backups_dir().join(&game.id);
    let required_bytes = if game.mod_spec.strategy == InstallStrategy::AgarWadPatch {
        const HEADROOM_50_MIB: u64 = 50 * 1024 * 1024;
        let wad_size = resolve_target_wad_rel(game)
            .and_then(|rel| resolve_case_insensitive(&opts.game_root, &rel).ok())
            .and_then(|p| fs::metadata(p).ok())
            .map(|m| m.len())
            .unwrap_or(0);
        wad_size
            .saturating_add(game.mod_spec.archive_size_bytes.saturating_mul(2))
            .saturating_add(HEADROOM_50_MIB)
    } else if game.mod_spec.strategy == InstallStrategy::RggParcPatch {
        // Streaming repack creates one temporary .par at a time (largest ~450 MiB for hact.par)
        // plus compact deflated vanilla delta backup.
        const PARC_HEADROOM_512_MIB: u64 = 512 * 1024 * 1024;
        game.mod_spec
            .archive_size_bytes
            .saturating_mul(4)
            .saturating_add(PARC_HEADROOM_512_MIB)
    } else {
        game.mod_spec.archive_size_bytes.saturating_mul(2)
    };

    // 1. Preflight safety checks
    let preflight_req = PreflightRequest {
        game_root: opts.game_root.clone(),
        backup_dir: backup_dir.clone(),
        process_names: game.fingerprints.process_names.clone(),
        required_bytes,
    };
    run_preflight(&preflight_req, ctx.process_checker, ctx.disk_checker)?;

    // 2. Safe ZIP extraction to isolated staging dir
    let (resolved_variant_id, variant_subdir) =
        resolve_variant_subdir(game, opts.variant_id.as_deref())?;
    let staging = TempStagingDir::new(&ctx.paths.cache_dir, &format!("install_{}", game.id))?;
    let spec = ExtractSpec {
        strip_prefix: game.mod_spec.strip_prefix.clone(),
        variant_subdir,
        exclude_files: game.mod_spec.exclude_files.clone(),
    };
    let staged_files = extract_archive_safely(archive_path, staging.path(), &spec)?;

    // 3. Smart Pre-Install Inspection
    let existing_receipt = load_receipt(ctx.paths, &game.id)?;
    let inspect_root = resolve_inspection_root(game, ctx, &opts.game_root)?;
    let inspection = inspect_target(game, &inspect_root, &staged_files, existing_receipt.as_ref())?;

    // 4. Enforce User Decision Gate at the core level
    enforce_decision_gate(&inspection, opts.decision)?;

    // 5. Quarantine third-party conflicts if approved
    let mut quarantined_items = existing_receipt
        .as_ref()
        .map(|r| r.quarantined_items.clone())
        .unwrap_or_default();

    if inspection.status == InspectionStatus::ConflictResolvable
        && opts.decision == InstallDecision::QuarantineConflictsAndProceed
    {
        let warn_paths: Vec<String> = inspection
            .conflicts
            .iter()
            .filter(|c| c.severity == ConflictSeverity::Warn)
            .map(|c| c.matched_path.clone())
            .collect();
        let ts_slug = sanitize_timestamp_slug(&opts.timestamp);
        let quarantine_root = ctx.paths.quarantine_dir().join(&game.id).join(ts_slug);
        let moved = quarantine_conflict_paths(&opts.game_root, &warn_paths, &quarantine_root)?;
        quarantined_items.extend(moved);
        quarantined_items.sort();
        quarantined_items.dedup();
    }

    // 6. Strategy Apply (with backup + atomic transaction rollback)
    let tx_root = ctx.paths.cache_dir.join("tx");
    let (effective_root, installed_records) = match game.mod_spec.strategy {
        InstallStrategy::FileReplace => {
            let recs = apply_file_replace(
                &opts.game_root,
                staging.path(),
                &staged_files,
                &backup_dir,
                &tx_root,
                existing_receipt.as_ref(),
            )?;
            (opts.game_root.clone(), recs)
        }
        InstallStrategy::ModFolderDrop => {
            let recs = apply_mod_folder_drop(
                &opts.game_root,
                &game.mod_spec.target_subdir,
                staging.path(),
                &staged_files,
                &backup_dir,
                &tx_root,
                existing_receipt.as_ref(),
            )?;
            (opts.game_root.clone(), recs)
        }
        InstallStrategy::UserAppdataDrop => {
            let target_dir = resolve_appdata_target(
                ctx.platform,
                ctx.proton_prefix,
                ctx.windows_appdata_env,
                game.mod_spec.appdata_subdir.as_deref(),
            )?;
            let recs = apply_user_appdata_drop(
                &target_dir,
                staging.path(),
                &staged_files,
                &backup_dir,
                &tx_root,
                existing_receipt.as_ref(),
            )?;
            (target_dir, recs)
        }
        InstallStrategy::HeapsPakPatch => {
            let pak_path = resolve_case_insensitive(&opts.game_root, "res.pak")?;
            let patch_pairs = resolve_pak_patch_pairs(
                staging.path(),
                &staged_files,
                &game.mod_spec.patch_entries,
            )?;
            let backup_meta_path = backup_dir.join(HEAPS_PAK_BACKUP_FILENAME);
            let recs = patch_heaps_pak(&game.id, &pak_path, &patch_pairs, &backup_meta_path)?;
            (opts.game_root.clone(), recs)
        }
        InstallStrategy::AgarWadPatch => {
            let wad_rel = resolve_target_wad_rel(game).ok_or_else(|| AppError::Validation {
                field: "targetWad".to_string(),
                reason: format!("no target .wad configured for game '{}'", game.id),
            })?;
            let wad_path = resolve_case_insensitive(&opts.game_root, &wad_rel)?;

            // Verify exact disk space against live WAD size + actual staged size + 50 MiB.
            const HEADROOM_50_MIB: u64 = 50 * 1024 * 1024;
            let wad_size = fs::metadata(&wad_path)
                .map_err(|err| AppError::io(format!("stat WAD {}", wad_path.display()), err))?
                .len();
            let mut staged_size = 0u64;
            for rel in &staged_files {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                let staged_file = resolve_safe_path(staging.path(), &rel_str)?;
                if let Ok(meta) = fs::metadata(&staged_file) {
                    staged_size = staged_size.saturating_add(meta.len());
                }
            }
            let exact_required = wad_size
                .saturating_add(staged_size)
                .saturating_add(HEADROOM_50_MIB);
            if let Some(avail) = ctx.disk_checker.available_bytes(&opts.game_root) {
                if avail < exact_required {
                    return Err(AppError::InsufficientDiskSpace {
                        path: opts.game_root.display().to_string(),
                        required_bytes: exact_required,
                        available_bytes: avail,
                    });
                }
            }

            let recs = patch_agar_wad(
                &game.id,
                &wad_rel,
                &wad_path,
                staging.path(),
                &staged_files,
                &backup_dir,
            )?;
            (opts.game_root.clone(), recs)
        }
        InstallStrategy::RggParcPatch => {
            let recs = patch_rgg_parc(
                &game.id,
                &opts.game_root,
                staging.path(),
                &staged_files,
                &backup_dir,
            )?;
            (opts.game_root.clone(), recs)
        }
    };

    let backup_is_vanilla = existing_receipt
        .as_ref()
        .map(|r| r.backup_is_vanilla)
        .unwrap_or(inspection.status != InspectionStatus::WarnModified);

    let receipt = InstallReceipt {
        schema_version: 1,
        game_id: game.id.clone(),
        mod_version: game.mod_spec.version.clone(),
        variant_id: resolved_variant_id,
        strategy: game.mod_spec.strategy,
        install_root: effective_root.display().to_string(),
        store: opts.store,
        store_build_id_at_install: opts.store_build_id.clone(),
        installed_at: opts.timestamp.clone(),
        backup_is_vanilla,
        backup_dir: Some(backup_dir.display().to_string()),
        quarantined_items,
        files: installed_records,
    };

    // 7. Atomic Receipt Commit
    save_receipt(ctx.paths, &receipt)?;

    Ok(InstallOutcome {
        inspection,
        receipt,
    })
}

/// Restores a previously installed mod back to vanilla using the Restore Guard
/// to prevent overwriting newer game files after a store update.
pub fn restore_mod(
    game: &CatalogGame,
    ctx: &InstallContext<'_>,
    opts: &RestoreOptions,
) -> AppResult<()> {
    let receipt = load_receipt(ctx.paths, &game.id)?.ok_or_else(|| AppError::NotFound {
        resource: format!("install receipt for '{}'", game.id),
    })?;

    if opts.clear_receipt_only {
        delete_receipt(ctx.paths, &game.id)?;
        return Ok(());
    }

    // Check running game process before touching files.
    if !game.fingerprints.process_names.is_empty() {
        if let Some(process) = ctx
            .process_checker
            .find_running_process(&game.fingerprints.process_names)
        {
            return Err(AppError::GameRunning { process });
        }
    }

    let backup_root = receipt
        .backup_dir
        .as_deref()
        .map(PathBuf::from)
        .unwrap_or_else(|| ctx.paths.backups_dir().join(&game.id));

    let target_root = match receipt.strategy {
        InstallStrategy::UserAppdataDrop => {
            if !receipt.install_root.trim().is_empty() {
                PathBuf::from(&receipt.install_root)
            } else {
                resolve_appdata_target(
                    ctx.platform,
                    ctx.proton_prefix,
                    ctx.windows_appdata_env,
                    game.mod_spec.appdata_subdir.as_deref(),
                )?
            }
        }
        _ => opts.game_root.clone(),
    };

    if !opts.force_restore {
        check_restore_guard(
            &receipt,
            opts.current_store_build_id.as_deref(),
            &opts.game_root,
            &target_root,
        )?;
    }

    let tx_root = ctx.paths.cache_dir.join("tx");
    match receipt.strategy {
        InstallStrategy::FileReplace => {
            restore_file_replace(&opts.game_root, &backup_root, &receipt, &tx_root)?;
        }
        InstallStrategy::ModFolderDrop => {
            restore_mod_folder_drop(&opts.game_root, &backup_root, &receipt, &tx_root)?;
        }
        InstallStrategy::UserAppdataDrop => {
            restore_user_appdata_drop(&target_root, &backup_root, &receipt, &tx_root)?;
        }
        InstallStrategy::HeapsPakPatch => {
            let pak_path = resolve_case_insensitive(&opts.game_root, "res.pak")?;
            let backup_meta_path = backup_root.join(HEAPS_PAK_BACKUP_FILENAME);
            restore_heaps_pak(&pak_path, &backup_meta_path, opts.force_restore)?;
        }
        InstallStrategy::AgarWadPatch => {
            let wad_rel = resolve_target_wad_rel(game)
                .or_else(|| receipt.files.first().map(|f| f.relative_path.clone()))
                .ok_or_else(|| AppError::Validation {
                    field: "targetWad".to_string(),
                    reason: format!("no target .wad configured for game '{}'", game.id),
                })?;
            let wad_path = resolve_case_insensitive(&opts.game_root, &wad_rel)?;
            restore_agar_wad(&wad_path, &backup_root, opts.force_restore)?;
        }
        InstallStrategy::RggParcPatch => {
            restore_rgg_parc(&opts.game_root, &backup_root, opts.force_restore)?;
        }
    }

    delete_receipt(ctx.paths, &game.id)?;
    Ok(())
}

fn resolve_inspection_root(
    game: &CatalogGame,
    ctx: &InstallContext<'_>,
    game_root: &Path,
) -> AppResult<PathBuf> {
    if game.mod_spec.strategy == InstallStrategy::UserAppdataDrop {
        if let Ok(appdata_dir) = resolve_appdata_target(
            ctx.platform,
            ctx.proton_prefix,
            ctx.windows_appdata_env,
            game.mod_spec.appdata_subdir.as_deref(),
        ) {
            if appdata_dir.is_dir() {
                return Ok(appdata_dir);
            }
        }
    }
    Ok(game_root.to_path_buf())
}

fn enforce_decision_gate(report: &InspectionReport, decision: InstallDecision) -> AppResult<()> {
    match report.status {
        InspectionStatus::Safe | InspectionStatus::CleanUpgrade => Ok(()),
        InspectionStatus::WarnModified => match decision {
            InstallDecision::ProceedWithWarning
            | InstallDecision::QuarantineConflictsAndProceed => Ok(()),
            InstallDecision::AllowSafeOnly => Err(AppError::InstallBlocked {
                reason: report.summary.clone(),
            }),
        },
        InspectionStatus::ConflictResolvable => match decision {
            InstallDecision::QuarantineConflictsAndProceed => Ok(()),
            InstallDecision::AllowSafeOnly | InstallDecision::ProceedWithWarning => {
                Err(AppError::InstallBlocked {
                    reason: report.summary.clone(),
                })
            }
        },
        InspectionStatus::BlockedIncompatible => Err(AppError::InstallBlocked {
            reason: report.summary.clone(),
        }),
    }
}

fn resolve_pak_patch_pairs(
    staging_dir: &Path,
    staged_rel_files: &[PathBuf],
    patch_entries: &[String],
) -> AppResult<Vec<(String, PathBuf)>> {
    let mut pairs = Vec::with_capacity(patch_entries.len());

    for entry in patch_entries {
        let entry_norm = entry.trim().replace('\\', "/");
        let entry_base = entry_norm.rsplit('/').next().unwrap_or(&entry_norm);

        let matched = staged_rel_files
            .iter()
            .find(|rel| {
                rel.to_string_lossy()
                    .replace('\\', "/")
                    .eq_ignore_ascii_case(&entry_norm)
            })
            .or_else(|| {
                staged_rel_files.iter().find(|rel| {
                    rel.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|base| base.eq_ignore_ascii_case(entry_base))
                })
            })
            .ok_or_else(|| AppError::ArchiveInvalid {
                path: staging_dir.display().to_string(),
                reason: format!("required PAK patch file '{entry_norm}' missing from archive"),
            })?;

        let rel_str = matched.to_string_lossy().replace('\\', "/");
        let full_path = resolve_safe_path(staging_dir, &rel_str)?;
        pairs.push((entry_norm, full_path));
    }

    Ok(pairs)
}

fn sanitize_timestamp_slug(ts: &str) -> String {
    let slug: String = ts
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if slug.is_empty() {
        "quarantine".to_string()
    } else {
        slug
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::hash::sha256_bytes;
    use crate::core::models::{
        ConflictRule, GameFingerprints, ModCoverage, ModSpec, PlatformHints, StoreIds,
    };
    use std::collections::BTreeMap;
    use std::fs::File;
    use std::io::Write;
    use tempfile::tempdir;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    struct AlwaysClearProcess;
    impl ProcessChecker for AlwaysClearProcess {
        fn find_running_process(&self, _process_names: &[String]) -> Option<String> {
            None
        }
    }

    struct PlentyDisk;
    impl DiskSpaceChecker for PlentyDisk {
        fn available_bytes(&self, _dir: &Path) -> Option<u64> {
            Some(100_000_000_000)
        }
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let f = File::create(path).expect("create zip");
        let mut w = ZipWriter::new(f);
        for (name, data) in entries {
            w.start_file(*name, SimpleFileOptions::default())
                .expect("start file");
            w.write_all(data).expect("write");
        }
        w.finish().expect("finish");
    }

    fn witcher3_catalog_game(vanilla_bytes: &[u8]) -> CatalogGame {
        CatalogGame {
            id: "witcher-3".to_string(),
            title: "The Witcher 3".to_string(),
            developer: "CDPR".to_string(),
            cover_image: "https://example.com/w3.webp".to_string(),
            tags: Vec::new(),
            store_ids: StoreIds {
                steam: Some("292030".to_string()),
                ..StoreIds::default()
            },
            fingerprints: GameFingerprints {
                required_files: vec!["content/content0/en.w3strings".to_string()],
                process_names: vec!["witcher3.exe".to_string()],
            },
            mod_spec: ModSpec {
                version: "1.0.0".to_string(),
                released_at: "2026-12-10".to_string(),
                author: "Milky Brain".to_string(),
                coverage: ModCoverage {
                    percent: 100,
                    dialogue_lang: "Bahasa Indonesia".to_string(),
                    ui_lang: "English".to_string(),
                    summary: "100%".to_string(),
                },
                strategy: InstallStrategy::FileReplace,
                download_url: "https://github.com/Milkyponi/W3Indo/releases/download/v1/w3.zip"
                    .to_string(),
                archive_size_bytes: 1024,
                archive_sha256: "0".repeat(64),
                strip_prefix: "W3Indo/".to_string(),
                target_subdir: String::new(),
                exclude_files: vec!["PANDUAN.txt".to_string()],
                appdata_subdir: None,
                patch_entries: Vec::new(),
                target_wad: None,
                variants: Vec::new(),
                known_vanilla_hashes: BTreeMap::from([(
                    "content/content0/en.w3strings".to_string(),
                    vec![sha256_bytes(vanilla_bytes)],
                )]),
                previous_mod_hashes: BTreeMap::new(),
                conflict_rules: vec![ConflictRule {
                    rule_type: "glob_exists".to_string(),
                    pattern: "mods/*/content/en.w3strings".to_string(),
                    severity: ConflictSeverity::Warn,
                    message: "Detected conflicting third-party Witcher 3 language mod".to_string(),
                }],
                platform_hints: PlatformHints::default(),
                steam_workshop_url: None,
                changelog: Vec::new(),
            },
        }
    }

    #[test]
    fn end_to_end_witcher3_quarantine_install_and_restore_guard() {
        let tmp = tempdir().expect("tempdir");
        let paths = AppPaths {
            config_dir: tmp.path().join("config"),
            data_dir: tmp.path().join("data"),
            cache_dir: tmp.path().join("cache"),
        };
        paths.ensure_dirs().expect("ensure dirs");

        let game_root = tmp.path().join("Witcher3");
        let vanilla_file = game_root.join("content/content0/en.w3strings");
        let shadow_mod = game_root.join("mods/modIndoLama/content/en.w3strings");
        fs::create_dir_all(vanilla_file.parent().expect("parent")).expect("mkdir vanilla");
        fs::create_dir_all(shadow_mod.parent().expect("parent")).expect("mkdir shadow");
        fs::write(&vanilla_file, b"VANILLA_W3_STRINGS").expect("write vanilla");
        fs::write(&shadow_mod, b"OLD_THIRD_PARTY_INDO_MOD").expect("write shadow");

        let zip_path = tmp.path().join("w3_mod.zip");
        make_zip(
            &zip_path,
            &[
                ("W3Indo/content/content0/en.w3strings", b"KY_W3_INDO_V1"),
                ("W3Indo/PANDUAN.txt", b"ignored"),
            ],
        );

        let game = witcher3_catalog_game(b"VANILLA_W3_STRINGS");
        let ctx = InstallContext {
            paths: &paths,
            platform: Platform::Linux,
            proton_prefix: None,
            windows_appdata_env: None,
            process_checker: &AlwaysClearProcess,
            disk_checker: &PlentyDisk,
        };

        // 1. AllowSafeOnly must block due to shadow mod conflict
        let blocked = install_mod_from_archive(
            &game,
            &zip_path,
            &ctx,
            &InstallOptions {
                game_root: game_root.clone(),
                store: StoreKind::Steam,
                store_build_id: Some("50001".to_string()),
                variant_id: None,
                decision: InstallDecision::AllowSafeOnly,
                timestamp: "2026-12-10T10:00:00Z".to_string(),
            },
        )
        .expect_err("AllowSafeOnly must block ConflictResolvable");
        assert_eq!(blocked.code(), "INSTALL_BLOCKED");
        assert!(shadow_mod.is_file(), "shadow mod untouched when blocked");

        // 2. QuarantineConflictsAndProceed moves modIndoLama into quarantine and installs cleanly!
        let outcome = install_mod_from_archive(
            &game,
            &zip_path,
            &ctx,
            &InstallOptions {
                game_root: game_root.clone(),
                store: StoreKind::Steam,
                store_build_id: Some("50001".to_string()),
                variant_id: None,
                decision: InstallDecision::QuarantineConflictsAndProceed,
                timestamp: "2026-12-10T10:00:00Z".to_string(),
            },
        )
        .expect("quarantine + install");

        assert_eq!(
            outcome.inspection.status,
            InspectionStatus::ConflictResolvable
        );
        assert_eq!(
            outcome.receipt.quarantined_items,
            vec!["mods/modIndoLama/content/en.w3strings"]
        );
        assert!(!shadow_mod.exists(), "shadow mod removed from active game dir");

        let quarantined_file = paths
            .quarantine_dir()
            .join("witcher-3/2026-12-10T10_00_00Z/mods/modIndoLama/content/en.w3strings");
        assert_eq!(
            fs::read(&quarantined_file).expect("read quarantined"),
            b"OLD_THIRD_PARTY_INDO_MOD"
        );
        assert_eq!(
            fs::read(&vanilla_file).expect("read installed"),
            b"KY_W3_INDO_V1"
        );

        // 3. Restore Guard blocks if Steam build_id changed
        let stale_err = restore_mod(
            &game,
            &ctx,
            &RestoreOptions {
                game_root: game_root.clone(),
                current_store_build_id: Some("50002".to_string()),
                force_restore: false,
                clear_receipt_only: false,
            },
        )
        .expect_err("must block stale build id");
        assert_eq!(stale_err.code(), "STALE_BACKUP");

        // 4. Clean restore with matching build_id restores exact vanilla bytes & deletes receipt
        restore_mod(
            &game,
            &ctx,
            &RestoreOptions {
                game_root: game_root.clone(),
                current_store_build_id: Some("50001".to_string()),
                force_restore: false,
                clear_receipt_only: false,
            },
        )
        .expect("clean restore");
        assert_eq!(
            fs::read(&vanilla_file).expect("read restored"),
            b"VANILLA_W3_STRINGS"
        );
        assert!(load_receipt(&paths, "witcher-3").expect("load").is_none());
    }

    #[test]
    fn end_to_end_dead_cells_heaps_pak_install_upgrade_and_bit_exact_restore() {
        use crate::core::hash::sha256_file;
        use crate::installer::strategies::heaps_pak::test_helpers::build_synthetic_pak;

        let tmp = tempdir().expect("tempdir");
        let paths = AppPaths {
            config_dir: tmp.path().join("config"),
            data_dir: tmp.path().join("data"),
            cache_dir: tmp.path().join("cache"),
        };
        paths.ensure_dirs().expect("ensure dirs");

        let game_root = tmp.path().join("DeadCells");
        fs::create_dir_all(&game_root).expect("mkdir dc");
        let pak_path = game_root.join("res.pak");
        build_synthetic_pak(
            &pak_path,
            &[
                ("main.en.mo", b"VANILLA_DC_EN"),
                ("main.en-US.mo", b"VANILLA_DC_EN_US"),
            ],
        );
        let orig_sha = sha256_file(&pak_path).expect("orig sha");

        let zip_path = tmp.path().join("dc_indo.zip");
        make_zip(
            &zip_path,
            &[
                ("DeadCellsIndo/patch_data/main.en.mo", b"INDO_DC_EN_V1"),
                ("DeadCellsIndo/patch_data/main.en-US.mo", b"INDO_DC_EN_US_V1"),
            ],
        );

        let game = CatalogGame {
            id: "dead-cells".to_string(),
            title: "Dead Cells".to_string(),
            developer: "Motion Twin".to_string(),
            cover_image: "https://example.com/dc.webp".to_string(),
            tags: Vec::new(),
            store_ids: StoreIds::default(),
            fingerprints: GameFingerprints {
                required_files: vec!["res.pak".to_string()],
                process_names: vec!["deadcells.exe".to_string()],
            },
            mod_spec: ModSpec {
                version: "1.0.0".to_string(),
                released_at: "2026-12-10".to_string(),
                author: "Milky Brain".to_string(),
                coverage: ModCoverage {
                    percent: 100,
                    dialogue_lang: "Bahasa Indonesia".to_string(),
                    ui_lang: "Bahasa Indonesia".to_string(),
                    summary: "100%".to_string(),
                },
                strategy: InstallStrategy::HeapsPakPatch,
                download_url: "https://github.com/Milkyponi/DC/releases/download/v1/dc.zip"
                    .to_string(),
                archive_size_bytes: 512,
                archive_sha256: "0".repeat(64),
                strip_prefix: "DeadCellsIndo/patch_data/".to_string(),
                target_subdir: String::new(),
                exclude_files: Vec::new(),
                appdata_subdir: None,
                patch_entries: vec![
                    "lang/main.en.mo".to_string(),
                    "lang/main.en-US.mo".to_string(),
                ],
                target_wad: None,
                variants: Vec::new(),
                known_vanilla_hashes: BTreeMap::new(),
                previous_mod_hashes: BTreeMap::new(),
                conflict_rules: Vec::new(),
                platform_hints: PlatformHints::default(),
                steam_workshop_url: None,
                changelog: Vec::new(),
            },
        };

        let ctx = InstallContext {
            paths: &paths,
            platform: Platform::Linux,
            proton_prefix: None,
            windows_appdata_env: None,
            process_checker: &AlwaysClearProcess,
            disk_checker: &PlentyDisk,
        };

        let outcome = install_mod_from_archive(
            &game,
            &zip_path,
            &ctx,
            &InstallOptions {
                game_root: game_root.clone(),
                store: StoreKind::Steam,
                store_build_id: Some("99901".to_string()),
                variant_id: None,
                decision: InstallDecision::AllowSafeOnly,
                timestamp: "2026-12-10T11:00:00Z".to_string(),
            },
        )
        .expect("install dead cells");
        assert_eq!(outcome.inspection.status, InspectionStatus::Safe);
        assert_eq!(outcome.receipt.files.len(), 2);

        restore_mod(
            &game,
            &ctx,
            &RestoreOptions {
                game_root: game_root.clone(),
                current_store_build_id: Some("99901".to_string()),
                force_restore: false,
                clear_receipt_only: false,
            },
        )
        .expect("restore dead cells");

        assert_eq!(
            sha256_file(&pak_path).expect("restored sha"),
            orig_sha,
            "Dead Cells res.pak must restore bit-for-bit identically"
        );
    }

    #[test]
    fn end_to_end_agar_wad_inspect_install_upgrade_and_restore() {
        use crate::core::hash::sha256_file;
        use crate::installer::strategies::agar_wad::test_helpers::{
            build_synthetic_wad, read_wad_entry_bytes,
        };

        let tmp = tempdir().expect("tempdir");
        let paths = AppPaths {
            config_dir: tmp.path().join("config"),
            data_dir: tmp.path().join("data"),
            cache_dir: tmp.path().join("cache"),
        };
        paths.ensure_dirs().expect("ensure dirs");

        let game_root = tmp.path().join("DanganronpaTHH");
        fs::create_dir_all(&game_root).expect("mkdir dr1");
        let wad_path = game_root.join("dr1_data_us.wad");
        build_synthetic_wad(
            &wad_path,
            &[
                ("Dr1/data/us/script/e00.lin", b"VANILLA_DR1_E00"),
                ("Dr1/data/us/movie/opening.usm", b"UNTOUCHED_OPENING_MOVIE"),
            ],
        );
        let orig_wad_sha = sha256_file(&wad_path).expect("orig wad sha");

        let zip_path = tmp.path().join("dr1_indo_v1.zip");
        make_zip(
            &zip_path,
            &[
                (
                    "dr1_patch_workspace/Dr1/data/us/script/e00.lin",
                    b"INDO_DR1_E00_V1_TRANSLATED",
                ),
                (
                    "dr1_patch_workspace/Dr1/data/us/extra_indo.dat",
                    b"INDO_EXTRA_TABLE",
                ),
            ],
        );

        let game = CatalogGame {
            id: "danganronpa-thh".to_string(),
            title: "Danganronpa: Trigger Happy Havoc".to_string(),
            developer: "Spike Chunsoft".to_string(),
            cover_image: "https://example.com/dr1.webp".to_string(),
            tags: Vec::new(),
            store_ids: StoreIds {
                steam: Some("413410".to_string()),
                ..StoreIds::default()
            },
            fingerprints: GameFingerprints {
                required_files: vec!["dr1_data_us.wad".to_string()],
                process_names: vec!["DR1_us.exe".to_string()],
            },
            mod_spec: ModSpec {
                version: "1.0.0".to_string(),
                released_at: "2026-12-10".to_string(),
                author: "Milky Brain".to_string(),
                coverage: ModCoverage {
                    percent: 100,
                    dialogue_lang: "Bahasa Indonesia".to_string(),
                    ui_lang: "English".to_string(),
                    summary: "100%".to_string(),
                },
                strategy: InstallStrategy::AgarWadPatch,
                download_url: "https://github.com/Milkyponi/DR1/releases/download/v1/dr1.zip"
                    .to_string(),
                archive_size_bytes: 1024,
                archive_sha256: "0".repeat(64),
                strip_prefix: "dr1_patch_workspace/".to_string(),
                target_subdir: String::new(),
                exclude_files: Vec::new(),
                appdata_subdir: None,
                patch_entries: Vec::new(),
                target_wad: None, // Resolved declaratively from required_files!
                variants: Vec::new(),
                known_vanilla_hashes: BTreeMap::new(),
                previous_mod_hashes: BTreeMap::new(),
                conflict_rules: Vec::new(),
                platform_hints: PlatformHints::default(),
                steam_workshop_url: None,
                changelog: Vec::new(),
            },
        };

        let ctx = InstallContext {
            paths: &paths,
            platform: Platform::Linux,
            proton_prefix: None,
            windows_appdata_env: None,
            process_checker: &AlwaysClearProcess,
            disk_checker: &PlentyDisk,
        };

        // 1. Inspect before install -> Safe
        let pre_report =
            inspect_mod_archive(&game, &zip_path, &ctx, &game_root, None).expect("inspect dr1");
        assert_eq!(pre_report.status, InspectionStatus::Safe);
        assert_eq!(pre_report.files.len(), 1);
        assert_eq!(pre_report.files[0].relative_path, "dr1_data_us.wad");

        // 2. Install from archive
        let outcome = install_mod_from_archive(
            &game,
            &zip_path,
            &ctx,
            &InstallOptions {
                game_root: game_root.clone(),
                store: StoreKind::Steam,
                store_build_id: Some("77701".to_string()),
                variant_id: None,
                decision: InstallDecision::AllowSafeOnly,
                timestamp: "2026-12-10T12:00:00Z".to_string(),
            },
        )
        .expect("install dr1");
        assert_eq!(outcome.inspection.status, InspectionStatus::Safe);
        assert_eq!(outcome.receipt.files.len(), 1);
        assert_eq!(
            read_wad_entry_bytes(&wad_path, "Dr1/data/us/script/e00.lin").as_deref(),
            Some(&b"INDO_DR1_E00_V1_TRANSLATED"[..])
        );
        assert_eq!(
            read_wad_entry_bytes(&wad_path, "Dr1/data/us/extra_indo.dat").as_deref(),
            Some(&b"INDO_EXTRA_TABLE"[..])
        );

        // 3. Re-inspect after install -> CleanUpgrade
        let post_report =
            inspect_mod_archive(&game, &zip_path, &ctx, &game_root, None).expect("inspect upgrade");
        assert_eq!(post_report.status, InspectionStatus::CleanUpgrade);

        // 4. Restore back to vanilla -> exact original WAD bytes & receipt deleted
        restore_mod(
            &game,
            &ctx,
            &RestoreOptions {
                game_root: game_root.clone(),
                current_store_build_id: Some("77701".to_string()),
                force_restore: false,
                clear_receipt_only: false,
            },
        )
        .expect("restore dr1");

        assert_eq!(
            sha256_file(&wad_path).expect("restored wad sha"),
            orig_wad_sha,
            "DR1 WAD must restore cleanly to original vanilla bytes"
        );
        assert!(load_receipt(&paths, "danganronpa-thh")
            .expect("load receipt")
            .is_none());
    }
}
