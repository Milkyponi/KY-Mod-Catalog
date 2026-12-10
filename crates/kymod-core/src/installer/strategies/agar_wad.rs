//! Native Rust streaming AGAR WAD v1.1 delta patcher (e.g., Danganronpa `dr1_data_us.wad`).
//!
//! Parses AGAR WAD headers + directory trees, backs up ONLY the original vanilla
//! entries being overridden into a compact deflated `agar_wad_backup.zip` alongside
//! `agar_wad_backup.json` (never duplicating gigabytes of untouched movies/audio),
//! streams untouched and override assets into an atomic `<wad>.kymod.tmp` repack
//! with a reconstructed hierarchical `dirs` table, verifies the live result, and
//! supports Restore Guarded vanilla restoration.

use crate::core::error::{AppError, AppResult};
use crate::core::hash::{sha256_file, HASH_BUFFER_SIZE};
use crate::core::models::{FileAction, InstalledFileRecord};
use crate::core::path_resolver::resolve_safe_path;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Expected 4-byte magic for AGAR WAD archives.
pub const AGAR_WAD_MAGIC: &[u8; 4] = b"AGAR";

/// Backup metadata filename stored inside `<backup_dir>/`.
pub const AGAR_WAD_BACKUP_META: &str = "agar_wad_backup.json";

/// Compact deflated vanilla delta archive stored inside `<backup_dir>/`.
pub const AGAR_WAD_BACKUP_ZIP: &str = "agar_wad_backup.zip";

/// Maximum permitted `extra` header blob length (16 MiB) to guard against corrupt files.
const MAX_EXTRA_LEN: usize = 16 * 1024 * 1024;

/// Maximum permitted UTF-8 string length in WAD headers (64 KiB).
const MAX_STRING_LEN: usize = 64 * 1024;

/// Maximum permitted file/dir count in WAD headers to guard against OOM on corrupt files.
const MAX_TABLE_COUNT: u32 = 2_000_000;

/// Streaming copy buffer size (4 MiB, matching `wad_tool.py`).
const STREAM_CHUNK_SIZE: usize = 4 * 1024 * 1024;

/// Single file entry inside an AGAR WAD file table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WadFileEntry {
    pub path: String,
    pub size: u64,
    pub offset: u64,
}

/// Single directory entry inside an AGAR WAD directory table.
///
/// Each child tuple is `(entry_name, entry_type)` where `1` = directory and `0` = file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WadDirEntry {
    pub path: String,
    pub entries: Vec<(String, u8)>,
}

/// Parsed AGAR WAD header metadata and data section base offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WadHeader {
    pub version: (u32, u32),
    pub extra: Vec<u8>,
    pub files: Vec<WadFileEntry>,
    pub dirs: Vec<WadDirEntry>,
    pub base_offset: u64,
}

/// Per-entry delta backup record stored in `agar_wad_backup.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgarWadBackupEntry {
    pub path: String,
    #[serde(default)]
    pub orig_size: Option<u64>,
    #[serde(default)]
    pub orig_sha256: Option<String>,
    pub was_new_file: bool,
    pub patched_size: u64,
    pub patched_sha256: String,
}

/// Compact delta backup metadata stored in `<backup_dir>/agar_wad_backup.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgarWadBackupMetadata {
    pub game_id: String,
    pub wad_relative_path: String,
    pub orig_wad_size: u64,
    pub patched_wad_size: u64,
    pub entries: Vec<AgarWadBackupEntry>,
}

/// Parses and validates an AGAR WAD header without reading the multi-GB data section.
pub fn read_wad_metadata(wad_path: &Path) -> AppResult<WadHeader> {
    let file = File::open(wad_path)
        .map_err(|err| AppError::io(format!("opening WAD {}", wad_path.display()), err))?;
    let file_size = file
        .metadata()
        .map_err(|err| AppError::io(format!("stat WAD {}", wad_path.display()), err))?
        .len();

    if file_size < 20 {
        return Err(AppError::PakFormat {
            path: wad_path.display().to_string(),
            reason: format!("WAD file too small ({file_size} bytes)"),
        });
    }

    let mut reader = BufReader::new(file);

    let mut magic = [0u8; 4];
    read_exact_wad(&mut reader, &mut magic, wad_path, "WAD magic")?;
    if &magic != AGAR_WAD_MAGIC {
        return Err(AppError::PakFormat {
            path: wad_path.display().to_string(),
            reason: format!("invalid AGAR WAD magic {magic:?}"),
        });
    }

    let v1 = read_u32_le(&mut reader, wad_path, "version major")?;
    let v2 = read_u32_le(&mut reader, wad_path, "version minor")?;

    let extra_len_u32 = read_u32_le(&mut reader, wad_path, "extra_len")?;
    let extra_len = usize::try_from(extra_len_u32).map_err(|_| AppError::PakFormat {
        path: wad_path.display().to_string(),
        reason: "extra_len exceeds platform usize".to_string(),
    })?;
    if extra_len > MAX_EXTRA_LEN || u64::from(extra_len_u32) > file_size {
        return Err(AppError::PakFormat {
            path: wad_path.display().to_string(),
            reason: format!("extra_len ({extra_len} bytes) exceeds allowed limit"),
        });
    }
    let mut extra = vec![0u8; extra_len];
    if extra_len > 0 {
        read_exact_wad(&mut reader, &mut extra, wad_path, "extra header bytes")?;
    }

    let file_count = read_u32_le(&mut reader, wad_path, "file_count")?;
    if file_count > MAX_TABLE_COUNT {
        return Err(AppError::PakFormat {
            path: wad_path.display().to_string(),
            reason: format!("file_count ({file_count}) exceeds safety limit"),
        });
    }

    let mut files = Vec::with_capacity(file_count.min(4096) as usize);
    for _ in 0..file_count {
        let path = read_utf8_norm_string(&mut reader, wad_path, "file path")?;
        let size = read_u64_le(&mut reader, wad_path, "file size")?;
        let offset = read_u64_le(&mut reader, wad_path, "file offset")?;
        files.push(WadFileEntry { path, size, offset });
    }

    let dir_count = read_u32_le(&mut reader, wad_path, "dir_count")?;
    if dir_count > MAX_TABLE_COUNT {
        return Err(AppError::PakFormat {
            path: wad_path.display().to_string(),
            reason: format!("dir_count ({dir_count}) exceeds safety limit"),
        });
    }

    let mut dirs = Vec::with_capacity(dir_count.min(1024) as usize);
    for _ in 0..dir_count {
        let dpath = read_utf8_norm_string(&mut reader, wad_path, "dir path")?;
        let ecnt = read_u32_le(&mut reader, wad_path, "dir entry count")?;
        if ecnt > MAX_TABLE_COUNT {
            return Err(AppError::PakFormat {
                path: wad_path.display().to_string(),
                reason: format!("dir '{dpath}' entry count ({ecnt}) exceeds safety limit"),
            });
        }
        let mut entries = Vec::with_capacity(ecnt.min(1024) as usize);
        for _ in 0..ecnt {
            let ename = read_utf8_norm_string(&mut reader, wad_path, "dir entry name")?;
            let mut etype_buf = [0u8; 1];
            read_exact_wad(&mut reader, &mut etype_buf, wad_path, "dir entry type")?;
            entries.push((ename, etype_buf[0]));
        }
        dirs.push(WadDirEntry {
            path: dpath,
            entries,
        });
    }

    let base_offset = reader
        .stream_position()
        .map_err(|err| AppError::io(format!("reading stream pos {}", wad_path.display()), err))?;

    for entry in &files {
        let end = base_offset
            .checked_add(entry.offset)
            .and_then(|start| start.checked_add(entry.size));
        match end {
            Some(end_pos) if end_pos <= file_size => {}
            _ => {
                return Err(AppError::PakFormat {
                    path: wad_path.display().to_string(),
                    reason: format!(
                        "entry '{}' (offset {}, size {}) exceeds WAD size ({file_size})",
                        entry.path, entry.offset, entry.size
                    ),
                });
            }
        }
    }

    Ok(WadHeader {
        version: (v1, v2),
        extra,
        files,
        dirs,
        base_offset,
    })
}

