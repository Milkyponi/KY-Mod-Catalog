//! Native Rust streaming Heaps PAK v1 patcher (e.g., Dead Cells `res.pak`).
//!
//! Appends patched payloads to EOF, updates entry offsets/sizes/Adler-32
//! checksums and `data_size` in place, stores only tiny JSON backup metadata
//! (~500 bytes instead of duplicating a 2+ GB `res.pak`), and restores
//! bit-for-bit identically by reverting header metadata + `set_len`.

use crate::core::error::{AppError, AppResult};
use crate::core::hash::sha256_bytes;
use crate::core::models::{FileAction, InstalledFileRecord};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Expected 4-byte magic for Heaps PAK v1 archives.
pub const PAK_V1_MAGIC: &[u8; 4] = b"PAK\x01";

/// Expected 4-byte trailing marker at the end of the PAK header.
pub const PAK_DATA_MARKER: &[u8; 4] = b"DATA";

/// Signed 32-bit offset guard matching `patch_res_pak.py`.
const I32_OFFSET_LIMIT: u64 = 0x7FFF_FFFF;

/// Backup metadata filename stored inside `<backup_dir>/`.
pub const HEAPS_PAK_BACKUP_FILENAME: &str = "heaps_pak_backup.json";

/// Pure Rust Adler-32 checksum (RFC 1950), matching `zlib.adler32(data) & 0xFFFFFFFF`.
pub fn adler32(data: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65_521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + u32::from(byte)) % MOD_ADLER;
        b = (b + a) % MOD_ADLER;
    }
    (b << 16) | a
}

/// Metadata for a single file entry inside a Heaps PAK v1 archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PakEntryMeta {
    /// Absolute byte offset in `res.pak` where `(pos, size, checksum)` begins.
    pub meta_file_off: u64,
    /// Relative byte offset of the payload starting from `header_size`.
    pub pos: u64,
    /// Payload size in bytes.
    pub size: u32,
    /// Adler-32 checksum of the payload.
    pub checksum: u32,
    /// Entry flags (`bit 0` = directory, `bit 1` = 64-bit position).
    pub flags: u8,
}

/// Parsed Heaps PAK v1 header index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PakHeader {
    pub header_size: u32,
    pub data_size: u32,
    pub entries: BTreeMap<String, PakEntryMeta>,
}

/// Compact backup metadata persisted in `<backup_dir>/heaps_pak_backup.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeapsPakBackupMetadata {
    pub game_id: String,
    pub orig_file_size: u64,
    pub orig_header_size: u32,
    pub orig_data_size: u32,
    pub orig_entries: BTreeMap<String, PakEntryMeta>,
    pub patched_file_size: u64,
    pub patched_entries: BTreeMap<String, PakEntryMeta>,
}

