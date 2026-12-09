//! OS-standard application path isolation and atomic `config.json` persistence.

use crate::core::error::{AppError, AppResult};
use crate::core::models::AppConfig;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Environment variable that overrides all application directories for testing or portable setups.
pub const KY_MOD_DATA_DIR_ENV: &str = "KY_MOD_DATA_DIR";

/// Maximum permitted size for `config.json` (256 KiB) to guard against corrupted/runaway files.
pub const MAX_CONFIG_SIZE_BYTES: u64 = 256 * 1024;

const LINUX_APP_DIR: &str = "ky-mod-catalog";
const WINDOWS_APP_DIR: &str = "KY-Mod-Catalog";

/// Target OS family for parameterized path resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Linux,
    Windows,
}

impl Platform {
    /// Returns the compile-time host platform.
    pub fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// Resolved OS-standard directories for KY-Mod Catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
}

impl AppPaths {
    /// Path to `config.json` inside `config_dir`.
    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.json")
    }

    /// Directory storing per-game installation receipts (`<data_dir>/receipts`).
    pub fn receipts_dir(&self) -> PathBuf {
        self.data_dir.join("receipts")
    }

    /// Directory storing selective vanilla backups (`<data_dir>/backups`).
    pub fn backups_dir(&self) -> PathBuf {
        self.data_dir.join("backups")
    }

    /// Directory storing quarantined conflicting mods (`<data_dir>/quarantine`).
    pub fn quarantine_dir(&self) -> PathBuf {
        self.data_dir.join("quarantine")
    }

    /// Ensures `config_dir`, `data_dir`, and `cache_dir` exist on disk.
    pub fn ensure_dirs(&self) -> AppResult<()> {
        for dir in [&self.config_dir, &self.data_dir, &self.cache_dir] {
            fs::create_dir_all(dir)
                .map_err(|err| AppError::io(format!("creating directory {}", dir.display()), err))?;
        }
        Ok(())
    }
}

fn non_empty_env<F>(env_lookup: &F, key: &str) -> Option<String>
where
    F: Fn(&str) -> Option<String>,
{
    env_lookup(key)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Resolves OS-standard config, data, and cache directories using an injected
/// platform, environment lookup, and home directory so both Linux and Windows
/// conventions can be unit-tested deterministically on any host OS.
pub fn resolve_app_paths<F>(
    platform: Platform,
    env_lookup: F,
    home_dir: Option<&Path>,
) -> AppResult<AppPaths>
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(override_root) = non_empty_env(&env_lookup, KY_MOD_DATA_DIR_ENV) {
        let base = PathBuf::from(override_root);
        return Ok(AppPaths {
            config_dir: base.join("config"),
            data_dir: base.join("data"),
            cache_dir: base.join("cache"),
        });
    }

    match platform {
        Platform::Linux => {
            let config_base = match non_empty_env(&env_lookup, "XDG_CONFIG_HOME") {
                Some(v) => PathBuf::from(v),
                None => require_home(home_dir, "XDG_CONFIG_HOME")?.join(".config"),
            };
            let data_base = match non_empty_env(&env_lookup, "XDG_DATA_HOME") {
                Some(v) => PathBuf::from(v),
                None => require_home(home_dir, "XDG_DATA_HOME")?
                    .join(".local")
                    .join("share"),
            };
            let cache_base = match non_empty_env(&env_lookup, "XDG_CACHE_HOME") {
                Some(v) => PathBuf::from(v),
                None => require_home(home_dir, "XDG_CACHE_HOME")?.join(".cache"),
            };

            Ok(AppPaths {
                config_dir: config_base.join(LINUX_APP_DIR),
                data_dir: data_base.join(LINUX_APP_DIR),
                cache_dir: cache_base.join(LINUX_APP_DIR),
            })
        }
        Platform::Windows => {
            let config_dir = match non_empty_env(&env_lookup, "APPDATA") {
                Some(v) => PathBuf::from(v).join(WINDOWS_APP_DIR),
                None => require_home(home_dir, "APPDATA")?
                    .join("AppData")
                    .join("Roaming")
                    .join(WINDOWS_APP_DIR),
            };
            let data_dir = match non_empty_env(&env_lookup, "LOCALAPPDATA") {
                Some(v) => PathBuf::from(v).join(WINDOWS_APP_DIR),
                None => require_home(home_dir, "LOCALAPPDATA")?
                    .join("AppData")
                    .join("Local")
                    .join(WINDOWS_APP_DIR),
            };
            let cache_dir = data_dir.join("cache");

            Ok(AppPaths {
                config_dir,
                data_dir,
                cache_dir,
            })
        }
    }
}