/// Validates that `wad_path` exists and is a structurally intact AGAR WAD archive.
pub fn inspect_wad_integrity(wad_path: &Path) -> AppResult<WadHeader> {
    if !wad_path.is_file() {
        return Err(AppError::PakFormat {
            path: wad_path.display().to_string(),
            reason: "target AGAR WAD file is missing".to_string(),
        });
    }
    read_wad_metadata(wad_path)
}

/// Reconstructs the complete hierarchical AGAR WAD directory table from `file_paths`.
///
/// Matches `wad_tool.py` exactly:
/// - Root directory `""` always comes first (depth `-1`), followed by subdirectories
///   sorted by `(slash_count, path)`.
/// - Within each directory, sorted subdirectories (`etype = 1`) precede sorted files (`etype = 0`).
pub fn build_dirs_from_files(file_paths: &[String]) -> Vec<WadDirEntry> {
    #[derive(Default)]
    struct DirNode {
        dirs: BTreeSet<String>,
        files: Vec<String>,
    }

    let mut tree: BTreeMap<String, DirNode> = BTreeMap::new();
    tree.insert(String::new(), DirNode::default());

    for raw_fp in file_paths {
        let fp = raw_fp.replace('\\', "/");
        let parts: Vec<&str> = fp.split('/').collect();
        if parts.is_empty() {
            continue;
        }

        let dir_depth = parts.len().saturating_sub(1);
        for i in 0..dir_depth {
            let pdir = parts[..i].join("/");
            let cdir = parts[i];
            tree.entry(pdir)
                .or_default()
                .dirs
                .insert(cdir.to_string());
        }

        let ldir = parts[..dir_depth].join("/");
        if let Some(fname) = parts.last() {
            tree.entry(ldir).or_default().files.push((*fname).to_string());
        }
    }

    let mut sorted_keys: Vec<String> = tree.keys().cloned().collect();
    sorted_keys.sort_by(|a, b| {
        let ka = if a.is_empty() {
            (-1i64, a.as_str())
        } else {
            (a.matches('/').count() as i64, a.as_str())
        };
        let kb = if b.is_empty() {
            (-1i64, b.as_str())
        } else {
            (b.matches('/').count() as i64, b.as_str())
        };
        ka.cmp(&kb)
    });

    let mut dirs_list = Vec::with_capacity(sorted_keys.len());
    for dpath in sorted_keys {
        if let Some(mut node) = tree.remove(&dpath) {
            node.files.sort();
            let mut entries = Vec::with_capacity(node.dirs.len() + node.files.len());
            for d in node.dirs {
                entries.push((d, 1u8));
            }
            for f in node.files {
                entries.push((f, 0u8));
            }
            dirs_list.push(WadDirEntry {
                path: dpath,
                entries,
            });
        }
    }

    dirs_list
}