/// Scans and validates a Heaps PAK v1 header without reading the multi-GB data section.
pub fn scan_pak_header(pak_path: &Path) -> AppResult<PakHeader> {
    let mut file = File::open(pak_path)
        .map_err(|err| AppError::io(format!("opening PAK {}", pak_path.display()), err))?;
    let file_size = file
        .metadata()
        .map_err(|err| AppError::io(format!("stat PAK {}", pak_path.display()), err))?
        .len();

    if file_size < 12 {
        return Err(AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: format!("file too small ({file_size} bytes)"),
        });
    }

    let mut preamble = [0u8; 12];
    file.read_exact(&mut preamble)
        .map_err(|err| AppError::io(format!("reading PAK preamble {}", pak_path.display()), err))?;

    if &preamble[0..4] != PAK_V1_MAGIC {
        return Err(AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: format!("invalid PAK magic {:?}", &preamble[0..4]),
        });
    }

    let header_size = u32::from_le_bytes([preamble[4], preamble[5], preamble[6], preamble[7]]);
    let data_size = u32::from_le_bytes([preamble[8], preamble[9], preamble[10], preamble[11]]);

    if header_size < 80 {
        return Err(AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: format!("header_size {header_size} is smaller than minimum (80 bytes)"),
        });
    }

    let expected_size = u64::from(header_size).saturating_add(u64::from(data_size));
    if expected_size != file_size {
        return Err(AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: format!(
                "size mismatch: header_size ({header_size}) + data_size ({data_size}) != file_size ({file_size})"
            ),
        });
    }

    let raw_hdr_len = (header_size - 12) as usize;
    let mut raw_hdr = vec![0u8; raw_hdr_len];
    file.read_exact(&mut raw_hdr)
        .map_err(|err| AppError::io(format!("reading PAK header {}", pak_path.display()), err))?;

    if raw_hdr.len() < 68 || &raw_hdr[raw_hdr.len() - 4..] != PAK_DATA_MARKER {
        return Err(AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: "header is missing trailing DATA marker".to_string(),
        });
    }

    let mut entries = BTreeMap::new();
    walk_tree(&raw_hdr, 64, "", &mut entries, pak_path)?;

    Ok(PakHeader {
        header_size,
        data_size,
        entries,
    })
}

/// Validates that `pak_path` is a structurally valid Heaps PAK v1 archive and
/// contains all `required_entries`.
pub fn inspect_pak_integrity(pak_path: &Path, required_entries: &[String]) -> AppResult<PakHeader> {
    if !pak_path.is_file() {
        return Err(AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: "res.pak file is missing".to_string(),
        });
    }

    let header = scan_pak_header(pak_path)?;
    for req in required_entries {
        let normalized = req.trim().replace('\\', "/");
        if !header.entries.contains_key(&normalized) {
            return Err(AppError::PakFormat {
                path: pak_path.display().to_string(),
                reason: format!("required entry '{normalized}' not found in PAK header"),
            });
        }
    }
    Ok(header)
}

