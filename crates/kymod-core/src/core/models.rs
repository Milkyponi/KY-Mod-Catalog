//! Locked domain models for catalog manifests, configuration, store detection,
//! installation receipts, and pre-install inspection reports.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// Default schema version for persisted local `config.json`.
pub const CONFIG_SCHEMA_VERSION: u32 = 1;

/// Default official catalog URL from `CATALOG_SPEC.md`.
pub const DEFAULT_CATALOG_URL: &str =
    "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/catalog.json";

fn default_config_schema_version() -> u32 {
    CONFIG_SCHEMA_VERSION
}

fn default_language() -> String {
    "id".to_string()
}

fn default_catalog_url() -> String {
    DEFAULT_CATALOG_URL.to_string()
}

fn default_true() -> bool {
    true
}

// ---------------------------------------------------------------------------
// Catalog Schema (`CATALOG_SPEC.md` Section 1-3)
// ---------------------------------------------------------------------------

/// Root manifest fetched from the remote catalog repository (`catalog.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    pub schema_version: u32,
    pub catalog_version: String,
    pub updated_at: String,
    pub min_app_version: String,
    #[serde(default)]
    pub request_endpoint: Option<String>,
    #[serde(default)]
    pub games: Vec<CatalogGame>,
}

/// Single game entry in `catalog.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogGame {
    pub id: String,
    pub title: String,
    pub developer: String,
    pub cover_image: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub store_ids: StoreIds,
    #[serde(default)]
    pub fingerprints: GameFingerprints,
    #[serde(rename = "mod")]
    pub mod_spec: ModSpec,
}

/// Store identifiers used by automated game scanners.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreIds {
    #[serde(default)]
    pub steam: Option<String>,
    #[serde(default)]
    pub epic: Option<String>,
    #[serde(default)]
    pub gog: Option<String>,
    #[serde(default)]
    pub xbox: Option<String>,
}

/// Files and running process names used to verify a game directory and preflight state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameFingerprints {
    #[serde(default)]
    pub required_files: Vec<String>,
    #[serde(default)]
    pub process_names: Vec<String>,
}

/// Localization mod package specification attached to a catalog game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModSpec {
    pub version: String,
    pub released_at: String,
    pub author: String,
    pub coverage: ModCoverage,
    pub strategy: InstallStrategy,
    pub download_url: String,
    pub archive_size_bytes: u64,
    pub archive_sha256: String,
    #[serde(default)]
    pub strip_prefix: String,
    #[serde(default)]
    pub target_subdir: String,
    #[serde(default)]
    pub exclude_files: Vec<String>,
    #[serde(default)]
    pub appdata_subdir: Option<String>,
    #[serde(default)]
    pub patch_entries: Vec<String>,
    #[serde(default)]
    pub target_wad: Option<String>,
    #[serde(default)]
    pub variants: Vec<ModVariant>,
    #[serde(default)]
    pub known_vanilla_hashes: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub previous_mod_hashes: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub conflict_rules: Vec<ConflictRule>,
    #[serde(default)]
    pub platform_hints: PlatformHints,
    #[serde(default)]
    pub steam_workshop_url: Option<String>,
    #[serde(default)]
    pub changelog: Vec<String>,
}

/// Translation coverage metadata displayed to users.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModCoverage {
    pub percent: u8,
    pub dialogue_lang: String,
    pub ui_lang: String,
    pub summary: String,
}

/// Data-driven installation strategy declared in `catalog.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallStrategy {
    ModFolderDrop,
    FileReplace,
    UserAppdataDrop,
    HeapsPakPatch,
    AgarWadPatch,
    RggParcPatch,
}

/// Resolves the relative target `.wad` path for an `AgarWadPatch` game.
///
/// Uses `game.mod_spec.target_wad` when present and non-empty; otherwise falls
/// back to the first entry in `game.fingerprints.required_files` ending with
/// `.wad` (ASCII case-insensitive).
pub fn resolve_target_wad_rel(game: &CatalogGame) -> Option<String> {
    if let Some(ref explicit) = game.mod_spec.target_wad {
        let norm = explicit
            .trim()
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_string();
        if !norm.is_empty() {
            return Some(norm);
        }
    }

    game.fingerprints.required_files.iter().find_map(|req| {
        let norm = req
            .trim()
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_string();
        if !norm.is_empty() && norm.to_ascii_lowercase().ends_with(".wad") {
            Some(norm)
        } else {
            None
        }
    })
}

/// Optional selectable variant inside a mod archive (e.g., Keyboard vs Gamepad icons).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModVariant {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub archive_subdir: String,
}