/// Applies staged override files to an AGAR WAD archive using compact delta backup
/// (`agar_wad_backup.zip` + `agar_wad_backup.json`) and atomic 4 MiB streaming repack.
pub fn patch_agar_wad(
    game_id: &str,
    wad_relative_path: &str,
    wad_path: &Path,
    staging_dir: &Path,
    staged_rel_files: &[PathBuf],
    backup_dir: &Path,
) -> AppResult<Vec<InstalledFileRecord>> {
    if staged_rel_files.is_empty() {
        return Err(AppError::Validation {
            field: "staged_rel_files".to_string(),
            reason: "no staged override files provided for agar_wad_patch".to_string(),
        });
    }

    let header = read_wad_metadata(wad_path)?;
    let current_wad_size = fs::metadata(wad_path)
        .map_err(|err| AppError::io(format!("stat WAD {}", wad_path.display()), err))?
        .len();

    let mut override_files: BTreeMap<String, (PathBuf, u64, String)> = BTreeMap::new();
    for rel in staged_rel_files {
        let rel_norm = rel
            .to_string_lossy()
            .replace('\\', "/")
            .trim_start_matches('/')
            .to_string();
        if rel_norm.is_empty() {
            continue;
        }
        let full_path = resolve_safe_path(staging_dir, &rel_norm)?;
        let size = fs::metadata(&full_path)
            .map_err(|err| {
                AppError::io(format!("stat staged override {}", full_path.display()), err)
            })?
            .len();
        let sha = sha256_file(&full_path)?;
        override_files.insert(rel_norm, (full_path, size, sha));
    }

    if override_files.is_empty() {
        return Err(AppError::Validation {
            field: "staged_rel_files".to_string(),
            reason: "no valid override files resolved for agar_wad_patch".to_string(),
        });
    }

    let orig_entry_map: HashMap<&str, &WadFileEntry> = header
        .files
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();

    fs::create_dir_all(backup_dir).map_err(|err| {
        AppError::io(
            format!("creating WAD backup dir {}", backup_dir.display()),
            err,
        )
    })?;

    let backup_meta_path = backup_dir.join(AGAR_WAD_BACKUP_META);
    let backup_zip_path = backup_dir.join(AGAR_WAD_BACKUP_ZIP);

    let (orig_wad_size, backup_entries) = if backup_meta_path.is_file() {
        // Upgrade path (e.g., v1.0 -> v1.1): preserve every existing original vanilla
        // entry in agar_wad_backup.zip and append any newly overridden vanilla entries.
        let prev_meta = load_backup_metadata(&backup_meta_path)?;
        let mut merged_entries: BTreeMap<String, AgarWadBackupEntry> = prev_meta
            .entries
            .into_iter()
            .map(|e| (e.path.clone(), e))
            .collect();

        let mut new_vanilla_to_backup: Vec<(&str, &WadFileEntry)> = Vec::new();
        for rel_path in override_files.keys() {
            if !merged_entries.contains_key(rel_path) {
                if let Some(wad_entry) = orig_entry_map.get(rel_path.as_str()) {
                    new_vanilla_to_backup.push((rel_path.as_str(), *wad_entry));
                }
            }
        }

        let newly_backed_hashes = if !new_vanilla_to_backup.is_empty() || !backup_zip_path.is_file()
        {
            update_compact_backup_zip(
                wad_path,
                header.base_offset,
                &backup_zip_path,
                &new_vanilla_to_backup,
                true,
            )?
        } else {
            HashMap::new()
        };

        for (rel_path, (_, patched_size, patched_sha)) in &override_files {
            if let Some(existing) = merged_entries.get_mut(rel_path) {
                existing.patched_size = *patched_size;
                existing.patched_sha256 = patched_sha.clone();
            } else if let Some(wad_entry) = orig_entry_map.get(rel_path.as_str()) {
                let orig_sha = newly_backed_hashes.get(rel_path.as_str()).cloned();
                merged_entries.insert(
                    rel_path.clone(),
                    AgarWadBackupEntry {
                        path: rel_path.clone(),
                        orig_size: Some(wad_entry.size),
                        orig_sha256: orig_sha,
                        was_new_file: false,
                        patched_size: *patched_size,
                        patched_sha256: patched_sha.clone(),
                    },
                );
            } else {
                merged_entries.insert(
                    rel_path.clone(),
                    AgarWadBackupEntry {
                        path: rel_path.clone(),
                        orig_size: None,
                        orig_sha256: None,
                        was_new_file: true,
                        patched_size: *patched_size,
                        patched_sha256: patched_sha.clone(),
                    },
                );
            }
        }

        (
            prev_meta.orig_wad_size,
            merged_entries.into_values().collect::<Vec<_>>(),
        )
    } else {
        // Fresh install: back up ONLY the vanilla entries being overridden.
        let vanilla_to_backup: Vec<(&str, &WadFileEntry)> = override_files
            .keys()
            .filter_map(|rel_path| {
                orig_entry_map
                    .get(rel_path.as_str())
                    .map(|entry| (rel_path.as_str(), *entry))
            })
            .collect();

        let backed_hashes = update_compact_backup_zip(
            wad_path,
            header.base_offset,
            &backup_zip_path,
            &vanilla_to_backup,
            false,
        )?;

        let mut entries = Vec::with_capacity(override_files.len());
        for (rel_path, (_, patched_size, patched_sha)) in &override_files {
            if let Some(wad_entry) = orig_entry_map.get(rel_path.as_str()) {
                entries.push(AgarWadBackupEntry {
                    path: rel_path.clone(),
                    orig_size: Some(wad_entry.size),
                    orig_sha256: backed_hashes.get(rel_path.as_str()).cloned(),
                    was_new_file: false,
                    patched_size: *patched_size,
                    patched_sha256: patched_sha.clone(),
                });
            } else {
                entries.push(AgarWadBackupEntry {
                    path: rel_path.clone(),
                    orig_size: None,
                    orig_sha256: None,
                    was_new_file: true,
                    patched_size: *patched_size,
                    patched_sha256: patched_sha.clone(),
                });
            }
        }

        (current_wad_size, entries)
    };

    // Build streaming repack plan matching `wad_tool.py` layout byte-for-byte.
    enum PatchSource {
        OverrideFile { path: PathBuf, size: u64 },
        OriginalWad { offset: u64, size: u64 },
    }

    let mut new_files: Vec<WadFileEntry> =
        Vec::with_capacity(header.files.len() + override_files.len());
    let mut sources: Vec<PatchSource> = Vec::with_capacity(header.files.len() + override_files.len());
    let mut cur_offset: u64 = 0;

    for orig in &header.files {
        if let Some((ov_path, ov_size, _)) = override_files.get(&orig.path) {
            new_files.push(WadFileEntry {
                path: orig.path.clone(),
                size: *ov_size,
                offset: cur_offset,
            });
            sources.push(PatchSource::OverrideFile {
                path: ov_path.clone(),
                size: *ov_size,
            });
            cur_offset = cur_offset.checked_add(*ov_size).ok_or_else(|| AppError::PakFormat {
                path: wad_path.display().to_string(),
                reason: "repacked WAD data offset overflow".to_string(),
            })?;
        } else {
            new_files.push(WadFileEntry {
                path: orig.path.clone(),
                size: orig.size,
                offset: cur_offset,
            });
            sources.push(PatchSource::OriginalWad {
                offset: orig.offset,
                size: orig.size,
            });
            cur_offset = cur_offset.checked_add(orig.size).ok_or_else(|| AppError::PakFormat {
                path: wad_path.display().to_string(),
                reason: "repacked WAD data offset overflow".to_string(),
            })?;
        }
    }

    // Append brand-new files from override in sorted order.
    for (rel_path, (ov_path, ov_size, _)) in &override_files {
        if !orig_entry_map.contains_key(rel_path.as_str()) {
            new_files.push(WadFileEntry {
                path: rel_path.clone(),
                size: *ov_size,
                offset: cur_offset,
            });
            sources.push(PatchSource::OverrideFile {
                path: ov_path.clone(),
                size: *ov_size,
            });
            cur_offset = cur_offset.checked_add(*ov_size).ok_or_else(|| AppError::PakFormat {
                path: wad_path.display().to_string(),
                reason: "repacked WAD data offset overflow".to_string(),
            })?;
        }
    }

    let all_paths: Vec<String> = new_files.iter().map(|f| f.path.clone()).collect();
    let new_dirs = build_dirs_from_files(&all_paths);

    let tmp_path = sibling_tmp_wad_path(wad_path);
    let write_res = (|| -> AppResult<()> {
        let mut orig_file = File::open(wad_path)
            .map_err(|err| AppError::io(format!("opening WAD {}", wad_path.display()), err))?;
        let out_file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp_path)
            .map_err(|err| AppError::io(format!("creating tmp WAD {}", tmp_path.display()), err))?;
        let mut writer = BufWriter::with_capacity(STREAM_CHUNK_SIZE, out_file);

        write_wad_header_tables(&mut writer, header.version, &header.extra, &new_files, &new_dirs, &tmp_path)?;

        let mut buf = vec![0u8; STREAM_CHUNK_SIZE];
        for src in &sources {
            match src {
                PatchSource::OverrideFile { path, size } => {
                    let mut in_f = File::open(path).map_err(|err| {
                        AppError::io(format!("opening override {}", path.display()), err)
                    })?;
                    copy_exact_streaming(&mut in_f, &mut writer, *size, &mut buf, path)?;
                }
                PatchSource::OriginalWad { offset, size } => {
                    let abs_off = header.base_offset.checked_add(*offset).ok_or_else(|| {
                        AppError::PakFormat {
                            path: wad_path.display().to_string(),
                            reason: "WAD entry offset overflow during repack".to_string(),
                        }
                    })?;
                    orig_file.seek(SeekFrom::Start(abs_off)).map_err(|err| {
                        AppError::io(format!("seeking WAD {}", wad_path.display()), err)
                    })?;
                    copy_exact_streaming(&mut orig_file, &mut writer, *size, &mut buf, wad_path)?;
                }
            }
        }

        writer
            .flush()
            .map_err(|err| AppError::io(format!("flushing tmp WAD {}", tmp_path.display()), err))?;
        let inner = writer.into_inner().map_err(|err| {
            AppError::io(
                format!("finalizing tmp WAD {}", tmp_path.display()),
                err.into_error(),
            )
        })?;
        inner
            .sync_all()
            .map_err(|err| AppError::io(format!("syncing tmp WAD {}", tmp_path.display()), err))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    // Atomically swap <wad>.kymod.tmp into place.
    if let Err(err) = fs::rename(&tmp_path, wad_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::io(
            format!(
                "replacing WAD {} with {}",
                wad_path.display(),
                tmp_path.display()
            ),
            err,
        ));
    }

    // Round-trip verification on the live WAD.
    let verified_hdr = read_wad_metadata(wad_path)?;
    if verified_hdr.dirs.is_empty() {
        return Err(AppError::PakFormat {
            path: wad_path.display().to_string(),
            reason: "repacked WAD has empty directory table".to_string(),
        });
    }

    let mut verify_samples: Vec<(&str, u64, &str)> = Vec::new();
    if let Some((first_path, (_, first_sz, first_sha))) = override_files.iter().next() {
        verify_samples.push((first_path.as_str(), *first_sz, first_sha.as_str()));
    }
    if let Some((last_path, (_, last_sz, last_sha))) = override_files.iter().next_back() {
        if verify_samples.first().is_none_or(|(p, _, _)| *p != last_path.as_str()) {
            verify_samples.push((last_path.as_str(), *last_sz, last_sha.as_str()));
        }
    }
    verify_wad_entries(wad_path, &verified_hdr, &verify_samples)?;

    let patched_wad_size = fs::metadata(wad_path)
        .map_err(|err| AppError::io(format!("stat patched WAD {}", wad_path.display()), err))?
        .len();

    let backup_meta = AgarWadBackupMetadata {
        game_id: game_id.to_string(),
        wad_relative_path: wad_relative_path.to_string(),
        orig_wad_size,
        patched_wad_size,
        entries: backup_entries,
    };
    save_backup_metadata(&backup_meta_path, &backup_meta)?;

    let manifest_hash = compute_manifest_summary_hash(&backup_meta);
    Ok(vec![InstalledFileRecord {
        relative_path: wad_relative_path.to_string(),
        action: FileAction::Patched,
        original_sha256: None,
        installed_sha256: manifest_hash,
    }])
}

