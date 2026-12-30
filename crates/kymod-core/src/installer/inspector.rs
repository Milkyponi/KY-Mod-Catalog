//! Smart Pre-Install Directory Scanner: SHA-256 vanilla/upgrade classification,
//! case-insensitive glob conflict detection, and binary PAK integrity checks.

use crate::core::error::{AppError, AppResult};
use crate::core::hash::sha256_file;
use crate::core::models::{
    resolve_target_wad_rel, CatalogGame, ConflictMatch, ConflictSeverity, FileInspectionDetail,
    InstallReceipt, InstallStrategy, InspectionReport, InspectionStatus,
};
use crate::core::path_resolver::resolve_case_insensitive;
use crate::installer::strategies::agar_wad::inspect_wad_integrity;
use crate::installer::strategies::heaps_pak::inspect_pak_integrity;
use crate::installer::strategies::rgg_parc::inspect_parc_integrity;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Pure Rust ASCII case-insensitive glob matcher supporting `*` (0+ chars) and
/// `?` (single char) within a single path segment.
pub fn glob_match_segment(pattern: &str, text: &str) -> bool {
    let p: Vec<u8> = pattern.bytes().map(|b| b.to_ascii_lowercase()).collect();
    let t: Vec<u8> = text.bytes().map(|b| b.to_ascii_lowercase()).collect();

    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti: usize = 0;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }

    pi == p.len()
}

/// Finds all relative paths under `root` matching `pattern` (ASCII case-insensitive).
///
/// Supports `*` and `?` within segments as well as `**` across zero or more
/// directory levels (e.g., `mods/*/content/en.w3strings`, `Content/Mods/*Indo*`,
/// `LiesofP/Content/Paks/~mods/*Indo*.pak`, `archive/pc/mod/*indo*.archive`).
pub fn find_glob_matches(root: &Path, pattern: &str) -> AppResult<Vec<String>> {
    let unified = pattern.trim().replace('\\', "/");
    let segments: Vec<&str> = unified
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();

    if segments.is_empty() || !root.is_dir() {
        return Ok(Vec::new());
    }

    let mut matches = Vec::new();
    collect_glob_matches(root, "", &segments, &mut matches)?;
    matches.sort();
    matches.dedup();
    Ok(matches)
}

fn collect_glob_matches(
    dir: &Path,
    rel_prefix: &str,
    segments: &[&str],
    out: &mut Vec<String>,
) -> AppResult<()> {
    let Some((&first, rest)) = segments.split_first() else {
        return Ok(());
    };

    if first == "**" {
        // Match 0 levels first.
        collect_glob_matches(dir, rel_prefix, rest, out)?;

        // Match 1+ levels by descending into subdirectories.
        let read_dir = match fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => {
                return Err(AppError::io(
                    format!("reading directory {} during glob scan", dir.display()),
                    err,
                ));
            }
        };

        for entry_res in read_dir {
            let entry = entry_res.map_err(|err| {
                AppError::io(
                    format!("iterating directory {} during glob scan", dir.display()),
                    err,
                )
            })?;
            let path = entry.path();
            if path.is_dir() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let next_prefix = join_rel(rel_prefix, &name);
                collect_glob_matches(&path, &next_prefix, segments, out)?;
            }
        }
        return Ok(());
    }

    let read_dir = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(AppError::io(
                format!("reading directory {} during glob scan", dir.display()),
                err,
            ));
        }
    };

    for entry_res in read_dir {
        let entry = entry_res.map_err(|err| {
            AppError::io(
                format!("iterating directory {} during glob scan", dir.display()),
                err,
            )
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !glob_match_segment(first, &name) {
            continue;
        }

        let next_rel = join_rel(rel_prefix, &name);
        let entry_path = entry.path();

        if rest.is_empty() {
            out.push(next_rel);
        } else if entry_path.is_dir() {
            collect_glob_matches(&entry_path, &next_rel, rest, out)?;
        }
    }

    Ok(())
}

fn join_rel(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    }
}

