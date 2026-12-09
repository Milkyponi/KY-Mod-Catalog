//! Atomic file transaction journal with guaranteed auto-rollback on error.

use crate::core::error::{AppError, AppResult};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TX_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
enum TxAction {
    CreatedDir(PathBuf),
    CreatedFile(PathBuf),
    ReplacedFile {
        target: PathBuf,
        saved_copy: PathBuf,
    },
}

/// Tracks filesystem mutations during a mod installation and automatically
/// rolls them back in reverse order if dropped without calling `commit()`.
#[derive(Debug)]
pub struct FileTransaction {
    tx_dir: PathBuf,
    actions: Vec<TxAction>,
    snapshot_seq: u64,
    finished: bool,
}

impl FileTransaction {
    /// Creates a new transaction with a private snapshot directory inside `tx_root`.
    pub fn new(tx_root: &Path) -> AppResult<Self> {
        let seq = TX_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tx_dir = tx_root.join(format!(".kymod_tx_{}_{}", std::process::id(), seq));
        fs::create_dir_all(&tx_dir).map_err(|err| {
            AppError::io(
                format!("creating transaction dir {}", tx_dir.display()),
                err,
            )
        })?;

        Ok(Self {
            tx_dir,
            actions: Vec::new(),
            snapshot_seq: 0,
            finished: false,
        })
    }

    /// Creates `dir` (and any missing parents), recording each newly created
    /// directory so rollback can remove empty directories cleanly.
    pub fn ensure_dir(&mut self, dir: &Path) -> AppResult<()> {
        if dir.is_dir() {
            return Ok(());
        }

        let mut missing = Vec::new();
        let mut cur = dir;
        while !cur.exists() {
            missing.push(cur.to_path_buf());
            match cur.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => cur = parent,
                _ => break,
            }
        }

        for to_create in missing.into_iter().rev() {
            match fs::create_dir(&to_create) {
                Ok(()) => self.actions.push(TxAction::CreatedDir(to_create)),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => {
                    return Err(AppError::io(
                        format!("creating directory {}", to_create.display()),
                        err,
                    ));
                }
            }
        }

        Ok(())
    }

    /// Installs a new file from `staging_file` to `target_path` (which must not
    /// already exist; use `apply_file_replace` if overwriting).
    pub fn apply_file_add(&mut self, staging_file: &Path, target_path: &Path) -> AppResult<()> {
        if let Some(parent) = target_path.parent() {
            self.ensure_dir(parent)?;
        }

        atomic_install_file(staging_file, target_path)?;
        self.actions
            .push(TxAction::CreatedFile(target_path.to_path_buf()));
        Ok(())
    }

    /// Replaces an existing `target_path` with `staging_file`, saving a pre-tx
    /// snapshot first so rollback restores the exact original bytes.
    ///
    /// If `target_path` does not yet exist, behaves like `apply_file_add`.
    pub fn apply_file_replace(
        &mut self,
        staging_file: &Path,
        target_path: &Path,
    ) -> AppResult<()> {
        if !target_path.exists() {
            return self.apply_file_add(staging_file, target_path);
        }

        let saved_copy = self.tx_dir.join(format!("snap_{}", self.snapshot_seq));
        self.snapshot_seq += 1;

        copy_file_synced(target_path, &saved_copy)?;
        self.actions.push(TxAction::ReplacedFile {
            target: target_path.to_path_buf(),
            saved_copy,
        });

        atomic_install_file(staging_file, target_path)?;
        Ok(())
    }

    /// Commits the transaction and cleans up temporary pre-transaction snapshots.
    pub fn commit(mut self) -> AppResult<()> {
        self.finished = true;
        self.actions.clear();
        let _ = fs::remove_dir_all(&self.tx_dir);
        Ok(())
    }

    /// Explicitly rolls back all recorded mutations in reverse order.
    pub fn rollback(mut self) -> AppResult<()> {
        self.rollback_inner()
    }

    fn rollback_inner(&mut self) -> AppResult<()> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;

        let mut first_err: Option<AppError> = None;

        for action in self.actions.drain(..).rev() {
            let res = match action {
                TxAction::ReplacedFile { target, saved_copy } => {
                    atomic_install_file(&saved_copy, &target)
                }
                TxAction::CreatedFile(path) => match fs::remove_file(&path) {
                    Ok(()) => Ok(()),
                    Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
                    Err(err) => Err(AppError::io(
                        format!("rolling back created file {}", path.display()),
                        err,
                    )),
                },
                TxAction::CreatedDir(dir) => {
                    // Remove only if empty; non-empty dirs are intentionally preserved.
                    let _ = fs::remove_dir(&dir);
                    Ok(())
                }
            };

            if let Err(err) = res {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }

        let _ = fs::remove_dir_all(&self.tx_dir);

        if let Some(err) = first_err {
            Err(err)
        } else {
            Ok(())
        }
    }
}