/// Restores an AGAR WAD archive back to its original vanilla state using
/// `<backup_dir>/agar_wad_backup.json` and `<backup_dir>/agar_wad_backup.zip`.
pub fn restore_agar_wad(
    wad_path: &Path,
    backup_dir: &Path,
    force_restore: bool,
) -> AppResult<()> {
    let backup_meta_path = backup_dir.join(AGAR_WAD_BACKUP_META);
    let backup_zip_path = backup_dir.join(AGAR_WAD_BACKUP_ZIP);

    let meta = load_backup_metadata(&backup_meta_path)?;

    if !wad_path.is_file() {
        return Err(AppError::NotFound {
            resource: format!("AGAR WAD archive {}", wad_path.display()),
        });
    }
    if !backup_zip_path.is_file() {
        return Err(AppError::NotFound {
            resource: format!("AGAR WAD backup archive {}", backup_zip_path.display()),
        });
    }

    let header = read_wad_metadata(wad_path)?;
    let current_wad_size = fs::metadata(wad_path)
        .map_err(|err| AppError::io(format!("stat WAD {}", wad_path.display()), err))?
        .len();

    // Anti-stale Restore Guard.
    if !force_restore {
        if current_wad_size != meta.patched_wad_size {
            return Err(AppError::StaleBackup {
                game_id: meta.game_id.clone(),
                reason: format!(
                    "WAD '{}' size changed since install (expected {}, found {}); game may have been updated",
                    meta.wad_relative_path, meta.patched_wad_size, current_wad_size
                ),
            });
        }

        let sample = select_guard_sample(&meta.entries);
        let sample_refs: Vec<(&str, u64, &str)> = sample
            .iter()
            .map(|e| (e.path.as_str(), e.patched_size, e.patched_sha256.as_str()))
            .collect();
        verify_wad_entries(wad_path, &header, &sample_refs).map_err(|err| {
            AppError::StaleBackup {
                game_id: meta.game_id.clone(),
                reason: format!(
                    "WAD '{}' was modified externally since install: {err}",
                    meta.wad_relative_path
                ),
            }
        })?;
    }

    // Open and validate backup zip before touching the live WAD.
    let zip_file = File::open(&backup_zip_path).map_err(|err| {
        AppError::io(
            format!("opening WAD backup zip {}", backup_zip_path.display()),
            err,
        )
    })?;
    let mut zip_archive = ZipArchive::new(zip_file).map_err(|err| AppError::ArchiveInvalid {
        path: backup_zip_path.display().to_string(),
        reason: format!("corrupt WAD backup zip: {err}"),
    })?;

    let backup_by_path: HashMap<&str, &AgarWadBackupEntry> = meta
        .entries
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();

    // Verify every non-new entry exists in backup zip with expected size.
    for entry in &meta.entries {
        if entry.was_new_file {
            continue;
        }
        let zf = zip_archive
            .by_name(&entry.path)
            .map_err(|err| AppError::ArchiveInvalid {
                path: backup_zip_path.display().to_string(),
                reason: format!("missing vanilla entry '{}' in backup zip: {err}", entry.path),
            })?;
        if let Some(expected_sz) = entry.orig_size {
            if zf.size() != expected_sz {
                return Err(AppError::ArchiveInvalid {
                    path: backup_zip_path.display().to_string(),
                    reason: format!(
                        "vanilla entry '{}' size mismatch in backup zip (expected {expected_sz}, found {})",
                        entry.path,
                        zf.size()
                    ),
                });
            }
        }
    }

    enum RestoreSource {
        BackupZip { path: String, size: u64 },
        CurrentWad { offset: u64, size: u64 },
    }

    let mut restored_files: Vec<WadFileEntry> = Vec::with_capacity(header.files.len());
    let mut restore_sources: Vec<RestoreSource> = Vec::with_capacity(header.files.len());
    let mut seen_restored: BTreeSet<String> = BTreeSet::new();
    let mut cur_offset: u64 = 0;

    for current in &header.files {
        if let Some(b_entry) = backup_by_path.get(current.path.as_str()) {
            if b_entry.was_new_file {
                // Mod-added file: drop during vanilla restore.
                continue;
            }
            let orig_size = b_entry.orig_size.ok_or_else(|| AppError::Serialization {
                detail: format!("backup metadata missing origSize for '{}'", b_entry.path),
            })?;
            restored_files.push(WadFileEntry {
                path: current.path.clone(),
                size: orig_size,
                offset: cur_offset,
            });
            restore_sources.push(RestoreSource::BackupZip {
                path: current.path.clone(),
                size: orig_size,
            });
            seen_restored.insert(current.path.clone());
            cur_offset = cur_offset.checked_add(orig_size).ok_or_else(|| AppError::PakFormat {
                path: wad_path.display().to_string(),
                reason: "restored WAD data offset overflow".to_string(),
            })?;
        } else {
            restored_files.push(WadFileEntry {
                path: current.path.clone(),
                size: current.size,
                offset: cur_offset,
            });
            restore_sources.push(RestoreSource::CurrentWad {
                offset: current.offset,
                size: current.size,
            });
            cur_offset = cur_offset.checked_add(current.size).ok_or_else(|| AppError::PakFormat {
                path: wad_path.display().to_string(),
                reason: "restored WAD data offset overflow".to_string(),
            })?;
        }
    }

    // If a previously backed-up vanilla file was somehow missing from the current WAD, restore it too.
    for b_entry in &meta.entries {
        if b_entry.was_new_file || seen_restored.contains(&b_entry.path) {
            continue;
        }
        let orig_size = b_entry.orig_size.ok_or_else(|| AppError::Serialization {
            detail: format!("backup metadata missing origSize for '{}'", b_entry.path),
        })?;
        restored_files.push(WadFileEntry {
            path: b_entry.path.clone(),
            size: orig_size,
            offset: cur_offset,
        });
        restore_sources.push(RestoreSource::BackupZip {
            path: b_entry.path.clone(),
            size: orig_size,
        });
        cur_offset = cur_offset.checked_add(orig_size).ok_or_else(|| AppError::PakFormat {
            path: wad_path.display().to_string(),
            reason: "restored WAD data offset overflow".to_string(),
        })?;
    }

    let all_paths: Vec<String> = restored_files.iter().map(|f| f.path.clone()).collect();
    let restored_dirs = build_dirs_from_files(&all_paths);

    let tmp_path = sibling_tmp_wad_path(wad_path);
    let write_res = (|| -> AppResult<()> {
        let mut live_file = File::open(wad_path)
            .map_err(|err| AppError::io(format!("opening WAD {}", wad_path.display()), err))?;
        let out_file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp_path)
            .map_err(|err| AppError::io(format!("creating tmp WAD {}", tmp_path.display()), err))?;
        let mut writer = BufWriter::with_capacity(STREAM_CHUNK_SIZE, out_file);

        write_wad_header_tables(
            &mut writer,
            header.version,
            &header.extra,
            &restored_files,
            &restored_dirs,
            &tmp_path,
        )?;

        let mut buf = vec![0u8; STREAM_CHUNK_SIZE];
        for src in &restore_sources {
            match src {
                RestoreSource::BackupZip { path, size } => {
                    let mut zf = zip_archive.by_name(path).map_err(|err| {
                        AppError::ArchiveInvalid {
                            path: backup_zip_path.display().to_string(),
                            reason: format!("reading vanilla entry '{path}' from backup zip: {err}"),
                        }
                    })?;
                    copy_exact_streaming(&mut zf, &mut writer, *size, &mut buf, &backup_zip_path)?;
                }
                RestoreSource::CurrentWad { offset, size } => {
                    let abs_off = header.base_offset.checked_add(*offset).ok_or_else(|| {
                        AppError::PakFormat {
                            path: wad_path.display().to_string(),
                            reason: "WAD entry offset overflow during restore".to_string(),
                        }
                    })?;
                    live_file.seek(SeekFrom::Start(abs_off)).map_err(|err| {
                        AppError::io(format!("seeking WAD {}", wad_path.display()), err)
                    })?;
                    copy_exact_streaming(&mut live_file, &mut writer, *size, &mut buf, wad_path)?;
                }
            }
        }

        writer
            .flush()
            .map_err(|err| AppError::io(format!("flushing tmp WAD {}", tmp_path.display()), err))?;
        let inner = writer.into_inner().map_err(|err| {
            AppError::io(
                format!("finalizing tmp WAD {}", tmp_path.display()),
                err.into_error(),
            )
        })?;
        inner
            .sync_all()
            .map_err(|err| AppError::io(format!("syncing tmp WAD {}", tmp_path.display()), err))?;
        Ok(())
    })();

    // Drop zip_archive before swapping/deleting backup files.
    drop(zip_archive);

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, wad_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::io(
            format!(
                "replacing WAD {} with restored {}",
                wad_path.display(),
                tmp_path.display()
            ),
            err,
        ));
    }

    // Round-trip verify EVERY restored vanilla entry SHA-256 and ensure new files are dropped.
    let verified_hdr = read_wad_metadata(wad_path)?;
    let mut expected_vanilla: Vec<(&str, u64, &str)> = Vec::new();
    for entry in &meta.entries {
        if entry.was_new_file {
            if verified_hdr.files.iter().any(|f| f.path == entry.path) {
                return Err(AppError::PakFormat {
                    path: wad_path.display().to_string(),
                    reason: format!(
                        "mod-added entry '{}' was still present after vanilla restore",
                        entry.path
                    ),
                });
            }
        } else if let (Some(sz), Some(sha)) = (entry.orig_size, entry.orig_sha256.as_deref()) {
            expected_vanilla.push((entry.path.as_str(), sz, sha));
        }
    }
    verify_wad_entries(wad_path, &verified_hdr, &expected_vanilla)?;

    // Clean up backup artifacts after verified restore.
    let _ = fs::remove_file(&backup_meta_path);
    let _ = fs::remove_file(&backup_zip_path);
    Ok(())
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn sibling_tmp_wad_path(wad_path: &Path) -> PathBuf {
    let mut os: OsString = wad_path.as_os_str().to_os_string();
    os.push(".kymod.tmp");
    PathBuf::from(os)
}

