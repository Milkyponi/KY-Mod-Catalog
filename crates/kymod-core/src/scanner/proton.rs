//! Proton / Wine / UMU prefix discovery and cross-OS AppData Roaming resolution.
//!
//! Used by `user_appdata_drop` mods (e.g., Balatro) to locate `%APPDATA%\<subdir>`
//! on Windows or `<prefix>/drive_c/users/<user>/AppData/Roaming/<subdir>` on Linux
//! across Steam Proton (`steamuser`) and Faugus / Heroic / Lutris prefixes.

use crate::core::config::Platform;
use crate::core::error::{AppError, AppResult};
use crate::core::path_resolver::{normalize_rel_path, resolve_case_insensitive};
use std::fs;
use std::path::{Path, PathBuf};

const IGNORED_WINE_USERS: &[&str] = &["public", "default", "default user", "all users"];

/// Locates the Proton prefix directory for a Steam AppID inside a Steam library root.
///
/// Prefers `<lib>/steamapps/compatdata/<app_id>/pfx` when present, falling back to
/// `<lib>/steamapps/compatdata/<app_id>` if that directory exists directly.
pub fn find_steam_proton_prefix(steam_library_root: &Path, app_id: &str) -> Option<PathBuf> {
    let trimmed = app_id.trim();
    if trimmed.is_empty() {
        return None;
    }

    let compat_dir = steam_library_root
        .join("steamapps")
        .join("compatdata")
        .join(trimmed);

    let pfx_dir = compat_dir.join("pfx");
    if pfx_dir.is_dir() {
        return Some(pfx_dir);
    }

    if compat_dir.is_dir() {
        return Some(compat_dir);
    }

    None
}

/// Resolves the target `AppData/Roaming/<subdir>` directory for both Windows and
/// Linux Wine/Proton/UMU prefixes.
///
/// - **Windows:** uses `windows_appdata_env` (`%APPDATA%`) joined with normalized `subdir`.
/// - **Linux:** inspects `<proton_prefix>/drive_c/users/` (also accepting a parent
///   compatdata dir containing `pfx/drive_c/users/`), prefers `steamuser`, otherwise
///   picks the first non-system user directory (e.g., `milkyponi` in Faugus Launcher),
///   and resolves `AppData/Roaming/<subdir>` case-insensitively.
pub fn resolve_appdata_roaming(
    platform: Platform,
    proton_prefix: Option<&Path>,
    windows_appdata_env: Option<&str>,
    subdir: &str,
) -> AppResult<PathBuf> {
    let trimmed_subdir = subdir.trim();
    if !trimmed_subdir.is_empty() {
        // Validate early so traversal/absolute subdirs are rejected on every platform.
        let _ = normalize_rel_path(trimmed_subdir)?;
    }

    match platform {
        Platform::Windows => {
            let appdata = windows_appdata_env
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::ConfigPathUnavailable {
                    reason: "APPDATA environment variable is unset or empty".to_string(),
                })?;

            let base = PathBuf::from(appdata);
            if trimmed_subdir.is_empty() {
                Ok(base)
            } else {
                resolve_case_insensitive(&base, trimmed_subdir)
            }
        }
        Platform::Linux => {
            let prefix = proton_prefix.ok_or_else(|| AppError::NotFound {
                resource: "Proton/Wine prefix is required on Linux".to_string(),
            })?;

            let effective_prefix = resolve_effective_prefix(prefix)?;
            let users_dir = resolve_case_insensitive(&effective_prefix, "drive_c/users")?;
            if !users_dir.is_dir() {
                return Err(AppError::NotFound {
                    resource: format!(
                        "Wine users directory not found at {}",
                        users_dir.display()
                    ),
                });
            }

            let user_dir = select_wine_user_dir(&users_dir)?;
            let rel = if trimmed_subdir.is_empty() {
                "AppData/Roaming".to_string()
            } else {
                format!("AppData/Roaming/{trimmed_subdir}")
            };
            resolve_case_insensitive(&user_dir, &rel)
        }
    }
}

fn resolve_effective_prefix(prefix: &Path) -> AppResult<PathBuf> {
    if !prefix.is_dir() {
        return Err(AppError::NotFound {
            resource: format!("Proton/Wine prefix directory {}", prefix.display()),
        });
    }

    let direct_drive_c = resolve_case_insensitive(prefix, "drive_c")?;
    if direct_drive_c.is_dir() {
        return Ok(prefix.to_path_buf());
    }

    let nested_pfx = prefix.join("pfx");
    if nested_pfx.is_dir() {
        let nested_drive_c = resolve_case_insensitive(&nested_pfx, "drive_c")?;
        if nested_drive_c.is_dir() {
            return Ok(nested_pfx);
        }
    }

    Err(AppError::NotFound {
        resource: format!("drive_c inside Proton/Wine prefix {}", prefix.display()),
    })
}

