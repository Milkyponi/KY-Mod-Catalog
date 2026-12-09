//! Preflight safety checks executed before modifying any game directory:
//! game-root existence, running-process detection, free disk space, and write
//! permission probing.

use crate::core::error::{AppError, AppResult};
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};

/// Abstraction for detecting whether any target game process is currently running.
pub trait ProcessChecker {
    /// Returns the name of the first matching running process, if any.
    fn find_running_process(&self, process_names: &[String]) -> Option<String>;
}

/// Abstraction for querying available free disk space on the filesystem hosting `dir`.
pub trait DiskSpaceChecker {
    /// Returns available bytes for `dir`, or `None` if it cannot be determined.
    fn available_bytes(&self, dir: &Path) -> Option<u64>;
}

/// Host OS process checker.
///
/// On Linux, scans `/proc/<pid>/comm` and `/proc/<pid>/cmdline` ASCII
/// case-insensitively (capturing both native binaries and Proton/Wine `.exe`
/// arguments). On other platforms, returns `None` safely.
#[derive(Debug, Default, Clone, Copy)]
pub struct HostProcessChecker;

impl ProcessChecker for HostProcessChecker {
    fn find_running_process(&self, process_names: &[String]) -> Option<String> {
        if process_names.is_empty() {
            return None;
        }
        find_running_process_host(process_names)
    }
}