fn update_compact_backup_zip(
    wad_path: &Path,
    base_offset: u64,
    backup_zip_path: &Path,
    new_vanilla_entries: &[(&str, &WadFileEntry)],
    preserve_existing: bool,
) -> AppResult<HashMap<String, String>> {
    let tmp_zip_path = backup_zip_path.with_extension("zip.tmp");
    let mut new_hashes: HashMap<String, String> = HashMap::with_capacity(new_vanilla_entries.len());

    let build_res = (|| -> AppResult<()> {
        let out_file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp_zip_path)
            .map_err(|err| {
                AppError::io(
                    format!("creating tmp backup zip {}", tmp_zip_path.display()),
                    err,
                )
            })?;
        let mut zip_writer = ZipWriter::new(out_file);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

        let mut existing_names: BTreeSet<String> = BTreeSet::new();
        let mut buf = vec![0u8; HASH_BUFFER_SIZE];

        // Preserve every existing vanilla entry on upgrade.
        if preserve_existing && backup_zip_path.is_file() {
            let prev_file = File::open(backup_zip_path).map_err(|err| {
                AppError::io(
                    format!("opening existing backup zip {}", backup_zip_path.display()),
                    err,
                )
            })?;
            let mut prev_archive = ZipArchive::new(prev_file).map_err(|err| {
                AppError::ArchiveInvalid {
                    path: backup_zip_path.display().to_string(),
                    reason: format!("reading existing backup zip: {err}"),
                }
            })?;
            for i in 0..prev_archive.len() {
                let mut entry = prev_archive.by_index(i).map_err(|err| {
                    AppError::ArchiveInvalid {
                        path: backup_zip_path.display().to_string(),
                        reason: format!("reading backup zip entry #{i}: {err}"),
                    }
                })?;
                let name = entry.name().to_string();
                if entry.is_dir() {
                    continue;
                }
                zip_writer.start_file(&name, options).map_err(|err| {
                    AppError::ArchiveInvalid {
                        path: tmp_zip_path.display().to_string(),
                        reason: format!("starting preserved zip entry '{name}': {err}"),
                    }
                })?;
                copy_reader_to_writer(&mut entry, &mut zip_writer, &mut buf, backup_zip_path)?;
                existing_names.insert(name);
            }
        }

        // Stream each newly overridden vanilla entry from wad_path directly into zip + SHA-256.
        if !new_vanilla_entries.is_empty() {
            let mut wad_file = File::open(wad_path)
                .map_err(|err| AppError::io(format!("opening WAD {}", wad_path.display()), err))?;

            for (rel_path, wad_entry) in new_vanilla_entries {
                if existing_names.contains(*rel_path) {
                    continue;
                }
                let abs_off = base_offset.checked_add(wad_entry.offset).ok_or_else(|| {
                    AppError::PakFormat {
                        path: wad_path.display().to_string(),
                        reason: format!("offset overflow backing up '{rel_path}'"),
                    }
                })?;
                wad_file.seek(SeekFrom::Start(abs_off)).map_err(|err| {
                    AppError::io(format!("seeking WAD {}", wad_path.display()), err)
                })?;

                zip_writer.start_file(*rel_path, options).map_err(|err| {
                    AppError::ArchiveInvalid {
                        path: tmp_zip_path.display().to_string(),
                        reason: format!("starting backup zip entry '{rel_path}': {err}"),
                    }
                })?;

                let sha = copy_exact_and_hash(
                    &mut wad_file,
                    &mut zip_writer,
                    wad_entry.size,
                    &mut buf,
                    wad_path,
                )?;
                new_hashes.insert((*rel_path).to_string(), sha);
            }
        }

        let mut finished = zip_writer.finish().map_err(|err| AppError::ArchiveInvalid {
            path: tmp_zip_path.display().to_string(),
            reason: format!("finalizing backup zip: {err}"),
        })?;
        finished.flush().map_err(|err| {
            AppError::io(format!("flushing backup zip {}", tmp_zip_path.display()), err)
        })?;
        finished.sync_all().map_err(|err| {
            AppError::io(format!("syncing backup zip {}", tmp_zip_path.display()), err)
        })?;
        Ok(())
    })();

    if let Err(err) = build_res {
        let _ = fs::remove_file(&tmp_zip_path);
        return Err(err);
    }

    fs::rename(&tmp_zip_path, backup_zip_path).map_err(|err| {
        let _ = fs::remove_file(&tmp_zip_path);
        AppError::io(
            format!(
                "renaming backup zip {} -> {}",
                tmp_zip_path.display(),
                backup_zip_path.display()
            ),
            err,
        )
    })?;

    Ok(new_hashes)
}

fn write_wad_header_tables<W: Write>(
    writer: &mut W,
    version: (u32, u32),
    extra: &[u8],
    files: &[WadFileEntry],
    dirs: &[WadDirEntry],
    out_path: &Path,
) -> AppResult<()> {
    let extra_len = u32::try_from(extra.len()).map_err(|_| AppError::PakFormat {
        path: out_path.display().to_string(),
        reason: "WAD extra header exceeds u32::MAX".to_string(),
    })?;
    let file_count = u32::try_from(files.len()).map_err(|_| AppError::PakFormat {
        path: out_path.display().to_string(),
        reason: "WAD file count exceeds u32::MAX".to_string(),
    })?;
    let dir_count = u32::try_from(dirs.len()).map_err(|_| AppError::PakFormat {
        path: out_path.display().to_string(),
        reason: "WAD dir count exceeds u32::MAX".to_string(),
    })?;

    // 1. Header
    write_all_wad(writer, AGAR_WAD_MAGIC, out_path)?;
    write_all_wad(writer, &version.0.to_le_bytes(), out_path)?;
    write_all_wad(writer, &version.1.to_le_bytes(), out_path)?;
    write_all_wad(writer, &extra_len.to_le_bytes(), out_path)?;
    write_all_wad(writer, extra, out_path)?;

    // 2. Files table
    write_all_wad(writer, &file_count.to_le_bytes(), out_path)?;
    for f in files {
        let pb = f.path.as_bytes();
        let pb_len = u32::try_from(pb.len()).map_err(|_| AppError::PakFormat {
            path: out_path.display().to_string(),
            reason: format!("WAD file path '{}' exceeds u32::MAX", f.path),
        })?;
        write_all_wad(writer, &pb_len.to_le_bytes(), out_path)?;
        write_all_wad(writer, pb, out_path)?;
        write_all_wad(writer, &f.size.to_le_bytes(), out_path)?;
        write_all_wad(writer, &f.offset.to_le_bytes(), out_path)?;
    }

    // 3. Dirs table
    write_all_wad(writer, &dir_count.to_le_bytes(), out_path)?;
    for d in dirs {
        let dpb = d.path.as_bytes();
        let dpb_len = u32::try_from(dpb.len()).map_err(|_| AppError::PakFormat {
            path: out_path.display().to_string(),
            reason: format!("WAD dir path '{}' exceeds u32::MAX", d.path),
        })?;
        let ecnt = u32::try_from(d.entries.len()).map_err(|_| AppError::PakFormat {
            path: out_path.display().to_string(),
            reason: format!("WAD dir '{}' entry count exceeds u32::MAX", d.path),
        })?;
        write_all_wad(writer, &dpb_len.to_le_bytes(), out_path)?;
        write_all_wad(writer, dpb, out_path)?;
        write_all_wad(writer, &ecnt.to_le_bytes(), out_path)?;
        for (ename, etype) in &d.entries {
            let enb = ename.as_bytes();
            let enb_len = u32::try_from(enb.len()).map_err(|_| AppError::PakFormat {
                path: out_path.display().to_string(),
                reason: format!("WAD dir entry name '{ename}' exceeds u32::MAX"),
            })?;
            write_all_wad(writer, &enb_len.to_le_bytes(), out_path)?;
            write_all_wad(writer, enb, out_path)?;
            write_all_wad(writer, &[*etype], out_path)?;
        }
    }

    Ok(())
}