fn require_home<'a>(home_dir: Option<&'a Path>, missing_env: &str) -> AppResult<&'a Path> {
    home_dir.ok_or_else(|| AppError::ConfigPathUnavailable {
        reason: format!("{missing_env} is unset and no home directory was provided"),
    })
}

/// Resolves application paths for the running process using real environment variables.
pub fn resolve_current_app_paths() -> AppResult<AppPaths> {
    let platform = Platform::current();
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    resolve_app_paths(platform, |k| std::env::var(k).ok(), home.as_deref())
}

/// Loads `AppConfig` from `path`.
///
/// - If `path` does not exist, returns `AppConfig::default()`.
/// - If `path` exists but exceeds `MAX_CONFIG_SIZE_BYTES`, returns `AppError::ConfigTooLarge`.
/// - If `path` exists but contains malformed JSON, returns `AppError::ConfigParse`
///   without overwriting or modifying the file on disk.
pub fn load_config(path: &Path) -> AppResult<AppConfig> {
    let metadata = match fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(AppConfig::default());
        }
        Err(err) => {
            return Err(AppError::io(
                format!("reading config metadata at {}", path.display()),
                err,
            ));
        }
    };

    if metadata.len() > MAX_CONFIG_SIZE_BYTES {
        return Err(AppError::ConfigTooLarge {
            path: path.display().to_string(),
            size_bytes: metadata.len(),
            max_bytes: MAX_CONFIG_SIZE_BYTES,
        });
    }

    let bytes = fs::read(path)
        .map_err(|err| AppError::io(format!("reading config at {}", path.display()), err))?;

    if bytes.len() as u64 > MAX_CONFIG_SIZE_BYTES {
        return Err(AppError::ConfigTooLarge {
            path: path.display().to_string(),
            size_bytes: bytes.len() as u64,
            max_bytes: MAX_CONFIG_SIZE_BYTES,
        });
    }

    serde_json::from_slice(&bytes).map_err(|err| AppError::ConfigParse {
        path: path.display().to_string(),
        detail: err.to_string(),
    })
}