/// Performs Smart Pre-Install Inspection on `game_root` for `game`.
///
/// - Scans `conflict_rules` against `game_root`, ignoring files already owned by
///   `existing_receipt`.
/// - For `HeapsPakPatch`, validates `res.pak` header and required `patch_entries`.
/// - For file-based strategies, hashes existing target files (streaming SHA-256)
///   and classifies them against `existing_receipt`, `known_vanilla_hashes`, and
///   `previous_mod_hashes`.
pub fn inspect_target(
    game: &CatalogGame,
    game_root: &Path,
    staged_rel_files: &[PathBuf],
    existing_receipt: Option<&InstallReceipt>,
) -> AppResult<InspectionReport> {
    let owned_paths: Vec<String> = existing_receipt
        .map(|r| {
            r.files
                .iter()
                .map(|f| f.relative_path.replace('\\', "/"))
                .collect()
        })
        .unwrap_or_default();

    let mut conflicts = Vec::new();
    for rule in &game.mod_spec.conflict_rules {
        let matched = find_glob_matches(game_root, &rule.pattern)?;
        for path in matched {
            let owned_by_self = owned_paths
                .iter()
                .any(|owned| owned.eq_ignore_ascii_case(&path));
            if owned_by_self {
                continue;
            }
            conflicts.push(ConflictMatch {
                pattern: rule.pattern.clone(),
                matched_path: path,
                severity: rule.severity,
                message: rule.message.clone(),
            });
        }
    }

    let mut files = Vec::new();
    let mut blocked_reason: Option<String> = None;
    let mut has_modified_unknown = false;
    let mut existing_file_count = 0usize;
    let mut existing_upgrade_matches = 0usize;

    match game.mod_spec.strategy {
        InstallStrategy::HeapsPakPatch => {
            let pak_path = resolve_case_insensitive(game_root, "res.pak")?;
            match inspect_pak_integrity(&pak_path, &game.mod_spec.patch_entries) {
                Ok(_) => {
                    let is_installed = existing_receipt.is_some();
                    files.push(FileInspectionDetail {
                        relative_path: "res.pak".to_string(),
                        exists: true,
                        current_sha256: None,
                        matches_vanilla: !is_installed,
                        matches_installed_mod: is_installed,
                        matches_previous_mod: false,
                        note: None,
                    });
                    if is_installed {
                        existing_file_count = 1;
                        existing_upgrade_matches = 1;
                    }
                }
                Err(err) => {
                    blocked_reason = Some(err.to_string());
                    files.push(FileInspectionDetail {
                        relative_path: "res.pak".to_string(),
                        exists: pak_path.is_file(),
                        current_sha256: None,
                        matches_vanilla: false,
                        matches_installed_mod: false,
                        matches_previous_mod: false,
                        note: Some(err.to_string()),
                    });
                }
            }
        }
        InstallStrategy::FileReplace
        | InstallStrategy::ModFolderDrop
        | InstallStrategy::UserAppdataDrop => {
            let target_sub = if game.mod_spec.strategy == InstallStrategy::ModFolderDrop {
                game.mod_spec
                    .target_subdir
                    .trim()
                    .replace('\\', "/")
                    .trim_matches('/')
                    .to_string()
            } else {
                String::new()
            };

            for rel in staged_rel_files {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                let target_rel = if target_sub.is_empty() {
                    rel_str
                } else {
                    format!("{target_sub}/{rel_str}")
                };

                let target_path = resolve_case_insensitive(game_root, &target_rel)?;
                if !target_path.is_file() {
                    files.push(FileInspectionDetail {
                        relative_path: target_rel,
                        exists: false,
                        current_sha256: None,
                        matches_vanilla: false,
                        matches_installed_mod: false,
                        matches_previous_mod: false,
                        note: None,
                    });
                    continue;
                }

                existing_file_count += 1;
                let current_sha = sha256_file(&target_path)?;

                let matches_installed_mod = existing_receipt.is_some_and(|receipt| {
                    receipt.files.iter().any(|rec| {
                        rec.relative_path.eq_ignore_ascii_case(&target_rel)
                            && rec.installed_sha256.eq_ignore_ascii_case(&current_sha)
                    })
                });

                let vanilla_entry = lookup_hash_list(&game.mod_spec.known_vanilla_hashes, &target_rel);
                let matches_vanilla = vanilla_entry.is_some_and(|hashes| {
                    hashes
                        .iter()
                        .any(|h| h.eq_ignore_ascii_case(&current_sha))
                });

                let prev_entry = lookup_hash_list(&game.mod_spec.previous_mod_hashes, &target_rel);
                let matches_previous_mod = prev_entry.is_some_and(|hashes| {
                    hashes
                        .iter()
                        .any(|h| h.eq_ignore_ascii_case(&current_sha))
                });

                let stray_orig_bak = existing_receipt.is_none()
                    && target_path.with_extension(format!(
                        "{}.orig.bak",
                        target_path
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or_default()
                    ))
                    .is_file();

                let mut note = None;
                if matches_installed_mod || matches_previous_mod {
                    existing_upgrade_matches += 1;
                } else if !matches_vanilla && (vanilla_entry.is_some() || stray_orig_bak) {
                    has_modified_unknown = true;
                    note = Some(if stray_orig_bak {
                        "Detected leftover .orig.bak from an unmanaged manual install".to_string()
                    } else {
                        "File hash does not match known vanilla or previous mod versions".to_string()
                    });
                }

                files.push(FileInspectionDetail {
                    relative_path: target_rel,
                    exists: true,
                    current_sha256: Some(current_sha),
                    matches_vanilla,
                    matches_installed_mod,
                    matches_previous_mod,
                    note,
                });
            }
        }
        InstallStrategy::AgarWadPatch => match resolve_target_wad_rel(game) {
            None => {
                blocked_reason = Some(
                    "target WAD file not specified in catalog (targetWad or requiredFiles .wad)"
                        .to_string(),
                );
            }
            Some(wad_rel) => {
                let wad_path = resolve_case_insensitive(game_root, &wad_rel)?;
                match inspect_wad_integrity(&wad_path) {
                    Ok(_) => {
                        let is_installed = existing_receipt.is_some();
                        files.push(FileInspectionDetail {
                            relative_path: wad_rel,
                            exists: true,
                            current_sha256: None,
                            matches_vanilla: !is_installed,
                            matches_installed_mod: is_installed,
                            matches_previous_mod: false,
                            note: None,
                        });
                        if is_installed {
                            existing_file_count = 1;
                            existing_upgrade_matches = 1;
                        }
                    }
                    Err(err) => {
                        blocked_reason = Some(err.to_string());
                        files.push(FileInspectionDetail {
                            relative_path: wad_rel,
                            exists: wad_path.is_file(),
                            current_sha256: None,
                            matches_vanilla: false,
                            matches_installed_mod: false,
                            matches_previous_mod: false,
                            note: Some(err.to_string()),
                        });
                    }
                }
            }
        },
        InstallStrategy::RggParcPatch => {
            let par_rels: Vec<String> = game
                .fingerprints
                .required_files
                .iter()
                .filter(|f| f.to_ascii_lowercase().ends_with(".par"))
                .cloned()
                .collect();
            if par_rels.is_empty() {
                blocked_reason = Some(
                    "no target .par archive specified in fingerprints.requiredFiles".to_string(),
                );
            } else {
                let is_installed = existing_receipt.is_some();
                for par_rel in par_rels {
                    let par_path = resolve_case_insensitive(game_root, &par_rel)?;
                    match inspect_parc_integrity(&par_path) {
                        Ok(_) => {
                            files.push(FileInspectionDetail {
                                relative_path: par_rel,
                                exists: true,
                                current_sha256: None,
                                matches_vanilla: !is_installed,
                                matches_installed_mod: is_installed,
                                matches_previous_mod: false,
                                note: None,
                            });
                            if is_installed {
                                existing_file_count += 1;
                                existing_upgrade_matches += 1;
                            }
                        }
                        Err(err) => {
                            if blocked_reason.is_none() {
                                blocked_reason = Some(err.to_string());
                            }
                            files.push(FileInspectionDetail {
                                relative_path: par_rel,
                                exists: par_path.is_file(),
                                current_sha256: None,
                                matches_vanilla: false,
                                matches_installed_mod: false,
                                matches_previous_mod: false,
                                note: Some(err.to_string()),
                            });
                        }
                    }
                }
            }
        }
    }

    let has_block_conflict = conflicts
        .iter()
        .any(|c| c.severity == ConflictSeverity::Block);
    let has_warn_conflict = conflicts
        .iter()
        .any(|c| c.severity == ConflictSeverity::Warn);

    let (status, summary) = if let Some(reason) = blocked_reason {
        (
            InspectionStatus::BlockedIncompatible,
            format!("Installation blocked: {reason}"),
        )
    } else if has_block_conflict {
        (
            InspectionStatus::BlockedIncompatible,
            "Blocking third-party conflict detected".to_string(),
        )
    } else if has_warn_conflict {
        (
            InspectionStatus::ConflictResolvable,
            format!("{} conflicting mod path(s) detected", conflicts.len()),
        )
    } else if has_modified_unknown {
        (
            InspectionStatus::WarnModified,
            "One or more target files differ from known vanilla hashes".to_string(),
        )
    } else if existing_file_count > 0 && existing_upgrade_matches == existing_file_count {
        (
            InspectionStatus::CleanUpgrade,
            "Existing KY-Mod installation verified; safe to upgrade".to_string(),
        )
    } else {
        (
            InspectionStatus::Safe,
            "Target directory verified clean for installation".to_string(),
        )
    };

    Ok(InspectionReport {
        game_id: game.id.clone(),
        status,
        summary,
        files,
        conflicts,
        existing_receipt_version: existing_receipt.map(|r| r.mod_version.clone()),
    })
}