/// Patches `pak_path` in place using append-only streaming and stores compact
/// restore metadata at `backup_meta_path`.
///
/// If `backup_meta_path` already exists (clean mod upgrade), restores `pak_path`
/// to its original clean size & header FIRST so repeated installs never bloat
/// `res.pak`.
pub fn patch_heaps_pak(
    game_id: &str,
    pak_path: &Path,
    patch_files: &[(String, PathBuf)],
    backup_meta_path: &Path,
) -> AppResult<Vec<InstalledFileRecord>> {
    if patch_files.is_empty() {
        return Err(AppError::Validation {
            field: "patch_entries".to_string(),
            reason: "no patch entries provided for heaps_pak_patch".to_string(),
        });
    }

    // Load all replacement payloads up front before touching res.pak.
    let mut payloads: Vec<(String, Vec<u8>)> = Vec::with_capacity(patch_files.len());
    for (entry_key, payload_path) in patch_files {
        let normalized = entry_key.trim().replace('\\', "/");
        let bytes = fs::read(payload_path).map_err(|err| {
            AppError::io(
                format!("reading staged patch payload {}", payload_path.display()),
                err,
            )
        })?;
        payloads.push((normalized, bytes));
    }

    // If upgrading an already-patched PAK, revert to original base first so we
    // never append endlessly across upgrades.
    let mut existing_orig_backup: Option<HeapsPakBackupMetadata> = None;
    if backup_meta_path.is_file() {
        let prev = load_backup_metadata(backup_meta_path)?;
        let current_len = fs::metadata(pak_path)
            .map_err(|err| AppError::io(format!("stat {}", pak_path.display()), err))?
            .len();
        if current_len == prev.patched_file_size {
            apply_restore_bytes(pak_path, &prev)?;
            existing_orig_backup = Some(prev);
        }
    }

    // Scan clean PAK header and verify all target entries + original Adler-32.
    let header = scan_pak_header(pak_path)?;
    let orig_file_size = fs::metadata(pak_path)
        .map_err(|err| AppError::io(format!("stat {}", pak_path.display()), err))?
        .len();

    let mut orig_entries = BTreeMap::new();
    let mut orig_sha256s: BTreeMap<String, String> = BTreeMap::new();
    {
        let mut reader = File::open(pak_path)
            .map_err(|err| AppError::io(format!("opening PAK {}", pak_path.display()), err))?;

        for (entry_key, _) in &payloads {
            let meta = header
                .entries
                .get(entry_key)
                .ok_or_else(|| AppError::PakFormat {
                    path: pak_path.display().to_string(),
                    reason: format!("target entry '{entry_key}' not found in PAK header"),
                })?;

            let orig_blob = read_entry_blob(&mut reader, header.header_size, meta, pak_path)?;
            let actual_chk = adler32(&orig_blob);
            if actual_chk != meta.checksum {
                return Err(AppError::PakFormat {
                    path: pak_path.display().to_string(),
                    reason: format!(
                        "original entry '{entry_key}' Adler-32 mismatch (header {:#010x}, actual {actual_chk:#010x})",
                        meta.checksum
                    ),
                });
            }

            orig_sha256s.insert(entry_key.clone(), sha256_bytes(&orig_blob));
            orig_entries.insert(entry_key.clone(), meta.clone());
        }
    }

    let rollback_meta = existing_orig_backup.unwrap_or(HeapsPakBackupMetadata {
        game_id: game_id.to_string(),
        orig_file_size,
        orig_header_size: header.header_size,
        orig_data_size: header.data_size,
        orig_entries: orig_entries.clone(),
        patched_file_size: orig_file_size,
        patched_entries: BTreeMap::new(),
    });

    // Perform append-only patch; on any error revert header & truncate back to orig_file_size.
    let patch_result =
        apply_append_patch(pak_path, &header, orig_file_size, &payloads, &orig_entries);

    let (patched_file_size, patched_entries) = match patch_result {
        Ok(res) => res,
        Err(err) => {
            let _ = apply_restore_bytes(pak_path, &rollback_meta);
            return Err(err);
        }
    };

    // Round-trip binary verification of the live patched res.pak.
    if let Err(verify_err) = verify_patched_pak(pak_path, &patched_entries) {
        let _ = apply_restore_bytes(pak_path, &rollback_meta);
        return Err(verify_err);
    }

    // Persist compact backup metadata atomically.
    let final_backup = HeapsPakBackupMetadata {
        game_id: game_id.to_string(),
        orig_file_size: rollback_meta.orig_file_size,
        orig_header_size: rollback_meta.orig_header_size,
        orig_data_size: rollback_meta.orig_data_size,
        orig_entries: rollback_meta.orig_entries,
        patched_file_size,
        patched_entries,
    };
    save_backup_metadata(backup_meta_path, &final_backup)?;

    let mut records = Vec::with_capacity(payloads.len());
    for (entry_key, payload) in &payloads {
        records.push(InstalledFileRecord {
            relative_path: entry_key.clone(),
            action: FileAction::Patched,
            original_sha256: orig_sha256s.get(entry_key).cloned(),
            installed_sha256: sha256_bytes(payload),
        });
    }
    records.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    Ok(records)
}