impl Drop for FileTransaction {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.rollback_inner();
        }
    }
}

/// Copies `src` to `dest` via a sibling `.tmp` file + `sync_all` + `rename`,
/// falling back to a direct synced write if rename fails (e.g., cross-device or
/// locked Windows handle).
pub(crate) fn atomic_install_file(src: &Path, dest: &Path) -> AppResult<()> {
    let parent = dest.parent().ok_or_else(|| AppError::InvalidPath {
        path: dest.display().to_string(),
        reason: "target file has no parent directory".to_string(),
    })?;

    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent).map_err(|err| {
            AppError::io(format!("creating parent dir {}", parent.display()), err)
        })?;
    }

    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("target");
    let seq = TX_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{file_name}.kymod.{}.{seq}.tmp", std::process::id()));

    copy_file_synced(src, &tmp)?;

    if let Err(rename_err) = fs::rename(&tmp, dest) {
        let fallback = copy_file_synced(src, dest);
        let _ = fs::remove_file(&tmp);
        fallback.map_err(|_| {
            AppError::io(
                format!(
                    "atomic rename {} -> {} failed (and fallback copy failed)",
                    tmp.display(),
                    dest.display()
                ),
                rename_err,
            )
        })?;
    }

    Ok(())
}

/// Copies `src` to `dest` and calls `sync_all()` on the destination file.
pub(crate) fn copy_file_synced(src: &Path, dest: &Path) -> AppResult<()> {
    let mut reader = File::open(src)
        .map_err(|err| AppError::io(format!("opening source file {}", src.display()), err))?;
    let mut writer = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dest)
        .map_err(|err| AppError::io(format!("opening destination file {}", dest.display()), err))?;

    io::copy(&mut reader, &mut writer).map_err(|err| {
        AppError::io(
            format!("copying {} -> {}", src.display(), dest.display()),
            err,
        )
    })?;
    writer
        .sync_all()
        .map_err(|err| AppError::io(format!("syncing {}", dest.display()), err))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn rollback_restores_replaced_files_and_removes_added_files() {
        let tmp = tempdir().expect("tempdir");
        let game_dir = tmp.path().join("game");
        let staging = tmp.path().join("staging");
        let tx_root = tmp.path().join("tx");

        fs::create_dir_all(game_dir.join("sub")).expect("mkdir game");
        fs::create_dir_all(&staging).expect("mkdir staging");

        let file1 = game_dir.join("sub/file1.bin");
        let file2 = game_dir.join("new_dir/file2.bin");
        fs::write(&file1, b"ORIGINAL_BYTES_1").expect("write orig 1");

        let staged1 = staging.join("file1.bin");
        let staged2 = staging.join("file2.bin");
        let missing_staged3 = staging.join("does_not_exist.bin");
        fs::write(&staged1, b"MODDED_BYTES_1").expect("write staged 1");
        fs::write(&staged2, b"ADDED_MOD_2").expect("write staged 2");

        {
            let mut tx = FileTransaction::new(&tx_root).expect("tx new");
            tx.apply_file_replace(&staged1, &file1)
                .expect("replace file1");
            tx.apply_file_add(&staged2, &file2).expect("add file2");

            // Confirm mid-transaction state has new files on disk.
            assert_eq!(fs::read(&file1).expect("read 1"), b"MODDED_BYTES_1");
            assert_eq!(fs::read(&file2).expect("read 2"), b"ADDED_MOD_2");

            // Simulate failure on file #3 -> drop triggers automatic rollback.
            let err = tx
                .apply_file_replace(&missing_staged3, &game_dir.join("file3.bin"))
                .expect_err("missing staging file must fail");
            assert_eq!(err.code(), "IO_ERROR");
        }

        // After drop, file1 must have exact original bytes and file2/new_dir must be gone!
        assert_eq!(
            fs::read(&file1).expect("read rolled back 1"),
            b"ORIGINAL_BYTES_1"
        );
        assert!(!file2.exists());
        assert!(!game_dir.join("new_dir").exists());
    }
}