/// Rule checked by the Smart Pre-Install Inspector to detect third-party mod conflicts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictRule {
    #[serde(rename = "type")]
    pub rule_type: String,
    pub pattern: String,
    pub severity: ConflictSeverity,
    pub message: String,
}

/// Severity tier for a conflict rule or matched conflict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictSeverity {
    Info,
    Warn,
    Block,
}

/// Platform-specific post-install or launch hints shown in the UI.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformHints {
    #[serde(default)]
    pub all: Vec<String>,
    #[serde(default)]
    pub linux: Vec<String>,
    #[serde(default)]
    pub windows: Vec<String>,
}

// ---------------------------------------------------------------------------
// Local Application Config
// ---------------------------------------------------------------------------

/// Persisted user configuration (`config.json`).
///
/// Unknown/future fields are preserved via `extra` so upgrading/downgrading
/// never silently clobbers user settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppConfig {
    #[serde(default = "default_config_schema_version")]
    pub schema_version: u32,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_catalog_url")]
    pub catalog_url: String,
    #[serde(default)]
    pub scanners: ScannerConfig,
    #[serde(default)]
    pub manual_games: Vec<ManualGameEntry>,
    #[serde(default)]
    pub custom_backup_dir: Option<String>,
    #[serde(default = "default_true")]
    pub auto_check_catalog: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: default_config_schema_version(),
            language: default_language(),
            catalog_url: default_catalog_url(),
            scanners: ScannerConfig::default(),
            manual_games: Vec::new(),
            custom_backup_dir: None,
            auto_check_catalog: true,
            extra: BTreeMap::new(),
        }
    }
}

/// Per-store scanner toggles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannerConfig {
    #[serde(default = "default_true")]
    pub steam: bool,
    #[serde(default = "default_true")]
    pub epic: bool,
    #[serde(default = "default_true")]
    pub gog: bool,
    #[serde(default = "default_true")]
    pub heroic: bool,
    #[serde(default = "default_true")]
    pub faugus: bool,
    #[serde(default = "default_true")]
    pub lutris: bool,
    #[serde(default)]
    pub xbox_experimental: bool,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl Default for ScannerConfig {
    fn default() -> Self {
        Self {
            steam: true,
            epic: true,
            gog: true,
            heroic: true,
            faugus: true,
            lutris: true,
            xbox_experimental: false,
            extra: BTreeMap::new(),
        }
    }
}

/// Manually registered game folder added by the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualGameEntry {
    pub game_id: String,
    pub install_root: String,
    #[serde(default)]
    pub proton_prefix: Option<String>,
    #[serde(default)]
    pub added_at: Option<String>,
}

// ---------------------------------------------------------------------------
// Store Detection
// ---------------------------------------------------------------------------

/// Store or launcher backend where a game installation was discovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreKind {
    Steam,
    Epic,
    Gog,
    Heroic,
    Faugus,
    Lutris,
    Xbox,
    Manual,
}

/// Result produced by a game store scanner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedGame {
    pub game_id: String,
    pub title: String,
    pub store: StoreKind,
    pub install_root: String,
    #[serde(default)]
    pub store_app_id: Option<String>,
    #[serde(default)]
    pub store_build_id: Option<String>,
    #[serde(default)]
    pub proton_prefix: Option<String>,
    #[serde(default)]
    pub verified_fingerprint: bool,
}

// ---------------------------------------------------------------------------
// Install Receipt (`CATALOG_SPEC.md` Section 5)
// ---------------------------------------------------------------------------

/// Local receipt written to `<data_dir>/receipts/<game_id>.json` after install.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallReceipt {
    pub schema_version: u32,
    pub game_id: String,
    pub mod_version: String,
    #[serde(default)]
    pub variant_id: Option<String>,
    pub strategy: InstallStrategy,
    pub install_root: String,
    pub store: StoreKind,
    #[serde(default)]
    pub store_build_id_at_install: Option<String>,
    pub installed_at: String,
    pub backup_is_vanilla: bool,
    #[serde(default)]
    pub backup_dir: Option<String>,
    #[serde(default)]
    pub quarantined_items: Vec<String>,
    #[serde(default)]
    pub files: Vec<InstalledFileRecord>,
}

/// Per-file tracking entry stored inside `InstallReceipt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledFileRecord {
    pub relative_path: String,
    pub action: FileAction,
    #[serde(default)]
    pub original_sha256: Option<String>,
    pub installed_sha256: String,
}

/// Operation performed on a target file during installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileAction {
    Added,
    Replaced,
    Patched,
}