#[cfg(target_os = "linux")]
fn find_running_process_host(process_names: &[String]) -> Option<String> {
    let entries = fs::read_dir("/proc").ok()?;
    for entry_res in entries {
        let Ok(entry) = entry_res else {
            continue;
        };
        let name = entry.file_name();
        let Some(pid_str) = name.to_str() else {
            continue;
        };
        if !pid_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }

        let proc_dir = entry.path();
        if let Ok(comm) = fs::read_to_string(proc_dir.join("comm")) {
            let comm_trimmed = comm.trim();
            if let Some(matched) = match_process_name(comm_trimmed, process_names) {
                return Some(matched);
            }
        }

        if let Ok(cmdline_bytes) = fs::read(proc_dir.join("cmdline")) {
            for arg in cmdline_bytes.split(|&b| b == 0) {
                if arg.is_empty() {
                    continue;
                }
                let arg_str = String::from_utf8_lossy(arg);
                let base = arg_str
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(arg_str.as_ref());
                if let Some(matched) = match_process_name(base, process_names) {
                    return Some(matched);
                }
            }
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn find_running_process_host(_process_names: &[String]) -> Option<String> {
    None
}

#[cfg(any(target_os = "linux", test))]
fn match_process_name(candidate: &str, process_names: &[String]) -> Option<String> {
    if candidate.is_empty() {
        return None;
    }
    for target in process_names {
        let t = target.trim();
        if !t.is_empty() && candidate.eq_ignore_ascii_case(t) {
            return Some(t.to_string());
        }
    }
    None
}

/// Host OS disk-space checker.
///
/// On Unix, resolves the nearest existing ancestor directory and queries
/// `df -B1 -P <dir>`, returning `None` cleanly if the command is unavailable.
#[derive(Debug, Default, Clone, Copy)]
pub struct HostDiskSpaceChecker;

impl DiskSpaceChecker for HostDiskSpaceChecker {
    fn available_bytes(&self, dir: &Path) -> Option<u64> {
        available_bytes_host(dir)
    }
}

#[cfg(unix)]
fn available_bytes_host(dir: &Path) -> Option<u64> {
    let existing = nearest_existing_dir(dir)?;
    let output = std::process::Command::new("df")
        .args(["-B1", "-P"])
        .arg(&existing)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_df_available_bytes(&stdout)
}

#[cfg(not(unix))]
fn available_bytes_host(_dir: &Path) -> Option<u64> {
    None
}

#[cfg(unix)]
fn nearest_existing_dir(path: &Path) -> Option<PathBuf> {
    let mut current = path;
    loop {
        if current.is_dir() {
            return Some(current.to_path_buf());
        }
        current = current.parent()?;
    }
}

#[cfg(any(unix, test))]
fn parse_df_available_bytes(df_stdout: &str) -> Option<u64> {
    let data_line = df_stdout.lines().nth(1)?;
    // POSIX `df -P` columns: Filesystem 1B-blocks Used Available Capacity Mounted_on
    let cols: Vec<&str> = data_line.split_whitespace().collect();
    if cols.len() < 4 {
        return None;
    }
    cols[3].parse::<u64>().ok()
}

/// Inputs required for preflight validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreflightRequest {
    pub game_root: PathBuf,
    pub backup_dir: PathBuf,
    pub process_names: Vec<String>,
    pub required_bytes: u64,
}

/// Runs all preflight safety checks against `req`.
pub fn run_preflight(
    req: &PreflightRequest,
    process_checker: &dyn ProcessChecker,
    disk_checker: &dyn DiskSpaceChecker,
) -> AppResult<()> {
    if !req.game_root.is_dir() {
        return Err(AppError::NotFound {
            resource: format!("game directory {}", req.game_root.display()),
        });
    }

    if !req.process_names.is_empty() {
        if let Some(process) = process_checker.find_running_process(&req.process_names) {
            return Err(AppError::GameRunning { process });
        }
    }

    if req.required_bytes > 0 {
        for check_dir in [&req.game_root, &req.backup_dir] {
            if let Some(available) = disk_checker.available_bytes(check_dir) {
                if available < req.required_bytes {
                    return Err(AppError::InsufficientDiskSpace {
                        path: check_dir.display().to_string(),
                        required_bytes: req.required_bytes,
                        available_bytes: available,
                    });
                }
            }
        }
    }

    probe_write_permission(&req.game_root)?;
    Ok(())
}

fn probe_write_permission(dir: &Path) -> AppResult<()> {
    let probe = dir.join(format!(".kymod_write_probe.{}", std::process::id()));
    let open_res = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&probe);

    match open_res {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            Err(AppError::PermissionRequired {
                path: dir.display().to_string(),
            })
        }
        Err(err) => Err(AppError::io(
            format!("probing write permission in {}", dir.display()),
            err,
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    struct MockProcessChecker(Option<String>);
    impl ProcessChecker for MockProcessChecker {
        fn find_running_process(&self, _process_names: &[String]) -> Option<String> {
            self.0.clone()
        }
    }

    struct MockDiskSpaceChecker(Option<u64>);
    impl DiskSpaceChecker for MockDiskSpaceChecker {
        fn available_bytes(&self, _dir: &Path) -> Option<u64> {
            self.0
        }
    }

    #[test]
    fn blocks_when_game_process_is_running() {
        let tmp = tempdir().expect("tempdir");
        let req = PreflightRequest {
            game_root: tmp.path().to_path_buf(),
            backup_dir: tmp.path().join("backups"),
            process_names: vec!["Hades.exe".to_string()],
            required_bytes: 1024,
        };

        let err = run_preflight(
            &req,
            &MockProcessChecker(Some("Hades.exe".to_string())),
            &MockDiskSpaceChecker(Some(10_000_000)),
        )
        .expect_err("must block running process");
        assert_eq!(err.code(), "GAME_RUNNING");
    }

    #[test]
    fn blocks_when_disk_space_is_insufficient() {
        let tmp = tempdir().expect("tempdir");
        let req = PreflightRequest {
            game_root: tmp.path().to_path_buf(),
            backup_dir: tmp.path().join("backups"),
            process_names: vec![],
            required_bytes: 500_000_000,
        };

        let err = run_preflight(
            &req,
            &MockProcessChecker(None),
            &MockDiskSpaceChecker(Some(100_000_000)),
        )
        .expect_err("must block low disk space");
        assert_eq!(err.code(), "INSUFFICIENT_DISK_SPACE");
    }

    #[test]
    fn passes_when_clean_and_cleans_up_write_probe() {
        let tmp = tempdir().expect("tempdir");
        let req = PreflightRequest {
            game_root: tmp.path().to_path_buf(),
            backup_dir: tmp.path().join("backups"),
            process_names: vec!["Demo.exe".to_string()],
            required_bytes: 4096,
        };

        run_preflight(
            &req,
            &MockProcessChecker(None),
            &MockDiskSpaceChecker(Some(1_000_000)),
        )
        .expect("preflight passes");

        let leftover: Vec<_> = fs::read_dir(tmp.path())
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .collect();
        assert!(leftover.is_empty(), "write probe must be cleaned up");
    }

    #[test]
    fn parses_posix_df_output_and_matches_process_names_ci() {
        let sample = "Filesystem     1B-blocks        Used    Available Capacity Mounted on\n\
                      /dev/nvme0n1p2 500000000000 100000000000 400000000000      20% /\n";
        assert_eq!(parse_df_available_bytes(sample), Some(400_000_000_000));
        assert_eq!(
            match_process_name("deadcells.exe", &["DeadCells.exe".to_string()]),
            Some("DeadCells.exe".to_string())
        );
    }
}