fn select_wine_user_dir(users_dir: &Path) -> AppResult<PathBuf> {
    let entries = fs::read_dir(users_dir).map_err(|err| {
        AppError::io(
            format!("reading Wine users directory {}", users_dir.display()),
            err,
        )
    })?;

    let mut steamuser: Option<PathBuf> = None;
    let mut candidates: Vec<(String, PathBuf)> = Vec::new();

    for entry_res in entries {
        let entry = entry_res.map_err(|err| {
            AppError::io(
                format!("iterating Wine users directory {}", users_dir.display()),
                err,
            )
        })?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };

        if name.eq_ignore_ascii_case("steamuser") {
            steamuser = Some(path);
            break;
        }

        let lower = name.to_ascii_lowercase();
        if IGNORED_WINE_USERS.contains(&lower.as_str()) {
            continue;
        }
        candidates.push((lower, path));
    }

    if let Some(dir) = steamuser {
        return Ok(dir);
    }

    candidates.sort_by(|a, b| a.0.cmp(&b.0));
    candidates
        .into_iter()
        .next()
        .map(|(_, path)| path)
        .ok_or_else(|| AppError::NotFound {
            resource: format!("no Wine user profile inside {}", users_dir.display()),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn finds_steam_proton_prefix_preferring_pfx() {
        let tmp = tempdir().expect("tempdir");
        let compat = tmp.path().join("steamapps/compatdata/2379780");
        fs::create_dir_all(&compat).expect("mkdir compat");

        // Without pfx, falls back to compatdata/<appid>
        assert_eq!(
            find_steam_proton_prefix(tmp.path(), "2379780"),
            Some(compat.clone())
        );

        // With pfx, prefers compatdata/<appid>/pfx
        let pfx = compat.join("pfx");
        fs::create_dir_all(&pfx).expect("mkdir pfx");
        assert_eq!(find_steam_proton_prefix(tmp.path(), "2379780"), Some(pfx));

        // Missing app id returns None
        assert_eq!(find_steam_proton_prefix(tmp.path(), "999999"), None);
    }

    #[test]
    fn resolves_steam_proton_appdata_preferring_steamuser() {
        let tmp = tempdir().expect("tempdir");
        let pfx = tmp.path().join("pfx");
        fs::create_dir_all(pfx.join("drive_c/users/Public/AppData/Roaming")).expect("mkdir public");
        fs::create_dir_all(pfx.join("drive_c/users/aaa_other/AppData/Roaming"))
            .expect("mkdir other");
        fs::create_dir_all(pfx.join("drive_c/users/steamuser/AppData/Roaming/Balatro"))
            .expect("mkdir steamuser");

        let resolved = resolve_appdata_roaming(
            Platform::Linux,
            Some(&pfx),
            None,
            "balatro/localization",
        )
        .expect("resolve steamuser appdata");

        assert_eq!(
            resolved,
            pfx.join("drive_c/users/steamuser/AppData/Roaming/Balatro/localization")
        );
    }

    #[test]
    fn resolves_faugus_custom_user_appdata_skipping_public() {
        let tmp = tempdir().expect("tempdir");
        let prefix = tmp.path().join("faugus_balatro");
        fs::create_dir_all(prefix.join("drive_c/users/Public")).expect("mkdir public");
        fs::create_dir_all(prefix.join("drive_c/users/milkyponi/appdata/roaming/Balatro"))
            .expect("mkdir milkyponi");

        let resolved = resolve_appdata_roaming(
            Platform::Linux,
            Some(&prefix),
            None,
            "Balatro/localization",
        )
        .expect("resolve faugus user appdata");

        assert_eq!(
            resolved,
            prefix.join("drive_c/users/milkyponi/appdata/roaming/Balatro/localization")
        );
    }

    #[test]
    fn resolves_windows_appdata_and_rejects_traversal() {
        let resolved = resolve_appdata_roaming(
            Platform::Windows,
            None,
            Some(r"C:\Users\Alice\AppData\Roaming"),
            r"Balatro\localization",
        )
        .expect("resolve windows appdata");

        assert!(resolved
            .to_string_lossy()
            .contains(r"C:\Users\Alice\AppData\Roaming"));
        assert!(resolved.ends_with(Path::new("Balatro").join("localization")));

        let err = resolve_appdata_roaming(
            Platform::Windows,
            None,
            Some(r"C:\Users\Alice\AppData\Roaming"),
            "../Local/Evil",
        )
        .expect_err("must reject traversal");
        assert_eq!(err.code(), "PATH_TRAVERSAL");

        let missing = resolve_appdata_roaming(Platform::Windows, None, None, "Balatro")
            .expect_err("must require APPDATA on Windows");
        assert_eq!(missing.code(), "CONFIG_PATH_UNAVAILABLE");
    }
}