/// Restores `pak_path` bit-for-bit to its original vanilla state using the
/// compact metadata stored at `backup_meta_path`.
pub fn restore_heaps_pak(
    pak_path: &Path,
    backup_meta_path: &Path,
    force_restore: bool,
) -> AppResult<()> {
    let backup = load_backup_metadata(backup_meta_path)?;

    if !pak_path.is_file() {
        return Err(AppError::NotFound {
            resource: format!("PAK archive {}", pak_path.display()),
        });
    }

    if !force_restore {
        let current_len = fs::metadata(pak_path)
            .map_err(|err| AppError::io(format!("stat {}", pak_path.display()), err))?
            .len();
        if current_len != backup.patched_file_size {
            return Err(AppError::StaleBackup {
                game_id: backup.game_id.clone(),
                reason: format!(
                    "res.pak size changed since install (expected {}, found {}); game may have been updated",
                    backup.patched_file_size, current_len
                ),
            });
        }

        verify_patched_pak(pak_path, &backup.patched_entries).map_err(|err| {
            AppError::StaleBackup {
                game_id: backup.game_id.clone(),
                reason: format!("res.pak was modified externally since install: {err}"),
            }
        })?;
    }

    apply_restore_bytes(pak_path, &backup)?;

    // Round-trip verify restored original entries.
    verify_patched_pak(pak_path, &backup.orig_entries)?;

    let _ = fs::remove_file(backup_meta_path);
    Ok(())
}

fn apply_append_patch(
    pak_path: &Path,
    header: &PakHeader,
    orig_file_size: u64,
    payloads: &[(String, Vec<u8>)],
    orig_entries: &BTreeMap<String, PakEntryMeta>,
) -> AppResult<(u64, BTreeMap<String, PakEntryMeta>)> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(pak_path)
        .map_err(|err| AppError::io(format!("opening PAK r+w {}", pak_path.display()), err))?;

    let mut cur_eof = orig_file_size;
    let mut patched_entries = BTreeMap::new();

    for (entry_key, blob) in payloads {
        let orig_meta = orig_entries
            .get(entry_key)
            .ok_or_else(|| AppError::PakFormat {
                path: pak_path.display().to_string(),
                reason: format!("missing original entry metadata for '{entry_key}'"),
            })?;

        let new_pos = cur_eof
            .checked_sub(u64::from(header.header_size))
            .ok_or_else(|| AppError::PakFormat {
                path: pak_path.display().to_string(),
                reason: "EOF precedes header_size".to_string(),
            })?;
        let new_sz = u32::try_from(blob.len()).map_err(|_| AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: format!("payload for '{entry_key}' exceeds u32::MAX"),
        })?;
        let new_chk = adler32(blob);

        if (orig_meta.flags & 2) == 0 && new_pos.saturating_add(u64::from(new_sz)) >= I32_OFFSET_LIMIT
        {
            return Err(AppError::PakFormat {
                path: pak_path.display().to_string(),
                reason: format!(
                    "patched offset for '{entry_key}' exceeds signed 32-bit PAK limit"
                ),
            });
        }

        file.seek(SeekFrom::Start(cur_eof))
            .map_err(|err| AppError::io("seeking to PAK EOF", err))?;
        file.write_all(blob)
            .map_err(|err| AppError::io(format!("appending payload '{entry_key}'"), err))?;
        cur_eof = cur_eof.saturating_add(u64::from(new_sz));

        let new_meta = PakEntryMeta {
            meta_file_off: orig_meta.meta_file_off,
            pos: new_pos,
            size: new_sz,
            checksum: new_chk,
            flags: orig_meta.flags,
        };
        write_entry_meta(&mut file, &new_meta)?;
        patched_entries.insert(entry_key.clone(), new_meta);
    }

    let new_data_size_u64 = cur_eof
        .checked_sub(u64::from(header.header_size))
        .ok_or_else(|| AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: "new EOF precedes header_size".to_string(),
        })?;
    let new_data_size = u32::try_from(new_data_size_u64).map_err(|_| AppError::PakFormat {
        path: pak_path.display().to_string(),
        reason: "patched data_size exceeds u32::MAX".to_string(),
    })?;

    file.seek(SeekFrom::Start(8))
        .map_err(|err| AppError::io("seeking to PAK data_size", err))?;
    file.write_all(&new_data_size.to_le_bytes())
        .map_err(|err| AppError::io("writing PAK data_size", err))?;
    file.flush()
        .map_err(|err| AppError::io("flushing PAK", err))?;
    file.sync_all()
        .map_err(|err| AppError::io("syncing PAK", err))?;

    Ok((cur_eof, patched_entries))
}

