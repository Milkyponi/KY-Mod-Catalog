//! Lutris game scanner (`<lutris_data_dir>/games/*.yml`).
//!
//! Uses a lightweight line-oriented YAML key-value parser so no external YAML
//! dependency is required.

use crate::core::error::{AppError, AppResult};
use crate::core::models::StoreKind;
use crate::scanner::{GameStoreScanner, RawDetectedGame, ScanContext};
use std::fs;
use std::path::{Path, PathBuf};

/// Scanner for Linux Lutris YAML game configs (`games/*.yml`).
#[derive(Debug, Default)]
pub struct LutrisScanner;

#[derive(Debug, Default)]
struct LutrisYamlFields {
    name: Option<String>,
    slug: Option<String>,
    exe: Option<String>,
    prefix: Option<String>,
    working_dir: Option<String>,
}

impl GameStoreScanner for LutrisScanner {
    fn name(&self) -> &'static str {
        "lutris"
    }

    fn store_kind(&self) -> StoreKind {
        StoreKind::Lutris
    }

    fn scan(&self, ctx: &ScanContext) -> AppResult<Vec<RawDetectedGame>> {
        let mut results = Vec::new();
        let mut first_error: Option<AppError> = None;

        for data_dir in &ctx.lutris_data_dirs {
            let games_dir = data_dir.join("games");
            if !games_dir.is_dir() {
                continue;
            }

            let entries = match fs::read_dir(&games_dir) {
                Ok(rd) => rd,
                Err(err) => {
                    if first_error.is_none() {
                        first_error = Some(AppError::io(
                            format!("reading Lutris games directory {}", games_dir.display()),
                            err,
                        ));
                    }
                    continue;
                }
            };

            for entry_res in entries {
                let Ok(entry) = entry_res else {
                    continue;
                };
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let is_yaml = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("yml") || ext.eq_ignore_ascii_case("yaml")
                    });
                if !is_yaml {
                    continue;
                }

                let content = match fs::read_to_string(&path) {
                    Ok(c) => c,
                    Err(err) => {
                        if first_error.is_none() {
                            first_error = Some(AppError::io(
                                format!("reading Lutris YAML {}", path.display()),
                                err,
                            ));
                        }
                        continue;
                    }
                };

                if let Some(game) = parse_lutris_yaml(&content, &path) {
                    results.push(game);
                }
            }
        }

        if results.is_empty() {
            if let Some(err) = first_error {
                return Err(err);
            }
        }

        Ok(results)
    }
}

/// Parses a Lutris `.yml` game configuration into a `RawDetectedGame`.
pub fn parse_lutris_yaml(content: &str, source_path: &Path) -> Option<RawDetectedGame> {
    let mut fields = LutrisYamlFields::default();
    let mut current_section: Option<String> = None;

    for raw_line in content.lines() {
        let line_no_cr = raw_line.trim_end_matches('\r');
        let trimmed = line_no_cr.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }

        let indent = line_no_cr.len() - line_no_cr.trim_start_matches([' ', '\t']).len();
        let Some((raw_key, raw_val)) = trimmed.split_once(':') else {
            continue;
        };

        let key = raw_key.trim();
        let val = unquote_yaml_value(raw_val);

        if indent == 0 {
            if val.is_empty() {
                current_section = Some(key.to_ascii_lowercase());
            } else {
                current_section = None;
                match key {
                    "name" => fields.name = Some(val),
                    "slug" => fields.slug = Some(val),
                    _ => {}
                }
            }
            continue;
        }

        if let Some(ref sec) = current_section {
            if sec == "game" && !val.is_empty() {
                match key {
                    "exe" => fields.exe = Some(val),
                    "prefix" => fields.prefix = Some(val),
                    "working_dir" => fields.working_dir = Some(val),
                    _ => {}
                }
            } else if sec == "wine" && key == "prefix" && fields.prefix.is_none() && !val.is_empty()
            {
                fields.prefix = Some(val);
            }
        }
    }

    let exe_path = fields.exe.as_deref().map(PathBuf::from);
    let install_root = if let Some(wd) = fields.working_dir.as_deref() {
        PathBuf::from(wd)
    } else if let Some(ref exe) = exe_path {
        exe.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| exe.clone())
    } else {
        return None;
    };

    let title = fields
        .name
        .or_else(|| fields.slug.clone())
        .or_else(|| {
            source_path
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "Unknown Lutris Game".to_string());

    Some(RawDetectedGame {
        title,
        store: StoreKind::Lutris,
        install_root,
        store_app_id: fields.slug,
        store_build_id: None,
        proton_prefix: fields.prefix.map(PathBuf::from),
        executable: exe_path,
    })
}

fn unquote_yaml_value(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        return trimmed[1..trimmed.len() - 1].trim().to_string();
    }
    // Strip trailing inline comments when unquoted.
    let no_comment = match trimmed.find(" #") {
        Some(idx) => &trimmed[..idx],
        None => trimmed,
    };
    no_comment.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::config::Platform;
    use tempfile::tempdir;

    #[test]
    fn parses_lutris_yaml_with_exe_prefix_and_working_dir() {
        let tmp = tempdir().expect("tempdir");
        let lutris_games = tmp.path().join("games");
        fs::create_dir_all(&lutris_games).expect("mkdir lutris games");

        fs::write(
            lutris_games.join("hades-12345.yml"),
            r#"
name: "Hades"
slug: hades
game:
  exe: /mnt/Games/Hades/x64/Hades.exe
  prefix: /home/user/Games/hades-prefix
  working_dir: '/mnt/Games/Hades'
system:
  gamemode: true
"#,
        )
        .expect("write hades yml");

        fs::write(
            lutris_games.join("no-workdir.yml"),
            r#"
name: Balatro
slug: balatro
game:
  exe: /mnt/Games/Balatro/Balatro.exe
  prefix: /home/user/Games/balatro-pfx
"#,
        )
        .expect("write balatro yml");

        let mut ctx = ScanContext::empty(Platform::Linux);
        ctx.lutris_data_dirs.push(tmp.path().to_path_buf());

        let mut detected = LutrisScanner.scan(&ctx).expect("scan lutris");
        detected.sort_by(|a, b| a.title.cmp(&b.title));

        assert_eq!(detected.len(), 2);

        assert_eq!(detected[0].title, "Balatro");
        assert_eq!(detected[0].store, StoreKind::Lutris);
        assert_eq!(detected[0].install_root, PathBuf::from("/mnt/Games/Balatro"));
        assert_eq!(
            detected[0].proton_prefix,
            Some(PathBuf::from("/home/user/Games/balatro-pfx"))
        );

        assert_eq!(detected[1].title, "Hades");
        assert_eq!(detected[1].install_root, PathBuf::from("/mnt/Games/Hades"));
        assert_eq!(
            detected[1].executable,
            Some(PathBuf::from("/mnt/Games/Hades/x64/Hades.exe"))
        );
        assert_eq!(detected[1].store_app_id.as_deref(), Some("hades"));
    }
}