fn verify_wad_entries(
    wad_path: &Path,
    header: &WadHeader,
    expected: &[(&str, u64, &str)],
) -> AppResult<()> {
    if expected.is_empty() {
        return Ok(());
    }

    let index: HashMap<&str, &WadFileEntry> = header
        .files
        .iter()
        .map(|entry| (entry.path.as_str(), entry))
        .collect();

    let mut reader = File::open(wad_path)
        .map_err(|err| AppError::io(format!("opening WAD for verify {}", wad_path.display()), err))?;
    let mut buf = vec![0u8; HASH_BUFFER_SIZE];

    for (entry_path, expected_size, expected_sha) in expected {
        let actual = index.get(*entry_path).ok_or_else(|| AppError::PakFormat {
            path: wad_path.display().to_string(),
            reason: format!("entry '{entry_path}' missing in WAD table"),
        })?;
        if actual.size != *expected_size {
            return Err(AppError::PakFormat {
                path: wad_path.display().to_string(),
                reason: format!(
                    "entry '{entry_path}' size mismatch (expected {expected_size}, found {})",
                    actual.size
                ),
            });
        }
        let abs_off = header.base_offset.checked_add(actual.offset).ok_or_else(|| {
            AppError::PakFormat {
                path: wad_path.display().to_string(),
                reason: format!("entry '{entry_path}' offset overflow during verify"),
            }
        })?;
        reader.seek(SeekFrom::Start(abs_off)).map_err(|err| {
            AppError::io(format!("seeking WAD entry '{entry_path}'"), err)
        })?;
        let actual_sha = hash_exact_streaming(&mut reader, actual.size, &mut buf, wad_path)?;
        if !actual_sha.eq_ignore_ascii_case(expected_sha) {
            return Err(AppError::PakFormat {
                path: wad_path.display().to_string(),
                reason: format!(
                    "entry '{entry_path}' SHA-256 mismatch (expected {expected_sha}, actual {actual_sha})"
                ),
            });
        }
    }

    Ok(())
}

fn select_guard_sample(entries: &[AgarWadBackupEntry]) -> Vec<&AgarWadBackupEntry> {
    if entries.len() <= 8 {
        return entries.iter().collect();
    }
    let mut indices: BTreeSet<usize> = BTreeSet::new();
    indices.insert(0);
    indices.insert(entries.len() / 2);
    indices.insert(entries.len() - 1);
    let step = entries.len() / 8;
    if step > 0 {
        let mut idx = 0;
        while idx < entries.len() && indices.len() < 8 {
            indices.insert(idx);
            idx += step;
        }
    }
    indices.into_iter().map(|i| &entries[i]).collect()
}

fn compute_manifest_summary_hash(meta: &AgarWadBackupMetadata) -> String {
    let mut hasher = Sha256::new();
    hasher.update(meta.wad_relative_path.as_bytes());
    hasher.update(b"\0");
    hasher.update(meta.patched_wad_size.to_le_bytes());
    for entry in &meta.entries {
        hasher.update(entry.path.as_bytes());
        hasher.update(b"\0");
        hasher.update(entry.patched_size.to_le_bytes());
        hasher.update(entry.patched_sha256.as_bytes());
        hasher.update(b"\n");
    }
    encode_lower_hex(&hasher.finalize())
}

fn read_exact_wad<R: Read>(
    reader: &mut R,
    buf: &mut [u8],
    wad_path: &Path,
    label: &str,
) -> AppResult<()> {
    reader.read_exact(buf).map_err(|err| {
        if err.kind() == io::ErrorKind::UnexpectedEof {
            AppError::PakFormat {
                path: wad_path.display().to_string(),
                reason: format!("unexpected EOF while reading {label}"),
            }
        } else {
            AppError::io(format!("reading {label} from {}", wad_path.display()), err)
        }
    })
}

fn read_u32_le<R: Read>(reader: &mut R, wad_path: &Path, label: &str) -> AppResult<u32> {
    let mut buf = [0u8; 4];
    read_exact_wad(reader, &mut buf, wad_path, label)?;
    Ok(u32::from_le_bytes(buf))
}

fn read_u64_le<R: Read>(reader: &mut R, wad_path: &Path, label: &str) -> AppResult<u64> {
    let mut buf = [0u8; 8];
    read_exact_wad(reader, &mut buf, wad_path, label)?;
    Ok(u64::from_le_bytes(buf))
}

fn read_utf8_norm_string<R: Read>(
    reader: &mut R,
    wad_path: &Path,
    label: &str,
) -> AppResult<String> {
    let len_u32 = read_u32_le(reader, wad_path, label)?;
    let len = usize::try_from(len_u32).map_err(|_| AppError::PakFormat {
        path: wad_path.display().to_string(),
        reason: format!("{label} length exceeds platform usize"),
    })?;
    if len > MAX_STRING_LEN {
        return Err(AppError::PakFormat {
            path: wad_path.display().to_string(),
            reason: format!("{label} length ({len}) exceeds safety limit"),
        });
    }
    let mut bytes = vec![0u8; len];
    if len > 0 {
        read_exact_wad(reader, &mut bytes, wad_path, label)?;
    }
    let text = String::from_utf8(bytes).map_err(|err| AppError::PakFormat {
        path: wad_path.display().to_string(),
        reason: format!("invalid UTF-8 in {label}: {err}"),
    })?;
    Ok(text.replace('\\', "/"))
}

fn write_all_wad<W: Write>(writer: &mut W, data: &[u8], out_path: &Path) -> AppResult<()> {
    writer
        .write_all(data)
        .map_err(|err| AppError::io(format!("writing WAD {}", out_path.display()), err))
}

fn copy_exact_streaming<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    total_bytes: u64,
    buf: &mut [u8],
    src_path: &Path,
) -> AppResult<()> {
    let mut remaining = total_bytes;
    while remaining > 0 {
        let to_read = remaining.min(buf.len() as u64) as usize;
        let n = reader
            .read(&mut buf[..to_read])
            .map_err(|err| AppError::io(format!("reading {}", src_path.display()), err))?;
        if n == 0 {
            return Err(AppError::PakFormat {
                path: src_path.display().to_string(),
                reason: format!("unexpected EOF with {remaining} bytes remaining"),
            });
        }
        writer
            .write_all(&buf[..n])
            .map_err(|err| AppError::io("writing WAD stream", err))?;
        remaining -= n as u64;
    }
    Ok(())
}