fn apply_restore_bytes(pak_path: &Path, backup: &HeapsPakBackupMetadata) -> AppResult<()> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(pak_path)
        .map_err(|err| AppError::io(format!("opening PAK for restore {}", pak_path.display()), err))?;

    for orig_meta in backup.orig_entries.values() {
        write_entry_meta(&mut file, orig_meta)?;
    }

    file.seek(SeekFrom::Start(8))
        .map_err(|err| AppError::io("seeking to PAK data_size for restore", err))?;
    file.write_all(&backup.orig_data_size.to_le_bytes())
        .map_err(|err| AppError::io("restoring PAK data_size", err))?;

    file.set_len(backup.orig_file_size)
        .map_err(|err| AppError::io("truncating PAK to original size", err))?;
    file.flush()
        .map_err(|err| AppError::io("flushing restored PAK", err))?;
    file.sync_all()
        .map_err(|err| AppError::io("syncing restored PAK", err))?;

    Ok(())
}

fn verify_patched_pak(
    pak_path: &Path,
    expected_entries: &BTreeMap<String, PakEntryMeta>,
) -> AppResult<()> {
    let header = scan_pak_header(pak_path)?;
    let mut reader = File::open(pak_path)
        .map_err(|err| AppError::io(format!("opening PAK for verify {}", pak_path.display()), err))?;

    for (key, expected) in expected_entries {
        let actual_meta = header.entries.get(key).ok_or_else(|| AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: format!("entry '{key}' missing after verification scan"),
        })?;

        if actual_meta != expected {
            return Err(AppError::PakFormat {
                path: pak_path.display().to_string(),
                reason: format!("entry '{key}' header metadata mismatch"),
            });
        }

        let blob = read_entry_blob(&mut reader, header.header_size, actual_meta, pak_path)?;
        let actual_chk = adler32(&blob);
        if actual_chk != actual_meta.checksum {
            return Err(AppError::PakFormat {
                path: pak_path.display().to_string(),
                reason: format!(
                    "entry '{key}' Adler-32 mismatch (expected {:#010x}, actual {actual_chk:#010x})",
                    actual_meta.checksum
                ),
            });
        }
    }

    Ok(())
}

fn write_entry_meta(file: &mut File, meta: &PakEntryMeta) -> AppResult<()> {
    file.seek(SeekFrom::Start(meta.meta_file_off))
        .map_err(|err| AppError::io("seeking to PAK entry metadata", err))?;

    if (meta.flags & 2) != 0 {
        let mut buf = [0u8; 16];
        buf[0..8].copy_from_slice(&meta.pos.to_le_bytes());
        buf[8..12].copy_from_slice(&meta.size.to_le_bytes());
        buf[12..16].copy_from_slice(&meta.checksum.to_le_bytes());
        file.write_all(&buf)
            .map_err(|err| AppError::io("writing 64-bit PAK entry metadata", err))?;
    } else {
        let pos32 = u32::try_from(meta.pos).map_err(|_| AppError::PakFormat {
            path: "<pak>".to_string(),
            reason: "32-bit entry pos overflow".to_string(),
        })?;
        let mut buf = [0u8; 12];
        buf[0..4].copy_from_slice(&pos32.to_le_bytes());
        buf[4..8].copy_from_slice(&meta.size.to_le_bytes());
        buf[8..12].copy_from_slice(&meta.checksum.to_le_bytes());
        file.write_all(&buf)
            .map_err(|err| AppError::io("writing 32-bit PAK entry metadata", err))?;
    }
    Ok(())
}