fn lookup_hash_list<'a>(
    map: &'a BTreeMap<String, Vec<String>>,
    target_rel: &str,
) -> Option<&'a Vec<String>> {
    let target_norm = target_rel.replace('\\', "/");
    map.iter()
        .find(|(k, _)| k.replace('\\', "/").eq_ignore_ascii_case(&target_norm))
        .map(|(_, v)| v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::hash::sha256_bytes;
    use crate::core::models::{
        ConflictRule, FileAction, GameFingerprints, InstalledFileRecord, ModCoverage, ModSpec,
        PlatformHints, StoreIds, StoreKind,
    };
    use tempfile::tempdir;

    fn sample_game(strategy: InstallStrategy) -> CatalogGame {
        CatalogGame {
            id: "demo-game".to_string(),
            title: "Demo Game".to_string(),
            developer: "Dev".to_string(),
            cover_image: "https://example.com/cover.webp".to_string(),
            tags: Vec::new(),
            store_ids: StoreIds::default(),
            fingerprints: GameFingerprints::default(),
            mod_spec: ModSpec {
                version: "1.1.0".to_string(),
                released_at: "2026-12-10".to_string(),
                author: "Milky Brain".to_string(),
                coverage: ModCoverage {
                    percent: 100,
                    dialogue_lang: "Bahasa Indonesia".to_string(),
                    ui_lang: "English".to_string(),
                    summary: "100%".to_string(),
                },
                strategy,
                download_url: "https://github.com/Milkyponi/Demo/releases/download/v1.1/demo.zip"
                    .to_string(),
                archive_size_bytes: 1024,
                archive_sha256: "0".repeat(64),
                strip_prefix: String::new(),
                target_subdir: String::new(),
                exclude_files: Vec::new(),
                appdata_subdir: None,
                patch_entries: vec!["lang/main.en.mo".to_string()],
                target_wad: None,
                variants: Vec::new(),
                known_vanilla_hashes: BTreeMap::from([(
                    "Content/Text/en/main.sjson".to_string(),
                    vec![sha256_bytes(b"VANILLA_FILE")],
                )]),
                previous_mod_hashes: BTreeMap::new(),
                conflict_rules: vec![ConflictRule {
                    rule_type: "glob_exists".to_string(),
                    pattern: "mods/*/content/en.w3strings".to_string(),
                    severity: ConflictSeverity::Warn,
                    message: "Detected shadow Witcher 3 language mod".to_string(),
                }],
                platform_hints: PlatformHints::default(),
                steam_workshop_url: None,
                changelog: Vec::new(),
            },
        }
    }

    #[test]
    fn classifies_vanilla_safe_upgrade_modified_conflict_and_corrupt_pak() {
        let tmp = tempdir().expect("tempdir");
        let game_root = tmp.path().join("game");
        let target = game_root.join("Content/Text/en/main.sjson");
        fs::create_dir_all(target.parent().expect("parent")).expect("mkdir");
        let staged = vec![PathBuf::from("Content/Text/en/main.sjson")];
        let game = sample_game(InstallStrategy::FileReplace);

        // 1. Vanilla hash match -> Safe
        fs::write(&target, b"VANILLA_FILE").expect("write vanilla");
        let r_safe = inspect_target(&game, &game_root, &staged, None).expect("inspect safe");
        assert_eq!(r_safe.status, InspectionStatus::Safe);
        assert!(r_safe.files[0].matches_vanilla);

        // 2. Receipt match -> CleanUpgrade
        fs::write(&target, b"INSTALLED_MOD_V1").expect("write mod v1");
        let receipt = InstallReceipt {
            schema_version: 1,
            game_id: "demo-game".to_string(),
            mod_version: "1.0.0".to_string(),
            variant_id: None,
            strategy: InstallStrategy::FileReplace,
            install_root: game_root.display().to_string(),
            store: StoreKind::Steam,
            store_build_id_at_install: None,
            installed_at: "2026-12-09T00:00:00Z".to_string(),
            backup_is_vanilla: true,
            backup_dir: None,
            quarantined_items: Vec::new(),
            files: vec![InstalledFileRecord {
                relative_path: "Content/Text/en/main.sjson".to_string(),
                action: FileAction::Replaced,
                original_sha256: Some(sha256_bytes(b"VANILLA_FILE")),
                installed_sha256: sha256_bytes(b"INSTALLED_MOD_V1"),
            }],
        };
        let r_up =
            inspect_target(&game, &game_root, &staged, Some(&receipt)).expect("inspect upgrade");
        assert_eq!(r_up.status, InspectionStatus::CleanUpgrade);
        assert!(r_up.files[0].matches_installed_mod);

        // 3. Unknown modified file -> WarnModified
        fs::write(&target, b"UNKNOWN_THIRD_PARTY_EDIT").expect("write modified");
        let r_mod = inspect_target(&game, &game_root, &staged, None).expect("inspect modified");
        assert_eq!(r_mod.status, InspectionStatus::WarnModified);

        // 4. Witcher 3 shadow mod -> ConflictResolvable
        let shadow = game_root.join("mods/modIndoLama/content/en.w3strings");
        fs::create_dir_all(shadow.parent().expect("parent")).expect("mkdir shadow");
        fs::write(&shadow, b"SHADOW").expect("write shadow");
        let r_conf = inspect_target(&game, &game_root, &staged, None).expect("inspect conflict");
        assert_eq!(r_conf.status, InspectionStatus::ConflictResolvable);
        assert_eq!(r_conf.conflicts.len(), 1);
        assert_eq!(
            r_conf.conflicts[0].matched_path,
            "mods/modIndoLama/content/en.w3strings"
        );

        // 5. Corrupt Dead Cells res.pak -> BlockedIncompatible
        let dc_root = tmp.path().join("dead_cells");
        fs::create_dir_all(&dc_root).expect("mkdir dc");
        fs::write(dc_root.join("res.pak"), b"NOT_A_VALID_PAK").expect("write bad pak");
        let dc_game = sample_game(InstallStrategy::HeapsPakPatch);
        let r_bad = inspect_target(&dc_game, &dc_root, &[], None).expect("inspect bad pak");
        assert_eq!(r_bad.status, InspectionStatus::BlockedIncompatible);

        // 6. Corrupt AGAR WAD -> BlockedIncompatible; valid AGAR WAD -> Safe / CleanUpgrade
        let dr_root = tmp.path().join("dr1");
        fs::create_dir_all(&dr_root).expect("mkdir dr1");
        let mut dr_game = sample_game(InstallStrategy::AgarWadPatch);
        dr_game.fingerprints.required_files = vec!["dr1_data_us.wad".to_string()];
        fs::write(dr_root.join("dr1_data_us.wad"), b"CORRUPT_WAD").expect("write bad wad");
        let r_bad_wad = inspect_target(&dr_game, &dr_root, &[], None).expect("inspect bad wad");
        assert_eq!(r_bad_wad.status, InspectionStatus::BlockedIncompatible);

        crate::installer::strategies::agar_wad::test_helpers::build_synthetic_wad(
            &dr_root.join("dr1_data_us.wad"),
            &[("Dr1/data/us/script/e00.lin", b"VANILLA")],
        );
        let r_good_wad = inspect_target(&dr_game, &dr_root, &[], None).expect("inspect good wad");
        assert_eq!(r_good_wad.status, InspectionStatus::Safe);
        let r_up_wad =
            inspect_target(&dr_game, &dr_root, &[], Some(&receipt)).expect("inspect upgrade wad");
        assert_eq!(r_up_wad.status, InspectionStatus::CleanUpgrade);
    }

    #[test]
    fn glob_matcher_handles_case_insensitivity_and_wildcards() {
        assert!(glob_match_segment("*Indo*.pak", "LiesOfP_indo_v2.PAK"));
        assert!(glob_match_segment("mod?a", "MODXA"));
        assert!(!glob_match_segment("mod?a", "MODXXA"));
    }
}
