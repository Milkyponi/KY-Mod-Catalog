//! Manual game folder validation using catalog file fingerprints.

use crate::core::error::{AppError, AppResult};
use crate::core::models::{Catalog, CatalogGame, GameFingerprints};
use crate::core::path_resolver::resolve_case_insensitive;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Result of validating a user-selected manual game directory against the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ManualFolderMatch {
    /// Directory matched a known game in the catalog via its `required_files` fingerprint.
    Matched(Box<CatalogGame>),
    /// Directory exists and is valid, but does not match any catalog game yet.
    Unlisted { suggested_title: String },
}

/// Checks whether all `fingerprints.required_files` exist under `install_root`
/// using case-insensitive path resolution (safe for Linux/Proton filesystems).
///
/// Returns `false` if `required_files` is empty so a catalog entry without
/// fingerprints never falsely matches arbitrary directories.
pub fn check_fingerprints(install_root: &Path, fingerprints: &GameFingerprints) -> bool {
    if fingerprints.required_files.is_empty() || !install_root.is_dir() {
        return false;
    }

    fingerprints.required_files.iter().all(|rel| {
        resolve_case_insensitive(install_root, rel)
            .map(|resolved| resolved.exists())
            .unwrap_or(false)
    })
}

/// Validates a user-provided folder and attempts to match it against `catalog.games`
/// using `fingerprints.required_files` (case-insensitively).
pub fn validate_manual_folder(folder: &Path, catalog: &Catalog) -> AppResult<ManualFolderMatch> {
    if !folder.exists() {
        return Err(AppError::NotFound {
            resource: format!("Game folder does not exist: {}", folder.display()),
        });
    }

    if !folder.is_dir() {
        return Err(AppError::InvalidPath {
            path: folder.display().to_string(),
            reason: "selected path is not a directory".to_string(),
        });
    }

    for game in &catalog.games {
        if check_fingerprints(folder, &game.fingerprints) {
            return Ok(ManualFolderMatch::Matched(Box::new(game.clone())));
        }
    }

    let suggested_title = folder
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown Game")
        .to_string();

    Ok(ManualFolderMatch::Unlisted { suggested_title })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::models::{
        InstallStrategy, ModCoverage, ModSpec, PlatformHints, StoreIds,
    };
    use std::collections::BTreeMap;
    use std::fs;
    use tempfile::tempdir;

    fn sample_catalog_game(id: &str, title: &str, required: &[&str]) -> CatalogGame {
        CatalogGame {
            id: id.to_string(),
            title: title.to_string(),
            developer: "Studio".to_string(),
            cover_image: "https://example.com/cover.webp".to_string(),
            tags: vec![],
            store_ids: StoreIds::default(),
            fingerprints: GameFingerprints {
                required_files: required.iter().map(|s| (*s).to_string()).collect(),
                process_names: vec![],
            },
            mod_spec: ModSpec {
                version: "1.0.0".to_string(),
                released_at: "2026-12-09".to_string(),
                author: "Milky".to_string(),
                coverage: ModCoverage {
                    percent: 100,
                    dialogue_lang: "Bahasa Indonesia".to_string(),
                    ui_lang: "English".to_string(),
                    summary: "Full".to_string(),
                },
                strategy: InstallStrategy::FileReplace,
                download_url: "https://github.com/Milkyponi/test/releases/download/v1/a.zip"
                    .to_string(),
                archive_size_bytes: 100,
                archive_sha256: "0".repeat(64),
                strip_prefix: String::new(),
                target_subdir: String::new(),
                exclude_files: vec![],
                appdata_subdir: None,
                patch_entries: vec![],
                target_wad: None,
                variants: vec![],
                known_vanilla_hashes: BTreeMap::new(),
                previous_mod_hashes: BTreeMap::new(),
                conflict_rules: vec![],
                platform_hints: PlatformHints::default(),
                steam_workshop_url: None,
                changelog: vec![],
            },
        }
    }

    fn sample_catalog() -> Catalog {
        Catalog {
            schema_version: 1,
            catalog_version: "1.0.0".to_string(),
            updated_at: "2026-12-09T00:00:00Z".to_string(),
            min_app_version: "0.1.0".to_string(),
            request_endpoint: None,
            games: vec![sample_catalog_game(
                "demo-rpg",
                "Demo RPG",
                &["Content/Text/en/Main.sjson", "Game.exe"],
            )],
        }
    }

    #[test]
    fn matches_manual_folder_case_insensitively() {
        let tmp = tempdir().expect("tempdir");
        let game_dir = tmp.path().join("Demo RPG");
        fs::create_dir_all(game_dir.join("content/text/EN")).expect("mkdir");
        fs::write(game_dir.join("content/text/EN/main.sjson"), b"{}").expect("write sjson");
        fs::write(game_dir.join("game.exe"), b"MZ").expect("write exe");

        let res = validate_manual_folder(&game_dir, &sample_catalog()).expect("validate");
        match res {
            ManualFolderMatch::Matched(game) => assert_eq!(game.id, "demo-rpg"),
            other => panic!("expected Matched, got {other:?}"),
        }
    }

    #[test]
    fn returns_unlisted_with_folder_basename_when_not_in_catalog() {
        let tmp = tempdir().expect("tempdir");
        let game_dir = tmp.path().join("My Indie Game");
        fs::create_dir_all(&game_dir).expect("mkdir");
        fs::write(game_dir.join("Indie.exe"), b"MZ").expect("write exe");

        let res = validate_manual_folder(&game_dir, &sample_catalog()).expect("validate");
        assert_eq!(
            res,
            ManualFolderMatch::Unlisted {
                suggested_title: "My Indie Game".to_string(),
            }
        );
    }

    #[test]
    fn errors_on_nonexistent_or_file_path() {
        let tmp = tempdir().expect("tempdir");
        let missing = tmp.path().join("does-not-exist");
        let err = validate_manual_folder(&missing, &sample_catalog()).expect_err("missing");
        assert_eq!(err.code(), "NOT_FOUND");

        let file_path = tmp.path().join("not_a_dir.txt");
        fs::write(&file_path, b"hi").expect("write file");
        let err = validate_manual_folder(&file_path, &sample_catalog()).expect_err("file");
        assert_eq!(err.code(), "INVALID_PATH");
    }
}