fn read_entry_blob(
    file: &mut File,
    header_size: u32,
    meta: &PakEntryMeta,
    pak_path: &Path,
) -> AppResult<Vec<u8>> {
    let abs_off = u64::from(header_size).saturating_add(meta.pos);
    file.seek(SeekFrom::Start(abs_off))
        .map_err(|err| AppError::io(format!("seeking PAK entry in {}", pak_path.display()), err))?;
    let mut buf = vec![0u8; meta.size as usize];
    file.read_exact(&mut buf)
        .map_err(|err| AppError::io(format!("reading PAK entry in {}", pak_path.display()), err))?;
    Ok(buf)
}

fn walk_tree(
    buf: &[u8],
    mut p: usize,
    prefix: &str,
    entries: &mut BTreeMap<String, PakEntryMeta>,
    pak_path: &Path,
) -> AppResult<usize> {
    if p >= buf.len() {
        return Err(AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: "unexpected EOF while parsing PAK directory tree".to_string(),
        });
    }

    let nlen = usize::from(buf[p]);
    p += 1;
    if p + nlen + 1 > buf.len() {
        return Err(AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: "truncated entry name in PAK header".to_string(),
        });
    }

    let name = std::str::from_utf8(&buf[p..p + nlen]).map_err(|err| AppError::PakFormat {
        path: pak_path.display().to_string(),
        reason: format!("invalid UTF-8 entry name in PAK header: {err}"),
    })?;
    p += nlen;

    let flags = buf[p];
    p += 1;

    let full = if !prefix.is_empty() && !name.is_empty() {
        format!("{prefix}/{name}")
    } else if !name.is_empty() {
        name.to_string()
    } else {
        prefix.to_string()
    };

    if (flags & 1) != 0 {
        let cnt = read_u32_le(buf, p, pak_path)?;
        p += 4;
        for _ in 0..cnt {
            p = walk_tree(buf, p, &full, entries, pak_path)?;
        }
        Ok(p)
    } else {
        let meta_file_off = 12u64 + (p as u64);
        let fpos = if (flags & 2) != 0 {
            let v = read_u64_le(buf, p, pak_path)?;
            p += 8;
            v
        } else {
            let v = u64::from(read_u32_le(buf, p, pak_path)?);
            p += 4;
            v
        };
        let fsize = read_u32_le(buf, p, pak_path)?;
        p += 4;
        let fchk = read_u32_le(buf, p, pak_path)?;
        p += 4;

        entries.insert(
            full,
            PakEntryMeta {
                meta_file_off,
                pos: fpos,
                size: fsize,
                checksum: fchk,
                flags,
            },
        );
        Ok(p)
    }
}