/// Persists `AppConfig` atomically to `path`.
///
/// Writes pretty-printed JSON to a sibling `.tmp` file in the same directory,
/// flushes and syncs to disk, then renames onto `path`. If `rename` fails, falls
/// back to a direct synced write and cleans up the temporary file.
pub fn save_config(path: &Path, config: &AppConfig) -> AppResult<()> {
    let mut bytes = serde_json::to_vec_pretty(config).map_err(|err| AppError::Serialization {
        detail: err.to_string(),
    })?;
    bytes.push(b'\n');

    if bytes.len() as u64 > MAX_CONFIG_SIZE_BYTES {
        return Err(AppError::ConfigTooLarge {
            path: path.display().to_string(),
            size_bytes: bytes.len() as u64,
            max_bytes: MAX_CONFIG_SIZE_BYTES,
        });
    }

    let parent = path.parent().ok_or_else(|| AppError::InvalidPath {
        path: path.display().to_string(),
        reason: "config path has no parent directory".to_string(),
    })?;

    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent).map_err(|err| {
            AppError::io(
                format!("creating config parent directory {}", parent.display()),
                err,
            )
        })?;
    }

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.json");
    let tmp_path = parent.join(format!(".{file_name}.{}.tmp", std::process::id()));

    write_and_sync(&tmp_path, &bytes)?;

    if let Err(rename_err) = fs::rename(&tmp_path, path) {
        let fallback_res = write_and_sync(path, &bytes);
        let _ = fs::remove_file(&tmp_path);
        fallback_res.map_err(|_| {
            AppError::io(
                format!(
                    "atomic rename from {} to {} failed (and fallback write failed)",
                    tmp_path.display(),
                    path.display()
                ),
                rename_err,
            )
        })?;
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
    use crate::core::models::ManualGameEntry;
    use std::collections::HashMap;
    use tempfile::tempdir;

    fn env_from(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |key: &str| map.get(key).cloned()
    }

    #[test]
    fn resolves_linux_default_paths_from_home() {
        let home = Path::new("/home/tester");
        let paths = resolve_app_paths(Platform::Linux, env_from(&[]), Some(home))
            .expect("resolve linux defaults");

        assert_eq!(
            paths.config_dir,
            PathBuf::from("/home/tester/.config/ky-mod-catalog")
        );
        assert_eq!(
            paths.data_dir,
            PathBuf::from("/home/tester/.local/share/ky-mod-catalog")
        );
        assert_eq!(
            paths.cache_dir,
            PathBuf::from("/home/tester/.cache/ky-mod-catalog")
        );
    }

    #[test]
    fn resolves_linux_xdg_overrides() {
        let env = env_from(&[
            ("XDG_CONFIG_HOME", "/custom/cfg"),
            ("XDG_DATA_HOME", "/custom/data"),
            ("XDG_CACHE_HOME", "/custom/cache"),
        ]);
        let paths = resolve_app_paths(Platform::Linux, env, None).expect("resolve linux xdg");

        assert_eq!(paths.config_dir, PathBuf::from("/custom/cfg/ky-mod-catalog"));
        assert_eq!(paths.data_dir, PathBuf::from("/custom/data/ky-mod-catalog"));
        assert_eq!(paths.cache_dir, PathBuf::from("/custom/cache/ky-mod-catalog"));
    }

    #[test]
    fn resolves_windows_paths_from_appdata_and_localappdata() {
        let env = env_from(&[
            ("APPDATA", "C:\\Users\\Alice\\AppData\\Roaming"),
            ("LOCALAPPDATA", "C:\\Users\\Alice\\AppData\\Local"),
        ]);
        let paths = resolve_app_paths(Platform::Windows, env, None).expect("resolve windows");

        assert!(paths.config_dir.ends_with("KY-Mod-Catalog"));
        assert!(paths
            .config_dir
            .to_string_lossy()
            .contains("AppData\\Roaming"));
        assert!(paths.data_dir.ends_with("KY-Mod-Catalog"));
        assert!(paths.data_dir.to_string_lossy().contains("AppData\\Local"));
        assert!(paths.cache_dir.ends_with(Path::new("KY-Mod-Catalog").join("cache")));
    }

    #[test]
    fn resolves_windows_fallback_paths_from_home_when_env_missing() {
        let home = Path::new("/Users/Alice");
        let paths = resolve_app_paths(Platform::Windows, env_from(&[]), Some(home))
            .expect("resolve windows home fallback");

        assert!(paths
            .config_dir
            .ends_with(Path::new("AppData").join("Roaming").join("KY-Mod-Catalog")));
        assert!(paths
            .data_dir
            .ends_with(Path::new("AppData").join("Local").join("KY-Mod-Catalog")));
        assert!(paths.cache_dir.ends_with(
            Path::new("AppData")
                .join("Local")
                .join("KY-Mod-Catalog")
                .join("cache")
        ));
    }

    #[test]
    fn ky_mod_data_dir_overrides_both_platforms() {
        for platform in [Platform::Linux, Platform::Windows] {
            let env = env_from(&[
                ("KY_MOD_DATA_DIR", "/tmp/kymod-isolated"),
                ("APPDATA", "C:\\Ignored"),
                ("XDG_CONFIG_HOME", "/ignored"),
            ]);
            let paths = resolve_app_paths(platform, env, None).expect("resolve override");

            assert!(paths.config_dir.ends_with(Path::new("kymod-isolated").join("config")));
            assert!(paths.data_dir.ends_with(Path::new("kymod-isolated").join("data")));
            assert!(paths.cache_dir.ends_with(Path::new("kymod-isolated").join("cache")));
        }
    }

    #[test]
    fn load_config_returns_default_when_missing() {
        let tmp = tempdir().expect("tempdir");
        let cfg_path = tmp.path().join("config.json");

        let cfg = load_config(&cfg_path).expect("load missing config");
        assert_eq!(cfg, AppConfig::default());
        assert!(!cfg_path.exists());
    }

    #[test]
    fn load_config_rejects_malformed_json_without_overwriting() {
        let tmp = tempdir().expect("tempdir");
        let cfg_path = tmp.path().join("config.json");
        let broken = "{ \"language\": \"id\", BROKEN ";
        fs::write(&cfg_path, broken).expect("write broken json");

        let err = load_config(&cfg_path).expect_err("should fail on malformed json");
        assert_eq!(err.code(), "CONFIG_PARSE_ERROR");

        let on_disk = fs::read_to_string(&cfg_path).expect("read back");
        assert_eq!(on_disk, broken);
    }

    #[test]
    fn save_and_load_config_preserves_unknown_and_partial_fields() {
        let tmp = tempdir().expect("tempdir");
        let cfg_path = tmp.path().join("nested/config.json");

        let partial = r#"{
          "language": "en",
          "scanners": {
            "steam": false,
            "futureLauncher": true
          },
          "futureTopLevelFlag": 42
        }"#;
        fs::create_dir_all(cfg_path.parent().expect("parent")).expect("mkdir");
        fs::write(&cfg_path, partial).expect("write partial");

        let mut loaded = load_config(&cfg_path).expect("load partial");
        assert_eq!(loaded.language, "en");
        assert!(!loaded.scanners.steam);
        assert!(loaded.scanners.faugus);
        assert!(!loaded.scanners.xbox_experimental);
        assert_eq!(loaded.extra.get("futureTopLevelFlag"), Some(&serde_json::json!(42)));
        assert_eq!(
            loaded.scanners.extra.get("futureLauncher"),
            Some(&serde_json::json!(true))
        );

        loaded.manual_games.push(ManualGameEntry {
            game_id: "demo-game".to_string(),
            install_root: "/games/demo".to_string(),
            proton_prefix: None,
            added_at: Some("2026-12-09T00:00:00Z".to_string()),
        });

        save_config(&cfg_path, &loaded).expect("save config atomically");

        let reloaded = load_config(&cfg_path).expect("reload config");
        assert_eq!(reloaded, loaded);
        assert_eq!(reloaded.extra.get("futureTopLevelFlag"), Some(&serde_json::json!(42)));
        assert_eq!(
            reloaded.scanners.extra.get("futureLauncher"),
            Some(&serde_json::json!(true))
        );

        // Verify no leftover .tmp files exist in parent dir
        let entries: Vec<_> = fs::read_dir(cfg_path.parent().expect("parent"))
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["config.json".to_string()]);
    }

    #[test]
    fn rejects_config_exceeding_max_size() {
        let tmp = tempdir().expect("tempdir");
        let cfg_path = tmp.path().join("config.json");
        let oversized = vec![b' '; (MAX_CONFIG_SIZE_BYTES as usize) + 1];
        fs::write(&cfg_path, oversized).expect("write oversized");

        let err = load_config(&cfg_path).expect_err("should reject oversized config");
        assert_eq!(err.code(), "CONFIG_TOO_LARGE");
    }
}