fn copy_exact_and_hash<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    total_bytes: u64,
    buf: &mut [u8],
    src_path: &Path,
) -> AppResult<String> {
    let mut hasher = Sha256::new();
    let mut remaining = total_bytes;
    while remaining > 0 {
        let to_read = remaining.min(buf.len() as u64) as usize;
        let n = reader
            .read(&mut buf[..to_read])
            .map_err(|err| AppError::io(format!("reading {}", src_path.display()), err))?;
        if n == 0 {
            return Err(AppError::PakFormat {
                path: src_path.display().to_string(),
                reason: format!("unexpected EOF while backing up ({remaining} bytes left)"),
            });
        }
        hasher.update(&buf[..n]);
        writer
            .write_all(&buf[..n])
            .map_err(|err| AppError::io("writing backup zip entry", err))?;
        remaining -= n as u64;
    }
    Ok(encode_lower_hex(&hasher.finalize()))
}

fn hash_exact_streaming<R: Read>(
    reader: &mut R,
    total_bytes: u64,
    buf: &mut [u8],
    src_path: &Path,
) -> AppResult<String> {
    let mut hasher = Sha256::new();
    let mut remaining = total_bytes;
    while remaining > 0 {
        let to_read = remaining.min(buf.len() as u64) as usize;
        let n = reader
            .read(&mut buf[..to_read])
            .map_err(|err| AppError::io(format!("reading {}", src_path.display()), err))?;
        if n == 0 {
            return Err(AppError::PakFormat {
                path: src_path.display().to_string(),
                reason: format!("unexpected EOF during SHA-256 verification ({remaining} bytes left)"),
            });
        }
        hasher.update(&buf[..n]);
        remaining -= n as u64;
    }
    Ok(encode_lower_hex(&hasher.finalize()))
}

fn copy_reader_to_writer<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    buf: &mut [u8],
    src_path: &Path,
) -> AppResult<()> {
    loop {
        let n = reader
            .read(buf)
            .map_err(|err| AppError::io(format!("reading {}", src_path.display()), err))?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .map_err(|err| AppError::io("writing backup zip stream", err))?;
    }
    Ok(())
}

fn encode_lower_hex(bytes: &[u8]) -> String {
    const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX_DIGITS[(byte >> 4) as usize] as char);
        out.push(HEX_DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

fn load_backup_metadata(path: &Path) -> AppResult<AgarWadBackupMetadata> {
    let bytes = fs::read(path)
        .map_err(|err| AppError::io(format!("reading WAD backup {}", path.display()), err))?;
    serde_json::from_slice(&bytes).map_err(|err| AppError::Serialization {
        detail: format!("parsing WAD backup {}: {err}", path.display()),
    })
}

fn save_backup_metadata(path: &Path, meta: &AgarWadBackupMetadata) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| {
            AppError::io(format!("creating WAD backup dir {}", parent.display()), err)
        })?;
    }
    let mut bytes = serde_json::to_vec_pretty(meta).map_err(|err| AppError::Serialization {
        detail: err.to_string(),
    })?;
    bytes.push(b'\n');

    let tmp = path.with_extension("json.tmp");
    {
        let mut f = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)
            .map_err(|err| AppError::io(format!("creating {}", tmp.display()), err))?;
        f.write_all(&bytes)
            .map_err(|err| AppError::io(format!("writing {}", tmp.display()), err))?;
        f.flush()
            .map_err(|err| AppError::io(format!("flushing {}", tmp.display()), err))?;
        f.sync_all()
            .map_err(|err| AppError::io(format!("syncing {}", tmp.display()), err))?;
    }
    fs::rename(&tmp, path).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        AppError::io(
            format!("renaming {} -> {}", tmp.display(), path.display()),
            err,
        )
    })
}

#[cfg(test)]
pub(crate) mod test_helpers {
    use super::*;

    /// Builds a valid synthetic AGAR WAD v1.1 archive containing the supplied
    /// `(relative_path, payload)` pairs with a full reconstructed `dirs` table.
    pub fn build_synthetic_wad(wad_path: &Path, entries: &[(&str, &[u8])]) {
        let mut file_entries = Vec::with_capacity(entries.len());
        let mut cur_offset = 0u64;
        for (path, payload) in entries {
            let norm = path.replace('\\', "/");
            let size = payload.len() as u64;
            file_entries.push(WadFileEntry {
                path: norm,
                size,
                offset: cur_offset,
            });
            cur_offset += size;
        }
        let all_paths: Vec<String> = file_entries.iter().map(|f| f.path.clone()).collect();
        let dirs = build_dirs_from_files(&all_paths);

        let mut out = File::create(wad_path).expect("create synthetic wad");
        write_wad_header_tables(&mut out, (1, 1), b"EX01", &file_entries, &dirs, wad_path)
            .expect("write synthetic wad header");
        for (_, payload) in entries {
            out.write_all(payload).expect("write synthetic wad payload");
        }
        out.flush().expect("flush synthetic wad");
    }