// ---------------------------------------------------------------------------
// Pre-Install Smart Inspection Report
// ---------------------------------------------------------------------------

/// Structured output returned by the Smart Pre-Install Inspector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectionReport {
    pub game_id: String,
    pub status: InspectionStatus,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub files: Vec<FileInspectionDetail>,
    #[serde(default)]
    pub conflicts: Vec<ConflictMatch>,
    #[serde(default)]
    pub existing_receipt_version: Option<String>,
}

/// Safety classification guiding the UI decision gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InspectionStatus {
    Safe,
    CleanUpgrade,
    WarnModified,
    ConflictResolvable,
    BlockedIncompatible,
}

/// Hash and presence status for a single inspected target file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInspectionDetail {
    pub relative_path: String,
    pub exists: bool,
    #[serde(default)]
    pub current_sha256: Option<String>,
    pub matches_vanilla: bool,
    pub matches_installed_mod: bool,
    pub matches_previous_mod: bool,
    #[serde(default)]
    pub note: Option<String>,
}

/// Concrete third-party file/directory matched by a `ConflictRule`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictMatch {
    pub pattern: String,
    pub matched_path: String,
    pub severity: ConflictSeverity,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_spec_example_round_trips_faithfully() {
        let raw = r#"{
          "schemaVersion": 1,
          "catalogVersion": "1.0.0",
          "updatedAt": "2026-12-09T00:00:00Z",
          "minAppVersion": "1.0.0",
          "requestEndpoint": "https://api.milkybrain.my.id/v1/mod-request",
          "games": [
            {
              "id": "demo-game",
              "title": "Demo Game",
              "developer": "Example Studio",
              "coverImage": "https://raw.githubusercontent.com/Milkyponi/ky-mod-catalog-data/main/covers/demo.webp",
              "tags": ["Roguelike", "Action RPG"],
              "storeIds": {
                "steam": "100000",
                "epic": "DemoApp",
                "gog": null
              },
              "fingerprints": {
                "requiredFiles": ["Content/Text/en/main.sjson"],
                "processNames": ["Demo.exe", "Demo"]
              },
              "mod": {
                "version": "1.0.0",
                "releasedAt": "2026-10-17",
                "author": "Milky Brain Localization",
                "coverage": {
                  "percent": 100,
                  "dialogueLang": "Bahasa Indonesia",
                  "uiLang": "English Original",
                  "summary": "100% dialogue coverage."
                },
                "strategy": "file_replace",
                "downloadUrl": "https://github.com/Milkyponi/DemoIndo/releases/download/v1.0/DemoIndo-v1.0.zip",
                "archiveSizeBytes": 1929379,
                "archiveSha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                "stripPrefix": "DemoIndo/",
                "targetSubdir": "",
                "variants": [
                  {
                    "id": "keyboard",
                    "label": "Default (Keyboard & Mouse)",
                    "description": "Keyboard prompts",
                    "isDefault": true,
                    "archiveSubdir": "variant_keyboard/"
                  }
                ],
                "knownVanillaHashes": {
                  "Content/Text/en/main.sjson": ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"]
                },
                "previousModHashes": {},
                "conflictRules": [
                  {
                    "type": "glob_exists",
                    "pattern": "Content/Mods/*Indo*",
                    "severity": "warn",
                    "message": "Detected another language mod."
                  }
                ],
                "platformHints": {
                  "all": ["Keep in-game language set to English."],
                  "linux": [],
                  "windows": []
                },
                "steamWorkshopUrl": null,
                "changelog": ["v1.0.0 — Initial release."]
              }
            }
          ]
        }"#;

        let catalog: Catalog = serde_json::from_str(raw).expect("parse catalog json");
        assert_eq!(catalog.schema_version, 1);
        assert_eq!(catalog.games.len(), 1);
        assert_eq!(catalog.games[0].mod_spec.strategy, InstallStrategy::FileReplace);
        assert_eq!(catalog.games[0].mod_spec.variants.len(), 1);
        assert_eq!(
            catalog.games[0].mod_spec.conflict_rules[0].severity,
            ConflictSeverity::Warn
        );

        let reserialized = serde_json::to_string(&catalog).expect("serialize catalog");
        let reparsed: Catalog = serde_json::from_str(&reserialized).expect("reparse catalog");
        assert_eq!(catalog, reparsed);
    }

    #[test]
    fn install_receipt_spec_example_round_trips() {
        let raw = r#"{
          "schemaVersion": 1,
          "gameId": "demo-rpg",
          "modVersion": "1.0.1",
          "variantId": null,
          "strategy": "file_replace",
          "installRoot": "/mnt/Games/DemoRPG",
          "store": "steam",
          "storeBuildIdAtInstall": "15928374",
          "installedAt": "2026-12-09T14:20:00Z",
          "backupIsVanilla": true,
          "backupDir": "/home/user/.local/share/ky-mod-catalog/backups/demo-rpg",
          "quarantinedItems": [],
          "files": [
            {
              "relativePath": "content/content0/en.strings",
              "action": "replaced",
              "originalSha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
              "installedSha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
            }
          ]
        }"#;

        let receipt: InstallReceipt = serde_json::from_str(raw).expect("parse receipt");
        assert_eq!(receipt.store, StoreKind::Steam);
        assert_eq!(receipt.strategy, InstallStrategy::FileReplace);
        assert_eq!(receipt.files[0].action, FileAction::Replaced);
        assert!(receipt.backup_is_vanilla);

        let json_out = serde_json::to_value(&receipt).expect("serialize receipt");
        assert_eq!(json_out["storeBuildIdAtInstall"], "15928374");
        assert_eq!(json_out["files"][0]["action"], "replaced");
    }

    #[test]
    fn inspection_report_and_all_strategies_serialize_snake_case() {
        let strategies = [
            (InstallStrategy::ModFolderDrop, "\"mod_folder_drop\""),
            (InstallStrategy::FileReplace, "\"file_replace\""),
            (InstallStrategy::UserAppdataDrop, "\"user_appdata_drop\""),
            (InstallStrategy::HeapsPakPatch, "\"heaps_pak_patch\""),
            (InstallStrategy::AgarWadPatch, "\"agar_wad_patch\""),
            (InstallStrategy::RggParcPatch, "\"rgg_parc_patch\""),
        ];
        for (variant, expected) in strategies {
            assert_eq!(serde_json::to_string(&variant).expect("ser"), expected);
        }

        let report = InspectionReport {
            game_id: "demo".to_string(),
            status: InspectionStatus::ConflictResolvable,
            summary: "1 conflicting mod found".to_string(),
            files: vec![FileInspectionDetail {
                relative_path: "data/text.bin".to_string(),
                exists: true,
                current_sha256: Some("abc".to_string()),
                matches_vanilla: true,
                matches_installed_mod: false,
                matches_previous_mod: false,
                note: None,
            }],
            conflicts: vec![ConflictMatch {
                pattern: "mods/*.pak".to_string(),
                matched_path: "mods/old.pak".to_string(),
                severity: ConflictSeverity::Warn,
                message: "Conflicting language pak".to_string(),
            }],
            existing_receipt_version: None,
        };

        let val = serde_json::to_value(&report).expect("serialize report");
        assert_eq!(val["status"], "conflict_resolvable");
        assert_eq!(val["files"][0]["matchesVanilla"], true);
        assert_eq!(val["conflicts"][0]["matchedPath"], "mods/old.pak");
    }

    #[test]
    fn resolve_target_wad_rel_prefers_explicit_and_falls_back_to_required_files() {
        let mut game = CatalogGame {
            id: "dr1".to_string(),
            title: "DR1".to_string(),
            developer: "Spike".to_string(),
            cover_image: String::new(),
            tags: Vec::new(),
            store_ids: StoreIds::default(),
            fingerprints: GameFingerprints {
                required_files: vec!["DR1_us.exe".to_string(), "dr1_data_us.WAD".to_string()],
                process_names: Vec::new(),
            },
            mod_spec: ModSpec {
                version: "1.0.0".to_string(),
                released_at: "2026-12-10".to_string(),
                author: "Milky".to_string(),
                coverage: ModCoverage {
                    percent: 100,
                    dialogue_lang: "ID".to_string(),
                    ui_lang: "EN".to_string(),
                    summary: "100%".to_string(),
                },
                strategy: InstallStrategy::AgarWadPatch,
                download_url: String::new(),
                archive_size_bytes: 0,
                archive_sha256: String::new(),
                strip_prefix: String::new(),
                target_subdir: String::new(),
                exclude_files: Vec::new(),
                appdata_subdir: None,
                patch_entries: Vec::new(),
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

        assert_eq!(
            resolve_target_wad_rel(&game).as_deref(),
            Some("dr1_data_us.WAD")
        );

        game.mod_spec.target_wad = Some("data\\custom_us.wad".to_string());
        assert_eq!(
            resolve_target_wad_rel(&game).as_deref(),
            Some("data/custom_us.wad")
        );
    }
}