fn read_u32_le(buf: &[u8], off: usize, pak_path: &Path) -> AppResult<u32> {
    let slice = buf
        .get(off..off + 4)
        .ok_or_else(|| AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: "truncated u32 in PAK header".to_string(),
        })?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_u64_le(buf: &[u8], off: usize, pak_path: &Path) -> AppResult<u64> {
    let slice = buf
        .get(off..off + 8)
        .ok_or_else(|| AppError::PakFormat {
            path: pak_path.display().to_string(),
            reason: "truncated u64 in PAK header".to_string(),
        })?;
    Ok(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

fn load_backup_metadata(path: &Path) -> AppResult<HeapsPakBackupMetadata> {
    let bytes = fs::read(path)
        .map_err(|err| AppError::io(format!("reading PAK backup {}", path.display()), err))?;
    serde_json::from_slice(&bytes).map_err(|err| AppError::Serialization {
        detail: format!("parsing PAK backup {}: {err}", path.display()),
    })
}

fn save_backup_metadata(path: &Path, meta: &HeapsPakBackupMetadata) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| {
            AppError::io(format!("creating PAK backup dir {}", parent.display()), err)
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

    /// Builds a valid synthetic Heaps PAK v1 archive containing a `lang/` directory
    /// with the supplied `(filename, payload)` pairs.
    pub fn build_synthetic_pak(pak_path: &Path, lang_files: &[(&str, &[u8])]) {
        let mut data_section: Vec<u8> = Vec::new();
        let mut file_records: Vec<(&str, u32, u32, u32)> = Vec::new();

        for (name, payload) in lang_files {
            let pos = data_section.len() as u32;
            let size = payload.len() as u32;
            let chk = adler32(payload);
            data_section.extend_from_slice(payload);
            file_records.push((name, pos, size, chk));
        }

        // raw_hdr starts with 64-byte reserved/hash block (offset 12..76 in file)
        let mut raw_hdr = vec![0u8; 64];

        // Root directory: name="", flags=1 (dir), count=1 ("lang")
        raw_hdr.push(0); // nlen = 0
        raw_hdr.push(1); // flags = dir
        raw_hdr.extend_from_slice(&1u32.to_le_bytes());

        // "lang" directory: name="lang", flags=1 (dir), count=file_records.len()
        raw_hdr.push(4);
        raw_hdr.extend_from_slice(b"lang");
        raw_hdr.push(1);
        raw_hdr.extend_from_slice(&(file_records.len() as u32).to_le_bytes());

        // File entries under "lang/" (32-bit pos, flags = 0)
        for (name, pos, size, chk) in &file_records {
            raw_hdr.push(name.len() as u8);
            raw_hdr.extend_from_slice(name.as_bytes());
            raw_hdr.push(0); // flags = file, 32-bit pos
            raw_hdr.extend_from_slice(&pos.to_le_bytes());
            raw_hdr.extend_from_slice(&size.to_le_bytes());
            raw_hdr.extend_from_slice(&chk.to_le_bytes());
        }

        raw_hdr.extend_from_slice(PAK_DATA_MARKER);

        let header_size = (12 + raw_hdr.len()) as u32;
        let data_size = data_section.len() as u32;

        let mut out = Vec::with_capacity(header_size as usize + data_section.len());
        out.extend_from_slice(PAK_V1_MAGIC);
        out.extend_from_slice(&header_size.to_le_bytes());
        out.extend_from_slice(&data_size.to_le_bytes());
        out.extend_from_slice(&raw_hdr);
        out.extend_from_slice(&data_section);

        fs::write(pak_path, out).expect("write synthetic pak");
    }
}

#[cfg(test)]
mod tests {
    use super::test_helpers::build_synthetic_pak;
    use super::*;
    use crate::core::hash::sha256_file;
    use tempfile::tempdir;

    #[test]
    fn adler32_matches_rfc1950_vectors() {
        assert_eq!(adler32(b""), 1);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn patch_upgrade_and_restore_heaps_pak_is_bit_exact_with_zero_bloat() {
        let tmp = tempdir().expect("tempdir");
        let pak_path = tmp.path().join("res.pak");
        let backup_meta = tmp.path().join("backups/dead-cells/heaps_pak_backup.json");
        let stage_v1 = tmp.path().join("stage_v1");
        let stage_v2 = tmp.path().join("stage_v2");
        fs::create_dir_all(&stage_v1).expect("mkdir v1");
        fs::create_dir_all(&stage_v2).expect("mkdir v2");

        build_synthetic_pak(
            &pak_path,
            &[
                ("main.en.mo", b"ORIGINAL_EN_MO_DATA_123456"),
                ("main.en-US.mo", b"ORIGINAL_EN_US_MO_DATA_7890"),
                ("other.txt", b"UNTOUCHED_ASSET"),
            ],
        );

        let orig_sha256 = sha256_file(&pak_path).expect("orig sha");
        let orig_len = fs::metadata(&pak_path).expect("orig stat").len();

        // Patch v1.0
        let v1_en = stage_v1.join("main.en.mo");
        let v1_enus = stage_v1.join("main.en-US.mo");
        fs::write(&v1_en, b"INDO_V1_EN_TRANSLATION_PAYLOAD").expect("write v1 en");
        fs::write(&v1_enus, b"INDO_V1_EN_US_TRANSLATION_PAYLOAD").expect("write v1 enus");

        let records_v1 = patch_heaps_pak(
            "dead-cells",
            &pak_path,
            &[
                ("lang/main.en.mo".to_string(), v1_en),
                ("lang/main.en-US.mo".to_string(), v1_enus),
            ],
            &backup_meta,
        )
        .expect("patch v1");
        assert_eq!(records_v1.len(), 2);
        assert!(records_v1.iter().all(|r| r.action == FileAction::Patched));

        let v1_len = fs::metadata(&pak_path).expect("v1 stat").len();
        assert_eq!(
            v1_len,
            orig_len
                + b"INDO_V1_EN_TRANSLATION_PAYLOAD".len() as u64
                + b"INDO_V1_EN_US_TRANSLATION_PAYLOAD".len() as u64
        );

        // Upgrade to v2.0 -> must truncate back to orig_len before appending v2 (ZERO BLOAT!)
        let v2_en = stage_v2.join("main.en.mo");
        let v2_enus = stage_v2.join("main.en-US.mo");
        fs::write(&v2_en, b"INDO_V2_EN").expect("write v2 en");
        fs::write(&v2_enus, b"INDO_V2_ENUS").expect("write v2 enus");

        patch_heaps_pak(
            "dead-cells",
            &pak_path,
            &[
                ("lang/main.en.mo".to_string(), v2_en),
                ("lang/main.en-US.mo".to_string(), v2_enus),
            ],
            &backup_meta,
        )
        .expect("patch v2");

        let v2_len = fs::metadata(&pak_path).expect("v2 stat").len();
        assert_eq!(
            v2_len,
            orig_len + b"INDO_V2_EN".len() as u64 + b"INDO_V2_ENUS".len() as u64,
            "upgrade must not accumulate dead bytes from v1"
        );

        // Verify patched bytes can be read back from res.pak
        let hdr = scan_pak_header(&pak_path).expect("scan v2");
        let mut f = File::open(&pak_path).expect("open v2");
        let read_en =
            read_entry_blob(&mut f, hdr.header_size, &hdr.entries["lang/main.en.mo"], &pak_path)
                .expect("read v2 en");
        assert_eq!(read_en, b"INDO_V2_EN");

        // Restore vanilla -> MUST be bit-for-bit identical SHA-256 to original res.pak!
        restore_heaps_pak(&pak_path, &backup_meta, false).expect("restore vanilla");
        assert!(!backup_meta.exists());
        assert_eq!(fs::metadata(&pak_path).expect("restored stat").len(), orig_len);
        assert_eq!(
            sha256_file(&pak_path).expect("restored sha"),
            orig_sha256,
            "restored res.pak must be bit-for-bit identical to original"
        );
    }

    #[test]
    fn restore_heaps_pak_blocks_when_pak_was_modified_externally() {
        let tmp = tempdir().expect("tempdir");
        let pak_path = tmp.path().join("res.pak");
        let backup_meta = tmp.path().join("heaps_pak_backup.json");
        let stage = tmp.path().join("stage");
        fs::create_dir_all(&stage).expect("mkdir");

        build_synthetic_pak(&pak_path, &[("main.en.mo", b"ORIG_EN")]);
        let p_en = stage.join("main.en.mo");
        fs::write(&p_en, b"PATCHED_EN").expect("write patch");

        patch_heaps_pak(
            "dead-cells",
            &pak_path,
            &[("lang/main.en.mo".to_string(), p_en)],
            &backup_meta,
        )
        .expect("patch");

        // Simulate Steam updating res.pak externally
        build_synthetic_pak(&pak_path, &[("main.en.mo", b"STEAM_UPDATE_NEW_VERSION_DATA")]);

        let err = restore_heaps_pak(&pak_path, &backup_meta, false)
            .expect_err("must block stale restore");
        assert_eq!(err.code(), "STALE_BACKUP");
    }
}