    /// Reads an entry's raw bytes from an AGAR WAD archive for test assertions.
    pub fn read_wad_entry_bytes(wad_path: &Path, entry_path: &str) -> Option<Vec<u8>> {
        let hdr = read_wad_metadata(wad_path).expect("read wad metadata");
        let entry = hdr.files.iter().find(|f| f.path == entry_path)?;
        let mut f = File::open(wad_path).expect("open wad");
        f.seek(SeekFrom::Start(hdr.base_offset + entry.offset))
            .expect("seek entry");
        let mut buf = vec![0u8; entry.size as usize];
        f.read_exact(&mut buf).expect("read entry");
        Some(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::test_helpers::{build_synthetic_wad, read_wad_entry_bytes};
    use super::*;
    use crate::core::hash::sha256_file;
    use tempfile::tempdir;

    #[test]
    fn read_wad_metadata_parses_valid_and_rejects_corrupt_archives() {
        let tmp = tempdir().expect("tempdir");
        let wad_path = tmp.path().join("dr1_data_us.wad");
        build_synthetic_wad(
            &wad_path,
            &[
                ("Dr1/data/us/script/e00.lin", b"VANILLA_E00"),
                ("Dr1/data/us/movie/intro.usm", b"BIG_UNTOUCHED_MOVIE"),
            ],
        );

        let hdr = read_wad_metadata(&wad_path).expect("parse valid wad");
        assert_eq!(hdr.version, (1, 1));
        assert_eq!(hdr.extra, b"EX01");
        assert_eq!(hdr.files.len(), 2);
        assert!(hdr.dirs.len() >= 4);

        // Bad magic rejected
        let bad_magic = tmp.path().join("bad_magic.wad");
        fs::write(&bad_magic, b"NOPE01234567890123456789").expect("write bad magic");
        let err = read_wad_metadata(&bad_magic).expect_err("must reject bad magic");
        assert_eq!(err.code(), "PAK_FORMAT_ERROR");

        // Truncated data section rejected
        let trunc = tmp.path().join("trunc.wad");
        let mut raw = fs::read(&wad_path).expect("read valid");
        raw.truncate(raw.len() - 5);
        fs::write(&trunc, raw).expect("write truncated");
        let err_trunc = read_wad_metadata(&trunc).expect_err("must reject truncated wad");
        assert_eq!(err_trunc.code(), "PAK_FORMAT_ERROR");
    }

    #[test]
    fn build_dirs_from_files_matches_hierarchical_ordering() {
        let paths = vec![
            "Dr1/data/us/script/e01.lin".to_string(),
            "Dr1/data/us/script/e00.lin".to_string(),
            "Dr1/data/all/font.tga".to_string(),
            "root.txt".to_string(),
        ];

        let dirs = build_dirs_from_files(&paths);
        let dir_paths: Vec<&str> = dirs.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(
            dir_paths,
            vec![
                "",
                "Dr1",
                "Dr1/data",
                "Dr1/data/all",
                "Dr1/data/us",
                "Dr1/data/us/script",
            ]
        );

        // Root directory has subdir "Dr1" (type 1) before file "root.txt" (type 0).
        assert_eq!(
            dirs[0].entries,
            vec![("Dr1".to_string(), 1), ("root.txt".to_string(), 0)]
        );
        // Leaf directory has files sorted lexicographically.
        assert_eq!(
            dirs[5].entries,
            vec![("e00.lin".to_string(), 0), ("e01.lin".to_string(), 0)]
        );
    }

    #[test]
    fn patch_upgrade_and_restore_agar_wad_uses_compact_backup_and_restores_exact_bytes() {
        let tmp = tempdir().expect("tempdir");
        let wad_path = tmp.path().join("dr1_data_us.wad");
        let backup_dir = tmp.path().join("backups/danganronpa-thh");
        let stage_v1 = tmp.path().join("stage_v1");
        let stage_v2 = tmp.path().join("stage_v2");

        let huge_untouched = vec![0xABu8; 64 * 1024];
        build_synthetic_wad(
            &wad_path,
            &[
                ("Dr1/data/us/script/e00.lin", b"VANILLA_E00_SCRIPT"),
                ("Dr1/data/us/script/e01.lin", b"VANILLA_E01_SCRIPT"),
                ("Dr1/data/us/movie/opening.usm", &huge_untouched),
            ],
        );
        let orig_wad_sha = sha256_file(&wad_path).expect("orig sha");

        // Stage v1.0: overrides e00.lin AND adds a brand new file extra_id.dat
        let v1_e00 = stage_v1.join("Dr1/data/us/script/e00.lin");
        let v1_new = stage_v1.join("Dr1/data/us/extra_id.dat");
        fs::create_dir_all(v1_e00.parent().expect("parent")).expect("mkdir");
        fs::write(&v1_e00, b"INDO_V1_E00_LONGER_TRANSLATION").expect("write v1 e00");
        fs::write(&v1_new, b"NEW_MOD_FONT_TABLE").expect("write v1 new");

        let recs_v1 = patch_agar_wad(
            "danganronpa-thh",
            "dr1_data_us.wad",
            &wad_path,
            &stage_v1,
            &[
                PathBuf::from("Dr1/data/us/script/e00.lin"),
                PathBuf::from("Dr1/data/us/extra_id.dat"),
            ],
            &backup_dir,
        )
        .expect("patch v1");
        assert_eq!(recs_v1.len(), 1);
        assert_eq!(recs_v1[0].action, FileAction::Patched);
        assert_eq!(recs_v1[0].relative_path, "dr1_data_us.wad");

        // Verify compact backup zip contains ONLY e00.lin (NEVER the 64 KiB untouched movie!)
        let zf = File::open(backup_dir.join(AGAR_WAD_BACKUP_ZIP)).expect("open backup zip");
        let mut za = ZipArchive::new(zf).expect("parse backup zip");
        assert_eq!(za.len(), 1);
        let mut backed_e00 = Vec::new();
        za.by_name("Dr1/data/us/script/e00.lin")
            .expect("e00 in backup zip")
            .read_to_end(&mut backed_e00)
            .expect("read backed e00");
        assert_eq!(backed_e00, b"VANILLA_E00_SCRIPT");
        assert!(za.by_name("Dr1/data/us/movie/opening.usm").is_err());
        drop(za);

        // Verify live patched WAD has updated e00, added extra_id.dat, and intact movie
        assert_eq!(
            read_wad_entry_bytes(&wad_path, "Dr1/data/us/script/e00.lin").as_deref(),
            Some(&b"INDO_V1_E00_LONGER_TRANSLATION"[..])
        );
        assert_eq!(
            read_wad_entry_bytes(&wad_path, "Dr1/data/us/extra_id.dat").as_deref(),
            Some(&b"NEW_MOD_FONT_TABLE"[..])
        );
        assert_eq!(
            read_wad_entry_bytes(&wad_path, "Dr1/data/us/movie/opening.usm").as_deref(),
            Some(huge_untouched.as_slice())
        );

        // Upgrade v1.0 -> v1.1: updates e00.lin again AND newly overrides e01.lin
        let v2_e00 = stage_v2.join("Dr1/data/us/script/e00.lin");
        let v2_e01 = stage_v2.join("Dr1/data/us/script/e01.lin");
        fs::create_dir_all(v2_e00.parent().expect("parent")).expect("mkdir v2");
        fs::write(&v2_e00, b"INDO_V2_E00").expect("write v2 e00");
        fs::write(&v2_e01, b"INDO_V2_E01").expect("write v2 e01");

        patch_agar_wad(
            "danganronpa-thh",
            "dr1_data_us.wad",
            &wad_path,
            &stage_v2,
            &[
                PathBuf::from("Dr1/data/us/script/e00.lin"),
                PathBuf::from("Dr1/data/us/script/e01.lin"),
            ],
            &backup_dir,
        )
        .expect("patch v2");

        // Verify backup zip preserved original vanilla e00 AND added original vanilla e01
        let zf2 = File::open(backup_dir.join(AGAR_WAD_BACKUP_ZIP)).expect("open backup zip v2");
        let mut za2 = ZipArchive::new(zf2).expect("parse backup zip v2");
        assert_eq!(za2.len(), 2);
        let mut b0 = Vec::new();
        za2.by_name("Dr1/data/us/script/e00.lin")
            .expect("e00 preserved")
            .read_to_end(&mut b0)
            .expect("read b0");
        assert_eq!(b0, b"VANILLA_E00_SCRIPT");
        let mut b1 = Vec::new();
        za2.by_name("Dr1/data/us/script/e01.lin")
            .expect("e01 added")
            .read_to_end(&mut b1)
            .expect("read b1");
        assert_eq!(b1, b"VANILLA_E01_SCRIPT");
        drop(za2);

        // Restore vanilla -> exact original bytes restored, mod-added file dropped, backups cleaned!
        restore_agar_wad(&wad_path, &backup_dir, false).expect("restore vanilla");
        assert!(!backup_dir.join(AGAR_WAD_BACKUP_META).exists());
        assert!(!backup_dir.join(AGAR_WAD_BACKUP_ZIP).exists());
        assert_eq!(
            read_wad_entry_bytes(&wad_path, "Dr1/data/us/script/e00.lin").as_deref(),
            Some(&b"VANILLA_E00_SCRIPT"[..])
        );
        assert_eq!(
            read_wad_entry_bytes(&wad_path, "Dr1/data/us/script/e01.lin").as_deref(),
            Some(&b"VANILLA_E01_SCRIPT"[..])
        );
        assert!(read_wad_entry_bytes(&wad_path, "Dr1/data/us/extra_id.dat").is_none());
        assert_eq!(
            sha256_file(&wad_path).expect("restored wad sha"),
            orig_wad_sha,
            "restored WAD should match original vanilla archive bit-for-bit"
        );
    }

    #[test]
    fn restore_agar_wad_blocks_with_stale_backup_when_modified_externally() {
        let tmp = tempdir().expect("tempdir");
        let wad_path = tmp.path().join("dr1_data_us.wad");
        let backup_dir = tmp.path().join("backups/dr1");
        let stage = tmp.path().join("stage");

        build_synthetic_wad(&wad_path, &[("Dr1/data/us/script/e00.lin", b"VANILLA")]);
        let staged_e00 = stage.join("Dr1/data/us/script/e00.lin");
        fs::create_dir_all(staged_e00.parent().expect("parent")).expect("mkdir");
        fs::write(&staged_e00, b"MOD_V1").expect("write mod");

        patch_agar_wad(
            "danganronpa-thh",
            "dr1_data_us.wad",
            &wad_path,
            &stage,
            &[PathBuf::from("Dr1/data/us/script/e00.lin")],
            &backup_dir,
        )
        .expect("patch");

        // Simulate Steam verifying/updating the WAD externally (different size)
        build_synthetic_wad(
            &wad_path,
            &[("Dr1/data/us/script/e00.lin", b"STEAM_UPDATED_CONTENT")],
        );

        let err = restore_agar_wad(&wad_path, &backup_dir, false)
            .expect_err("must block stale restore");
        assert_eq!(err.code(), "STALE_BACKUP");
    }
}
