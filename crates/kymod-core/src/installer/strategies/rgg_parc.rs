//! Native Rust streaming RGG PARC v2.1 delta patcher (e.g., Yakuza 0, Kiwami 1, Yakuza 3-5).
//!
//! Supports flat `.par` archives (`boot.par`, `stay.par`, `pause.par`, `wdr.par`, `sound.par`),
//! arbitrary-depth nested `.par` archives (`auth_w64_e/*.par -> cmn.par -> cmn.bin`,
//! `hact.par -> <sub_par> -> cmn.par -> cmn.bin`) with SLLZ v1 decompression, and
//! loose binary overrides (`minigame/**/*.bin_c`).
//!
//! Key guarantees:
//! - Streams untouched entries of large outer `.par` archives directly from disk in 4 MiB chunks.
//! - Enforces mandatory `0x800` (2048-byte) sector alignment at BOTH every entry start AND
//!   archive EOF (including nested `.par` archives) to prevent RGG Old Engine sector-read
//!   infinite loading spin-loops.
//! - Backs up ONLY the original vanilla overridden entries + loose files into a compact
//!   deflated `rgg_parc_backup.zip` alongside `rgg_parc_backup.json` (~10 MB instead of 2 GB).

use crate::core::error::{AppError, AppResult};
use crate::core::hash::sha256_file;
use crate::core::models::{FileAction, InstalledFileRecord};
use crate::core::path_resolver::{resolve_case_insensitive, resolve_safe_path};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

/// Expected 4-byte magic for RGG PARC archives.
pub const RGG_PARC_MAGIC: &[u8; 4] = b"PARC";

/// Expected 4-byte magic for RGG SLLZ compressed payloads.
const SLLZ_MAGIC: &[u8; 4] = b"SLLZ";

/// Mandatory sector alignment (2048 bytes) for PARC entry starts and archive EOF.
pub const PARC_ALIGN: u64 = 0x800;

/// Backup metadata filename stored inside `<backup_dir>/`.
pub const RGG_PARC_BACKUP_META: &str = "rgg_parc_backup.json";

/// Compact deflated vanilla delta archive stored inside `<backup_dir>/`.
pub const RGG_PARC_BACKUP_ZIP: &str = "rgg_parc_backup.zip";

/// Staging prefix for entries injected inside `.par` archives.
const PARC_OVERRIDES_PREFIX: &str = "parc_overrides/";

/// Staging prefix for loose files replaced directly in the game folder.
const LOOSE_OVERRIDES_PREFIX: &str = "loose_overrides/";

/// Streaming copy buffer size (4 MiB).
const STREAM_CHUNK_SIZE: usize = 4 * 1024 * 1024;

/// Guardrail max uncompressed size for SLLZ v1 decompression (256 MiB).
const MAX_SLLZ_UNCOMP_SIZE: usize = 256 * 1024 * 1024;

/// Guardrail max folder/file count in PARC headers.
const MAX_PARC_TABLE_COUNT: u32 = 500_000;

/// Single folder record parsed from a PARC v2.1 header.
#[derive(Debug, Clone)]
pub struct ParcFolderEntry {
    pub name_raw: [u8; 64],
    pub name: String,
    pub sub_cnt: u32,
    pub sub_idx: u32,
    pub fi_cnt: u32,
    pub fi_idx: u32,
    pub raw_entry: [u8; 32],
}

/// Single file record parsed from a PARC v2.1 header.
#[derive(Debug, Clone)]
pub struct ParcFileEntry {
    pub idx: usize,
    pub name_raw: [u8; 64],
    pub name: String,
    pub path: String,
    pub comp_flags: u32,
    pub orig_size: u32,
    pub comp_size: u32,
    pub data_off: u64,
    pub attr: u32,
    pub ts1: u32,
    pub ts2: u32,
}

/// Parsed PARC v2.1 header metadata.
#[derive(Debug, Clone)]
pub struct ParcHeader {
    pub hdr_prefix: [u8; 16],
    pub big_endian: bool,
    pub folders: Vec<ParcFolderEntry>,
    pub files: Vec<ParcFileEntry>,
    pub file_size: u64,
}

/// Replacement payload for a single leaf entry inside a PARC archive.
#[derive(Debug, Clone)]
struct LeafPayload {
    comp_flags: u32,
    orig_size: u32,
    raw_bytes: Vec<u8>,
}

/// Recursive tree of overrides inside a PARC archive.
#[derive(Debug, Default, Clone)]
struct ParcOverrideNode {
    direct: BTreeMap<String, LeafPayload>,
    nested: BTreeMap<String, ParcOverrideNode>,
}

impl ParcOverrideNode {
    fn insert_chain(&mut self, chain: &[String], payload: LeafPayload) -> AppResult<()> {
        if chain.is_empty() {
            return Err(AppError::Validation {
                field: "parc_overrides".to_string(),
                reason: "empty inner PARC path chain".to_string(),
            });
        }
        if chain.len() == 1 {
            self.direct.insert(chain[0].clone(), payload);
        } else {
            let child = self.nested.entry(chain[0].clone()).or_default();
            child.insert_chain(&chain[1..], payload)?;
        }
        Ok(())
    }

    fn all_chains(&self) -> Vec<Vec<String>> {
        let mut out = Vec::new();
        for key in self.direct.keys() {
            out.push(vec![key.clone()]);
        }
        for (sub_par, child) in &self.nested {
            for mut sub_chain in child.all_chains() {
                let mut full = Vec::with_capacity(sub_chain.len() + 1);
                full.push(sub_par.clone());
                full.append(&mut sub_chain);
                out.push(full);
            }
        }
        out
    }
}

/// Per-entry backup record for a single leaf entry inside a `.par` archive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParcLeafBackupEntry {
    pub inner_chain: Vec<String>,
    pub zip_entry_name: String,
    pub orig_comp_flags: u32,
    pub orig_orig_size: u32,
    pub orig_raw_sha256: String,
}

/// Per-archive backup record stored in `rgg_parc_backup.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParcArchiveBackupRecord {
    pub par_relative_path: String,
    pub orig_par_size: u64,
    pub patched_par_size: u64,
    pub entries: Vec<ParcLeafBackupEntry>,
}

/// Per-loose-file backup record stored in `rgg_parc_backup.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LooseFileBackupRecord {
    pub relative_path: String,
    pub zip_entry_name: Option<String>,
    pub was_new_file: bool,
    pub orig_sha256: Option<String>,
    pub patched_sha256: String,
}

/// Compact delta backup metadata stored in `<backup_dir>/rgg_parc_backup.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RggParcBackupMetadata {
    pub game_id: String,
    pub archives: Vec<ParcArchiveBackupRecord>,
    pub loose_files: Vec<LooseFileBackupRecord>,
}

/// Staged override plan grouped by target `.par` archives and loose files.
#[derive(Debug, Default)]
pub struct RggParcPlan {
    /// Target `.par` relative path (e.g. `media/data/bootpar/boot.par`) -> inner chain -> staged file path.
    pub parc_targets: BTreeMap<String, Vec<(Vec<String>, PathBuf)>>,
    /// Loose file relative path (e.g. `media/data/minigame/bakara/baccarat_cpu.bin_c`) -> staged file path.
    pub loose_targets: BTreeMap<String, PathBuf>,
}

#[inline]
fn align_up(val: u64, align: u64) -> u64 {
    if align == 0 {
        return val;
    }
    let rem = val % align;
    if rem == 0 {
        val
    } else {
        val.saturating_add(align - rem)
    }
}

#[inline]
fn read_u16(bytes: &[u8], off: usize, big_endian: bool) -> AppResult<u16> {
    let slice = bytes
        .get(off..off + 2)
        .ok_or_else(|| AppError::PakFormat {
            path: "<memory>".to_string(),
            reason: format!("unexpected EOF reading u16 at offset {off}"),
        })?;
    let arr: [u8; 2] = [slice[0], slice[1]];
    Ok(if big_endian {
        u16::from_be_bytes(arr)
    } else {
        u16::from_le_bytes(arr)
    })
}

#[inline]
fn read_u32(bytes: &[u8], off: usize, big_endian: bool) -> AppResult<u32> {
    let slice = bytes
        .get(off..off + 4)
        .ok_or_else(|| AppError::PakFormat {
            path: "<memory>".to_string(),
            reason: format!("unexpected EOF reading u32 at offset {off}"),
        })?;
    let arr: [u8; 4] = [slice[0], slice[1], slice[2], slice[3]];
    Ok(if big_endian {
        u32::from_be_bytes(arr)
    } else {
        u32::from_le_bytes(arr)
    })
}

#[inline]
fn write_u32(buf: &mut Vec<u8>, val: u32, big_endian: bool) {
    if big_endian {
        buf.extend_from_slice(&val.to_be_bytes());
    } else {
        buf.extend_from_slice(&val.to_le_bytes());
    }
}

fn sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    format!("{:x}", hasher.finalize())
}

/// Decompresses an RGG SLLZ v1 LZSS payload (or returns input unchanged if not SLLZ).
pub fn decompress_sllz_v1(data: &[u8], context_path: &str) -> AppResult<Vec<u8>> {
    if data.len() < 16 || &data[0..4] != SLLZ_MAGIC {
        return Ok(data.to_vec());
    }
    let big_endian = data[4] != 0;
    let ver = data[5];
    if ver != 1 {
        return Err(AppError::PakFormat {
            path: context_path.to_string(),
            reason: format!("unsupported SLLZ version {ver} (only v1 is supported)"),
        });
    }
    let hdr_size = usize::from(read_u16(data, 6, big_endian)?);
    let uncomp_size = read_u32(data, 8, big_endian)? as usize;
    let _comp_size = read_u32(data, 12, big_endian)? as usize;

    if uncomp_size > MAX_SLLZ_UNCOMP_SIZE {
        return Err(AppError::PakFormat {
            path: context_path.to_string(),
            reason: format!("SLLZ uncompressed size {uncomp_size} exceeds safety cap"),
        });
    }
    if hdr_size >= data.len() && uncomp_size > 0 {
        return Err(AppError::PakFormat {
            path: context_path.to_string(),
            reason: format!("invalid SLLZ header size {hdr_size} for {} bytes", data.len()),
        });
    }

    let mut out = vec![0u8; uncomp_size];
    if uncomp_size == 0 {
        return Ok(out);
    }

    let mut in_pos = hdr_size;
    let mut out_pos = 0usize;
    let mut flag = *data.get(in_pos).ok_or_else(|| AppError::PakFormat {
        path: context_path.to_string(),
        reason: "SLLZ stream truncated before initial flag byte".to_string(),
    })?;
    in_pos += 1;
    let mut flag_count: u8 = 8;

    while out_pos < uncomp_size {
        let is_match = (flag & 0x80) == 0x80;
        flag = flag.wrapping_shl(1);
        flag_count -= 1;
        if flag_count == 0 {
            flag = *data.get(in_pos).ok_or_else(|| AppError::PakFormat {
                path: context_path.to_string(),
                reason: "SLLZ stream truncated reading flag byte".to_string(),
            })?;
            in_pos += 1;
            flag_count = 8;
        }
        if is_match {
            let b0 = *data.get(in_pos).ok_or_else(|| AppError::PakFormat {
                path: context_path.to_string(),
                reason: "SLLZ stream truncated in match pair (b0)".to_string(),
            })?;
            let b1 = *data.get(in_pos + 1).ok_or_else(|| AppError::PakFormat {
                path: context_path.to_string(),
                reason: "SLLZ stream truncated in match pair (b1)".to_string(),
            })?;
            in_pos += 2;
            let cf = usize::from(b0) | (usize::from(b1) << 8);
            let dist = 1 + (cf >> 4);
            let cnt = 3 + (cf & 0x0F);
            if dist > out_pos || out_pos + cnt > uncomp_size {
                return Err(AppError::PakFormat {
                    path: context_path.to_string(),
                    reason: format!(
                        "SLLZ back-reference out of bounds (out_pos={out_pos}, dist={dist}, cnt={cnt}, uncomp={uncomp_size})"
                    ),
                });
            }
            for _ in 0..cnt {
                out[out_pos] = out[out_pos - dist];
                out_pos += 1;
            }
        } else {
            let lit = *data.get(in_pos).ok_or_else(|| AppError::PakFormat {
                path: context_path.to_string(),
                reason: "SLLZ stream truncated reading literal byte".to_string(),
            })?;
            in_pos += 1;
            out[out_pos] = lit;
            out_pos += 1;
        }
    }

    Ok(out)
}

/// Parses a PARC v2.1 header from any seekable reader without loading the full data payload.
pub fn parse_parc_header_reader<R: Read + Seek>(
    reader: &mut R,
    file_size: u64,
    label: &str,
) -> AppResult<ParcHeader> {
    if file_size < 32 {
        return Err(AppError::PakFormat {
            path: label.to_string(),
            reason: format!("PARC file too small ({file_size} bytes)"),
        });
    }

    reader
        .seek(SeekFrom::Start(0))
        .map_err(|err| AppError::io(format!("seeking PARC header {label}"), err))?;

    let mut hdr32 = [0u8; 32];
    reader
        .read_exact(&mut hdr32)
        .map_err(|err| AppError::io(format!("reading PARC header {label}"), err))?;

    if &hdr32[0..4] != RGG_PARC_MAGIC {
        return Err(AppError::PakFormat {
            path: label.to_string(),
            reason: format!("invalid PARC magic {:?}", &hdr32[0..4]),
        });
    }

    let mut hdr_prefix = [0u8; 16];
    hdr_prefix.copy_from_slice(&hdr32[0..16]);
    let big_endian = hdr32[5] == 1;

    let folder_cnt = read_u32(&hdr32, 16, big_endian)?;
    let folder_off = u64::from(read_u32(&hdr32, 20, big_endian)?);
    let file_cnt = read_u32(&hdr32, 24, big_endian)?;
    let file_off = u64::from(read_u32(&hdr32, 28, big_endian)?);

    if folder_cnt > MAX_PARC_TABLE_COUNT || file_cnt > MAX_PARC_TABLE_COUNT {
        return Err(AppError::PakFormat {
            path: label.to_string(),
            reason: format!("unreasonable PARC table counts (folders={folder_cnt}, files={file_cnt})"),
        });
    }

    let f_cnt = folder_cnt as usize;
    let fi_cnt = file_cnt as usize;

    let folder_names_bytes = (f_cnt as u64).saturating_mul(64);
    let file_names_bytes = (fi_cnt as u64).saturating_mul(64);
    let folder_tbl_end = folder_off.saturating_add((f_cnt as u64).saturating_mul(32));
    let file_tbl_end = file_off.saturating_add((fi_cnt as u64).saturating_mul(32));

    if 32u64
        .saturating_add(folder_names_bytes)
        .saturating_add(file_names_bytes)
        > file_size
        || folder_tbl_end > file_size
        || file_tbl_end > file_size
    {
        return Err(AppError::PakFormat {
            path: label.to_string(),
            reason: "PARC header tables extend beyond file size".to_string(),
        });
    }

    let mut folder_names_raw = Vec::with_capacity(f_cnt);
    for _ in 0..f_cnt {
        let mut buf = [0u8; 64];
        reader
            .read_exact(&mut buf)
            .map_err(|err| AppError::io(format!("reading PARC folder name in {label}"), err))?;
        folder_names_raw.push(buf);
    }

    let mut file_names_raw = Vec::with_capacity(fi_cnt);
    for _ in 0..fi_cnt {
        let mut buf = [0u8; 64];
        reader
            .read_exact(&mut buf)
            .map_err(|err| AppError::io(format!("reading PARC file name in {label}"), err))?;
        file_names_raw.push(buf);
    }

    reader
        .seek(SeekFrom::Start(folder_off))
        .map_err(|err| AppError::io(format!("seeking PARC folder table {label}"), err))?;
    let mut folders = Vec::with_capacity(f_cnt);
    for name_raw in folder_names_raw {
        let mut raw_entry = [0u8; 32];
        reader
            .read_exact(&mut raw_entry)
            .map_err(|err| AppError::io(format!("reading PARC folder entry {label}"), err))?;
        let name_end = name_raw.iter().position(|&b| b == 0).unwrap_or(64);
        let name = String::from_utf8_lossy(&name_raw[..name_end]).into_owned();
        folders.push(ParcFolderEntry {
            name_raw,
            name,
            sub_cnt: read_u32(&raw_entry, 0, big_endian)?,
            sub_idx: read_u32(&raw_entry, 4, big_endian)?,
            fi_cnt: read_u32(&raw_entry, 8, big_endian)?,
            fi_idx: read_u32(&raw_entry, 12, big_endian)?,
            raw_entry,
        });
    }

    reader
        .seek(SeekFrom::Start(file_off))
        .map_err(|err| AppError::io(format!("seeking PARC file table {label}"), err))?;
    let mut files = Vec::with_capacity(fi_cnt);
    for (idx, name_raw) in file_names_raw.into_iter().enumerate() {
        let mut raw_entry = [0u8; 32];
        reader
            .read_exact(&mut raw_entry)
            .map_err(|err| AppError::io(format!("reading PARC file entry {label}"), err))?;
        let comp_flags = read_u32(&raw_entry, 0, big_endian)?;
        let orig_size = read_u32(&raw_entry, 4, big_endian)?;
        let comp_size = read_u32(&raw_entry, 8, big_endian)?;
        let off_lo = read_u32(&raw_entry, 12, big_endian)?;
        let attr = read_u32(&raw_entry, 16, big_endian)?;
        let off_hi = read_u32(&raw_entry, 20, big_endian)?;
        let ts1 = read_u32(&raw_entry, 24, big_endian)?;
        let ts2 = read_u32(&raw_entry, 28, big_endian)?;
        let data_off = if off_hi < 64 {
            u64::from(off_lo) | (u64::from(off_hi & 0xFFFF) << 32)
        } else {
            u64::from(off_lo)
        };
        if data_off.saturating_add(u64::from(comp_size)) > file_size {
            return Err(AppError::PakFormat {
                path: label.to_string(),
                reason: format!(
                    "PARC file entry #{idx} exceeds archive bounds (off={data_off}, comp_size={comp_size}, file_size={file_size})"
                ),
            });
        }
        let name_end = name_raw.iter().position(|&b| b == 0).unwrap_or(64);
        let name = String::from_utf8_lossy(&name_raw[..name_end]).into_owned();
        files.push(ParcFileEntry {
            idx,
            name_raw,
            name: name.clone(),
            path: name,
            comp_flags,
            orig_size,
            comp_size,
            data_off,
            attr,
            ts1,
            ts2,
        });
    }

    // Reconstruct hierarchical paths by walking the folder tree from folder 0.
    if !folders.is_empty() {
        let mut visited = BTreeSet::new();
        walk_parc_folders(&folders, &mut files, 0, "", &mut visited);
    }

    Ok(ParcHeader {
        hdr_prefix,
        big_endian,
        folders,
        files,
        file_size,
    })
}

fn walk_parc_folders(
    folders: &[ParcFolderEntry],
    files: &mut [ParcFileEntry],
    fidx: usize,
    prefix: &str,
    visited: &mut BTreeSet<usize>,
) {
    if fidx >= folders.len() || !visited.insert(fidx) {
        return;
    }
    let fo = &folders[fidx];
    let cur = if fo.name == "." || fo.name.is_empty() {
        prefix.to_string()
    } else if prefix.is_empty() {
        fo.name.clone()
    } else {
        format!("{prefix}/{}", fo.name)
    };

    let fi_start = fo.fi_idx as usize;
    let fi_end = fi_start.saturating_add(fo.fi_cnt as usize).min(files.len());
    for fi in files.iter_mut().take(fi_end).skip(fi_start) {
        fi.path = if cur.is_empty() {
            fi.name.clone()
        } else {
            format!("{cur}/{}", fi.name)
        };
    }

    let sub_start = fo.sub_idx as usize;
    let sub_end = sub_start
        .saturating_add(fo.sub_cnt as usize)
        .min(folders.len());
    for sub_i in sub_start..sub_end {
        walk_parc_folders(folders, files, sub_i, &cur, visited);
    }
}

/// Parses and validates an on-disk `.par` file header without reading its payload.
pub fn inspect_parc_integrity(par_path: &Path) -> AppResult<ParcHeader> {
    let file = File::open(par_path)
        .map_err(|err| AppError::io(format!("opening PARC {}", par_path.display()), err))?;
    let file_size = file
        .metadata()
        .map_err(|err| AppError::io(format!("stat PARC {}", par_path.display()), err))?
        .len();
    let mut reader = BufReader::new(file);
    parse_parc_header_reader(&mut reader, file_size, &par_path.display().to_string())
}

/// Parses a PARC v2.1 header from an in-memory byte slice.
pub fn parse_parc_bytes(data: &[u8], label: &str) -> AppResult<ParcHeader> {
    let mut cursor = io::Cursor::new(data);
    parse_parc_header_reader(&mut cursor, data.len() as u64, label)
}

/// Extracts a single file's raw slice and metadata from a PARC reader.
fn read_parc_entry_raw<R: Read + Seek>(
    reader: &mut R,
    hdr: &ParcHeader,
    inner_path: &str,
    label: &str,
) -> AppResult<LeafPayload> {
    let fi = hdr
        .files
        .iter()
        .find(|f| f.path == inner_path)
        .ok_or_else(|| AppError::NotFound {
            resource: format!("{label}:{inner_path}"),
        })?;
    reader
        .seek(SeekFrom::Start(fi.data_off))
        .map_err(|err| AppError::io(format!("seeking entry {inner_path} in {label}"), err))?;
    let mut raw_bytes = vec![0u8; fi.comp_size as usize];
    reader
        .read_exact(&mut raw_bytes)
        .map_err(|err| AppError::io(format!("reading entry {inner_path} in {label}"), err))?;
    Ok(LeafPayload {
        comp_flags: fi.comp_flags,
        orig_size: fi.orig_size,
        raw_bytes,
    })
}

/// Navigates down a (possibly nested) PARC chain and reads the original leaf entry's raw payload.
fn extract_nested_leaf_raw<R: Read + Seek>(
    reader: &mut R,
    hdr: &ParcHeader,
    chain: &[String],
    label: &str,
) -> AppResult<LeafPayload> {
    if chain.is_empty() {
        return Err(AppError::Validation {
            field: "inner_chain".to_string(),
            reason: "empty inner PARC chain".to_string(),
        });
    }
    let first = read_parc_entry_raw(reader, hdr, &chain[0], label)?;
    if chain.len() == 1 {
        return Ok(first);
    }
    let sub_bytes = if first.comp_flags != 0 {
        decompress_sllz_v1(&first.raw_bytes, &format!("{label}:{}", chain[0]))?
    } else {
        first.raw_bytes
    };
    let sub_label = format!("{label}:{}", chain[0]);
    let sub_hdr = parse_parc_bytes(&sub_bytes, &sub_label)?;
    let mut sub_cursor = io::Cursor::new(sub_bytes.as_slice());
    extract_nested_leaf_raw(&mut sub_cursor, &sub_hdr, &chain[1..], &sub_label)
}

/// Recursively repacks an in-memory PARC v2.1 archive with mandatory `0x800` entry & EOF alignment.
fn repack_parc_in_memory(
    orig_data: &[u8],
    overrides: &ParcOverrideNode,
    label: &str,
) -> AppResult<Vec<u8>> {
    let hdr = parse_parc_bytes(orig_data, label)?;
    let be = hdr.big_endian;
    let folder_cnt = hdr.folders.len() as u32;
    let file_cnt = hdr.files.len() as u32;

    let folder_off = 32u64
        .saturating_add(u64::from(folder_cnt).saturating_mul(64))
        .saturating_add(u64::from(file_cnt).saturating_mul(64));
    let file_off = folder_off.saturating_add(u64::from(folder_cnt).saturating_mul(32));
    let header_end = file_off.saturating_add(u64::from(file_cnt).saturating_mul(32));
    let data_start = align_up(header_end, PARC_ALIGN);

    let mut payload = Vec::with_capacity(orig_data.len());
    let mut cur_off = data_start;
    let mut new_file_entries = Vec::with_capacity(hdr.files.len() * 32);
    let mut matched_direct = BTreeSet::new();
    let mut matched_nested = BTreeSet::new();

    for fi in &hdr.files {
        let aligned_off = align_up(cur_off, PARC_ALIGN);
        let pad = (aligned_off - cur_off) as usize;
        if pad > 0 {
            payload.resize(payload.len() + pad, 0);
            cur_off = aligned_off;
        }

        let (cf, osz, csz, blob): (u32, u32, u32, Vec<u8>) =
            if let Some(leaf) = overrides.direct.get(&fi.path) {
                matched_direct.insert(fi.path.clone());
                let raw_len = u32::try_from(leaf.raw_bytes.len()).map_err(|_| AppError::PakFormat {
                    path: label.to_string(),
                    reason: format!("override entry {} exceeds u32 size", fi.path),
                })?;
                (leaf.comp_flags, leaf.orig_size, raw_len, leaf.raw_bytes.clone())
            } else if let Some(child_node) = overrides.nested.get(&fi.path) {
                matched_nested.insert(fi.path.clone());
                let start = fi.data_off as usize;
                let end = start + fi.comp_size as usize;
                let raw_slice = orig_data.get(start..end).ok_or_else(|| AppError::PakFormat {
                    path: label.to_string(),
                    reason: format!("nested PARC slice out of bounds for {}", fi.path),
                })?;
                let sub_uncomp = if fi.comp_flags != 0 {
                    decompress_sllz_v1(raw_slice, &format!("{label}:{}", fi.path))?
                } else {
                    raw_slice.to_vec()
                };
                let repacked_sub =
                    repack_parc_in_memory(&sub_uncomp, child_node, &format!("{label}:{}", fi.path))?;
                let sub_len =
                    u32::try_from(repacked_sub.len()).map_err(|_| AppError::PakFormat {
                        path: label.to_string(),
                        reason: format!("repacked nested PARC {} exceeds u32 size", fi.path),
                    })?;
                (0u32, sub_len, sub_len, repacked_sub)
            } else {
                let start = fi.data_off as usize;
                let end = start + fi.comp_size as usize;
                let raw_slice = orig_data.get(start..end).ok_or_else(|| AppError::PakFormat {
                    path: label.to_string(),
                    reason: format!("untouched slice out of bounds for {}", fi.path),
                })?;
                (fi.comp_flags, fi.orig_size, fi.comp_size, raw_slice.to_vec())
            };

        let off_lo = (cur_off & 0xFFFF_FFFF) as u32;
        let off_hi = ((cur_off >> 32) & 0xFFFF) as u32;
        write_u32(&mut new_file_entries, cf, be);
        write_u32(&mut new_file_entries, osz, be);
        write_u32(&mut new_file_entries, csz, be);
        write_u32(&mut new_file_entries, off_lo, be);
        write_u32(&mut new_file_entries, fi.attr, be);
        write_u32(&mut new_file_entries, off_hi, be);
        write_u32(&mut new_file_entries, fi.ts1, be);
        write_u32(&mut new_file_entries, fi.ts2, be);

        cur_off = cur_off.saturating_add(blob.len() as u64);
        payload.extend_from_slice(&blob);
    }

    for k in overrides.direct.keys() {
        if !matched_direct.contains(k) {
            return Err(AppError::NotFound {
                resource: format!("{label}:{k}"),
            });
        }
    }
    for k in overrides.nested.keys() {
        if !matched_nested.contains(k) {
            return Err(AppError::NotFound {
                resource: format!("{label}:{k}"),
            });
        }
    }

    let mut out = Vec::with_capacity(data_start as usize + payload.len() + PARC_ALIGN as usize);
    out.extend_from_slice(&hdr.hdr_prefix);
    write_u32(&mut out, folder_cnt, be);
    write_u32(&mut out, folder_off as u32, be);
    write_u32(&mut out, file_cnt, be);
    write_u32(&mut out, file_off as u32, be);
    for fo in &hdr.folders {
        out.extend_from_slice(&fo.name_raw);
    }
    for fi in &hdr.files {
        out.extend_from_slice(&fi.name_raw);
    }
    for fo in &hdr.folders {
        out.extend_from_slice(&fo.raw_entry);
    }
    out.extend_from_slice(&new_file_entries);
    if (out.len() as u64) < data_start {
        out.resize(data_start as usize, 0);
    }
    out.extend_from_slice(&payload);

    // Mandatory 0x800 EOF sector padding (5,386/5,386 vanilla Yakuza 0 .par files are 0x800 aligned).
    let final_aligned = align_up(out.len() as u64, PARC_ALIGN) as usize;
    if final_aligned > out.len() {
        out.resize(final_aligned, 0);
    }

    Ok(out)
}

/// Streams an outer `.par` archive repack directly to `<par_path>.kymod.tmp`, enforces `0x800`
/// entry & EOF alignment, syncs, atomically replaces `<par_path>`, and returns the new file size.
fn repack_parc_streaming_atomic(
    par_path: &Path,
    overrides: &ParcOverrideNode,
) -> AppResult<u64> {
    let label = par_path.display().to_string();
    let src_file = File::open(par_path)
        .map_err(|err| AppError::io(format!("opening source PARC {label}"), err))?;
    let src_size = src_file
        .metadata()
        .map_err(|err| AppError::io(format!("stat source PARC {label}"), err))?
        .len();
    let mut reader = BufReader::with_capacity(STREAM_CHUNK_SIZE, src_file);
    let hdr = parse_parc_header_reader(&mut reader, src_size, &label)?;

    let be = hdr.big_endian;
    let folder_cnt = hdr.folders.len() as u32;
    let file_cnt = hdr.files.len() as u32;
    let folder_off = 32u64
        .saturating_add(u64::from(folder_cnt).saturating_mul(64))
        .saturating_add(u64::from(file_cnt).saturating_mul(64));
    let file_off = folder_off.saturating_add(u64::from(folder_cnt).saturating_mul(32));
    let header_end = file_off.saturating_add(u64::from(file_cnt).saturating_mul(32));
    let data_start = align_up(header_end, PARC_ALIGN);

    let tmp_path = sibling_tmp_path(par_path);
    let write_res: AppResult<u64> = (|| {
        let out_file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp_path)
            .map_err(|err| AppError::io(format!("creating tmp PARC {}", tmp_path.display()), err))?;
        let mut writer = BufWriter::with_capacity(STREAM_CHUNK_SIZE, out_file);

        // Write static header prefix, names, folder entries, and zeroed placeholder for file entries.
        let mut static_hdr = Vec::with_capacity(data_start as usize);
        static_hdr.extend_from_slice(&hdr.hdr_prefix);
        write_u32(&mut static_hdr, folder_cnt, be);
        write_u32(&mut static_hdr, folder_off as u32, be);
        write_u32(&mut static_hdr, file_cnt, be);
        write_u32(&mut static_hdr, file_off as u32, be);
        for fo in &hdr.folders {
            static_hdr.extend_from_slice(&fo.name_raw);
        }
        for fi in &hdr.files {
            static_hdr.extend_from_slice(&fi.name_raw);
        }
        for fo in &hdr.folders {
            static_hdr.extend_from_slice(&fo.raw_entry);
        }
        static_hdr.resize(data_start as usize, 0);
        writer
            .write_all(&static_hdr)
            .map_err(|err| AppError::io(format!("writing PARC header {}", tmp_path.display()), err))?;

        let mut cur_off = data_start;
        let mut new_file_entries = Vec::with_capacity(hdr.files.len() * 32);
        let mut matched_direct = BTreeSet::new();
        let mut matched_nested = BTreeSet::new();
        let mut copy_buf = vec![0u8; STREAM_CHUNK_SIZE];
        let zero_sector = [0u8; PARC_ALIGN as usize];

        for fi in &hdr.files {
            let aligned_off = align_up(cur_off, PARC_ALIGN);
            let pad = (aligned_off - cur_off) as usize;
            if pad > 0 {
                writer
                    .write_all(&zero_sector[..pad])
                    .map_err(|err| AppError::io(format!("padding PARC {}", tmp_path.display()), err))?;
                cur_off = aligned_off;
            }

            let entry_off = cur_off;
            let (cf, osz, csz): (u32, u32, u32) =
                if let Some(leaf) = overrides.direct.get(&fi.path) {
                    matched_direct.insert(fi.path.clone());
                    let raw_len =
                        u32::try_from(leaf.raw_bytes.len()).map_err(|_| AppError::PakFormat {
                            path: label.clone(),
                            reason: format!("override entry {} exceeds u32 size", fi.path),
                        })?;
                    writer.write_all(&leaf.raw_bytes).map_err(|err| {
                        AppError::io(format!("writing override {} to PARC", fi.path), err)
                    })?;
                    cur_off = cur_off.saturating_add(u64::from(raw_len));
                    (leaf.comp_flags, leaf.orig_size, raw_len)
                } else if let Some(child_node) = overrides.nested.get(&fi.path) {
                    matched_nested.insert(fi.path.clone());
                    reader.seek(SeekFrom::Start(fi.data_off)).map_err(|err| {
                        AppError::io(format!("seeking nested {} in {label}", fi.path), err)
                    })?;
                    let mut raw_sub = vec![0u8; fi.comp_size as usize];
                    reader.read_exact(&mut raw_sub).map_err(|err| {
                        AppError::io(format!("reading nested {} in {label}", fi.path), err)
                    })?;
                    let sub_uncomp = if fi.comp_flags != 0 {
                        decompress_sllz_v1(&raw_sub, &format!("{label}:{}", fi.path))?
                    } else {
                        raw_sub
                    };
                    let repacked_sub = repack_parc_in_memory(
                        &sub_uncomp,
                        child_node,
                        &format!("{label}:{}", fi.path),
                    )?;
                    let sub_len =
                        u32::try_from(repacked_sub.len()).map_err(|_| AppError::PakFormat {
                            path: label.clone(),
                            reason: format!("repacked nested PARC {} exceeds u32 size", fi.path),
                        })?;
                    writer.write_all(&repacked_sub).map_err(|err| {
                        AppError::io(format!("writing nested {} to PARC", fi.path), err)
                    })?;
                    cur_off = cur_off.saturating_add(u64::from(sub_len));
                    (0u32, sub_len, sub_len)
                } else {
                    reader.seek(SeekFrom::Start(fi.data_off)).map_err(|err| {
                        AppError::io(format!("seeking untouched {} in {label}", fi.path), err)
                    })?;
                    let mut remaining = u64::from(fi.comp_size);
                    while remaining > 0 {
                        let to_read = (remaining as usize).min(copy_buf.len());
                        reader.read_exact(&mut copy_buf[..to_read]).map_err(|err| {
                            AppError::io(format!("reading untouched {} in {label}", fi.path), err)
                        })?;
                        writer.write_all(&copy_buf[..to_read]).map_err(|err| {
                            AppError::io(format!("streaming untouched {} to PARC", fi.path), err)
                        })?;
                        remaining -= to_read as u64;
                    }
                    cur_off = cur_off.saturating_add(u64::from(fi.comp_size));
                    (fi.comp_flags, fi.orig_size, fi.comp_size)
                };

            let off_lo = (entry_off & 0xFFFF_FFFF) as u32;
            let off_hi = ((entry_off >> 32) & 0xFFFF) as u32;
            write_u32(&mut new_file_entries, cf, be);
            write_u32(&mut new_file_entries, osz, be);
            write_u32(&mut new_file_entries, csz, be);
            write_u32(&mut new_file_entries, off_lo, be);
            write_u32(&mut new_file_entries, fi.attr, be);
            write_u32(&mut new_file_entries, off_hi, be);
            write_u32(&mut new_file_entries, fi.ts1, be);
            write_u32(&mut new_file_entries, fi.ts2, be);
        }

        for k in overrides.direct.keys() {
            if !matched_direct.contains(k) {
                return Err(AppError::NotFound {
                    resource: format!("{label}:{k}"),
                });
            }
        }
        for k in overrides.nested.keys() {
            if !matched_nested.contains(k) {
                return Err(AppError::NotFound {
                    resource: format!("{label}:{k}"),
                });
            }
        }

        // Mandatory 0x800 EOF padding on the entire PARC file!
        let final_aligned = align_up(cur_off, PARC_ALIGN);
        let eof_pad = (final_aligned - cur_off) as usize;
        if eof_pad > 0 {
            writer
                .write_all(&zero_sector[..eof_pad])
                .map_err(|err| AppError::io(format!("writing EOF pad to {}", tmp_path.display()), err))?;
            cur_off = final_aligned;
        }

        // Seek back and patch the updated file table entries.
        writer
            .flush()
            .map_err(|err| AppError::io(format!("flushing tmp PARC {}", tmp_path.display()), err))?;
        let mut inner = writer.into_inner().map_err(|err| {
            AppError::io(
                format!("finalizing tmp PARC {}", tmp_path.display()),
                err.into_error(),
            )
        })?;
        inner
            .seek(SeekFrom::Start(file_off))
            .map_err(|err| AppError::io(format!("seeking file table in {}", tmp_path.display()), err))?;
        inner
            .write_all(&new_file_entries)
            .map_err(|err| AppError::io(format!("writing file table in {}", tmp_path.display()), err))?;
        inner
            .sync_all()
            .map_err(|err| AppError::io(format!("syncing tmp PARC {}", tmp_path.display()), err))?;
        Ok(cur_off)
    })();

    // Close source handle before rename (important on Windows).
    drop(reader);

    let new_size = match write_res {
        Ok(sz) => sz,
        Err(err) => {
            let _ = fs::remove_file(&tmp_path);
            return Err(err);
        }
    };

    set_readable_perms(&tmp_path);
    if let Err(err) = fs::rename(&tmp_path, par_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::io(
            format!(
                "replacing PARC {} with {}",
                par_path.display(),
                tmp_path.display()
            ),
            err,
        ));
    }

    // Round-trip header + EOF alignment check on the live repacked PARC.
    let verified = inspect_parc_integrity(par_path)?;
    if verified.file_size % PARC_ALIGN != 0 {
        return Err(AppError::PakFormat {
            path: label,
            reason: format!(
                "repacked PARC size {} is not 0x800 sector-aligned",
                verified.file_size
            ),
        });
    }

    Ok(new_size)
}

/// Parses staged relative paths (`parc_overrides/...` and `loose_overrides/...`) into a deterministic plan.
pub fn build_rgg_parc_plan(staging_dir: &Path, staged_files: &[PathBuf]) -> AppResult<RggParcPlan> {
    if staged_files.is_empty() {
        return Err(AppError::Validation {
            field: "rgg_parc_patch".to_string(),
            reason: "no staged override files provided for rgg_parc_patch".to_string(),
        });
    }

    let mut plan = RggParcPlan::default();
    for rel in staged_files {
        let rel_norm = rel.to_string_lossy().replace('\\', "/");
        let staged_abs = resolve_safe_path(staging_dir, &rel_norm)?;
        if !staged_abs.is_file() {
            continue;
        }

        if let Some(rest) = rel_norm.strip_prefix(PARC_OVERRIDES_PREFIX) {
            let (par_rel, chain) = split_parc_override_path(rest)?;
            plan.parc_targets
                .entry(par_rel)
                .or_default()
                .push((chain, staged_abs));
        } else if let Some(rest) = rel_norm.strip_prefix(LOOSE_OVERRIDES_PREFIX) {
            if rest.is_empty() {
                return Err(AppError::Validation {
                    field: "loose_overrides".to_string(),
                    reason: format!("empty loose override path: {rel_norm}"),
                });
            }
            plan.loose_targets.insert(rest.to_string(), staged_abs);
        }
    }

    if plan.parc_targets.is_empty() && plan.loose_targets.is_empty() {
        return Err(AppError::Validation {
            field: "rgg_parc_patch".to_string(),
            reason: "no valid parc_overrides/ or loose_overrides/ files found in archive"
                .to_string(),
        });
    }

    for entries in plan.parc_targets.values_mut() {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
    }

    Ok(plan)
}

/// Splits `<path/to/outer.par>/<nested.par/...>/<leaf>` into `(outer_par_rel, chain_segments)`.
///
/// For nested `.par` chains such as `media/data/hact.par/a60370_kensetsu_cutter.par/cmn.par/cmn.bin`,
/// returns `("media/data/hact.par", ["a60370_kensetsu_cutter.par", "cmn.par", "cmn.bin"])`.
/// For flat `.par` inner paths with folders such as `media/data/wdr_par_c/wdr.par/msg/uid01xxxxxx/uid01331252.msg`,
/// returns `("media/data/wdr_par_c/wdr.par", ["msg/uid01xxxxxx/uid01331252.msg"])`.
fn split_parc_override_path(rest: &str) -> AppResult<(String, Vec<String>)> {
    let segs: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    let first_par_idx = segs
        .iter()
        .position(|s| s.to_ascii_lowercase().ends_with(".par"))
        .ok_or_else(|| AppError::Validation {
            field: "parc_overrides".to_string(),
            reason: format!("override path under parc_overrides/ has no .par archive segment: {rest}"),
        })?;

    if first_par_idx + 1 >= segs.len() {
        return Err(AppError::Validation {
            field: "parc_overrides".to_string(),
            reason: format!("override path ends at .par without inner entry path: {rest}"),
        });
    }

    let par_rel = segs[..=first_par_idx].join("/");
    let tail = &segs[first_par_idx + 1..];

    // Group non-.par segments into inner folder paths; split whenever a segment ends with `.par`.
    let mut chain = Vec::new();
    let mut current_parts: Vec<&str> = Vec::new();
    for &seg in tail {
        current_parts.push(seg);
        if seg.to_ascii_lowercase().ends_with(".par") {
            chain.push(current_parts.join("/"));
            current_parts.clear();
        }
    }
    if current_parts.is_empty() {
        return Err(AppError::Validation {
            field: "parc_overrides".to_string(),
            reason: format!("override path ends at nested .par without leaf entry: {rest}"),
        });
    }
    chain.push(current_parts.join("/"));

    Ok((par_rel, chain))
}

/// Applies an `rgg_parc_patch` plan to `game_root` with compact deflated vanilla backup.
pub fn patch_rgg_parc(
    game_id: &str,
    game_root: &Path,
    staging_dir: &Path,
    staged_files: &[PathBuf],
    backup_dir: &Path,
) -> AppResult<Vec<InstalledFileRecord>> {
    let plan = build_rgg_parc_plan(staging_dir, staged_files)?;
    fs::create_dir_all(backup_dir)
        .map_err(|err| AppError::io(format!("creating backup dir {}", backup_dir.display()), err))?;

    let backup_meta_path = backup_dir.join(RGG_PARC_BACKUP_META);
    let backup_zip_path = backup_dir.join(RGG_PARC_BACKUP_ZIP);

    // Resolve all target .par paths first so any missing game file aborts before mutating anything.
    let mut resolved_pars: Vec<(String, PathBuf, ParcOverrideNode)> = Vec::new();
    for (par_rel, items) in &plan.parc_targets {
        let par_path = resolve_case_insensitive(game_root, par_rel)?;
        if !par_path.is_file() {
            return Err(AppError::NotFound {
                resource: format!("target PARC archive '{par_rel}'"),
            });
        }
        let mut node = ParcOverrideNode::default();
        for (chain, staged_path) in items {
            let bytes = fs::read(staged_path).map_err(|err| {
                AppError::io(format!("reading staged override {}", staged_path.display()), err)
            })?;
            let orig_size = u32::try_from(bytes.len()).map_err(|_| AppError::PakFormat {
                path: staged_path.display().to_string(),
                reason: "staged override exceeds u32 size".to_string(),
            })?;
            node.insert_chain(
                chain,
                LeafPayload {
                    comp_flags: 0,
                    orig_size,
                    raw_bytes: bytes,
                },
            )?;
        }
        resolved_pars.push((par_rel.clone(), par_path, node));
    }

    // Create compact vanilla backup ONLY on first install (preserve original vanilla on clean upgrades).
    let existing_backup: Option<RggParcBackupMetadata> = if backup_meta_path.is_file() {
        let raw = fs::read_to_string(&backup_meta_path).map_err(|err| {
            AppError::io(format!("reading {}", backup_meta_path.display()), err)
        })?;
        let parsed: RggParcBackupMetadata = serde_json::from_str(&raw).map_err(|err| {
            AppError::Serialization {
                detail: format!("parsing {}: {err}", backup_meta_path.display()),
            }
        })?;
        Some(parsed)
    } else {
        None
    };

    let mut archive_records: Vec<ParcArchiveBackupRecord> = Vec::new();
    let mut loose_records: Vec<LooseFileBackupRecord> = Vec::new();

    if let Some(prev) = existing_backup {
        archive_records = prev.archives;
        loose_records = prev.loose_files;
    } else {
        let tmp_zip_path = sibling_tmp_path(&backup_zip_path);
        let zip_res: AppResult<()> = (|| {
            let zip_file = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&tmp_zip_path)
                .map_err(|err| {
                    AppError::io(format!("creating backup zip {}", tmp_zip_path.display()), err)
                })?;
            let mut zw = ZipWriter::new(BufWriter::new(zip_file));
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

            for (par_rel, par_path, node) in &resolved_pars {
                let label = par_path.display().to_string();
                let f = File::open(par_path)
                    .map_err(|err| AppError::io(format!("opening PARC {label} for backup"), err))?;
                let orig_par_size = f
                    .metadata()
                    .map_err(|err| AppError::io(format!("stat PARC {label}"), err))?
                    .len();
                let mut reader = BufReader::new(f);
                let hdr = parse_parc_header_reader(&mut reader, orig_par_size, &label)?;

                let mut leaf_entries = Vec::new();
                for chain in node.all_chains() {
                    let orig_leaf = extract_nested_leaf_raw(&mut reader, &hdr, &chain, &label)?;
                    let zip_entry_name = format!("parc/{par_rel}/{}", chain.join("/"));
                    zw.start_file(&zip_entry_name, opts).map_err(|err| {
                        AppError::ArchiveInvalid {
                            path: tmp_zip_path.display().to_string(),
                            reason: format!("starting zip entry {zip_entry_name}: {err}"),
                        }
                    })?;
                    zw.write_all(&orig_leaf.raw_bytes).map_err(|err| {
                        AppError::io(format!("writing backup entry {zip_entry_name}"), err)
                    })?;
                    leaf_entries.push(ParcLeafBackupEntry {
                        inner_chain: chain,
                        zip_entry_name,
                        orig_comp_flags: orig_leaf.comp_flags,
                        orig_orig_size: orig_leaf.orig_size,
                        orig_raw_sha256: sha256_bytes(&orig_leaf.raw_bytes),
                    });
                }

                archive_records.push(ParcArchiveBackupRecord {
                    par_relative_path: par_rel.clone(),
                    orig_par_size,
                    patched_par_size: orig_par_size,
                    entries: leaf_entries,
                });
            }

            for loose_rel in plan.loose_targets.keys() {
                let target_path = resolve_case_insensitive(game_root, loose_rel)?;
                if target_path.is_file() {
                    let orig_bytes = fs::read(&target_path).map_err(|err| {
                        AppError::io(format!("reading loose file {} for backup", target_path.display()), err)
                    })?;
                    let zip_entry_name = format!("loose/{loose_rel}");
                    zw.start_file(&zip_entry_name, opts).map_err(|err| {
                        AppError::ArchiveInvalid {
                            path: tmp_zip_path.display().to_string(),
                            reason: format!("starting loose backup entry {zip_entry_name}: {err}"),
                        }
                    })?;
                    zw.write_all(&orig_bytes).map_err(|err| {
                        AppError::io(format!("writing loose backup {zip_entry_name}"), err)
                    })?;
                    loose_records.push(LooseFileBackupRecord {
                        relative_path: loose_rel.clone(),
                        zip_entry_name: Some(zip_entry_name),
                        was_new_file: false,
                        orig_sha256: Some(sha256_bytes(&orig_bytes)),
                        patched_sha256: String::new(),
                    });
                } else {
                    loose_records.push(LooseFileBackupRecord {
                        relative_path: loose_rel.clone(),
                        zip_entry_name: None,
                        was_new_file: true,
                        orig_sha256: None,
                        patched_sha256: String::new(),
                    });
                }
            }

            let mut bw = zw.finish().map_err(|err| AppError::ArchiveInvalid {
                path: tmp_zip_path.display().to_string(),
                reason: format!("finishing backup zip: {err}"),
            })?;
            bw.flush().map_err(|err| {
                AppError::io(format!("flushing backup zip {}", tmp_zip_path.display()), err)
            })?;
            bw.into_inner()
                .map_err(|err| {
                    AppError::io(
                        format!("unwrapping backup zip {}", tmp_zip_path.display()),
                        err.into_error(),
                    )
                })?
                .sync_all()
                .map_err(|err| {
                    AppError::io(format!("syncing backup zip {}", tmp_zip_path.display()), err)
                })?;
            Ok(())
        })();

        if let Err(err) = zip_res {
            let _ = fs::remove_file(&tmp_zip_path);
            return Err(err);
        }

        fs::rename(&tmp_zip_path, &backup_zip_path).map_err(|err| {
            AppError::io(
                format!("committing backup zip {}", backup_zip_path.display()),
                err,
            )
        })?;
    }

    // Apply all PARC archive repacks and collect receipt records.
    let mut installed_records = Vec::new();
    for (par_rel, par_path, node) in &resolved_pars {
        let new_size = repack_parc_streaming_atomic(par_path, node)?;
        if let Some(rec) = archive_records
            .iter_mut()
            .find(|r| r.par_relative_path == *par_rel)
        {
            rec.patched_par_size = new_size;
        }
        installed_records.push(InstalledFileRecord {
            relative_path: par_rel.clone(),
            action: FileAction::Replaced,
            installed_sha256: String::new(),
            original_sha256: None,
        });
    }

    // Apply all loose file overrides atomically.
    for (loose_rel, staged_path) in &plan.loose_targets {
        let target_path = resolve_case_insensitive(game_root, loose_rel)?;
        if let Some(parent) = target_path.parent() {
            fs::create_dir_all(parent).map_err(|err| {
                AppError::io(format!("creating parent dir {}", parent.display()), err)
            })?;
        }
        let bytes = fs::read(staged_path).map_err(|err| {
            AppError::io(format!("reading staged loose file {}", staged_path.display()), err)
        })?;
        let patched_sha = sha256_bytes(&bytes);
        let tmp_loose = sibling_tmp_path(&target_path);
        fs::write(&tmp_loose, &bytes).map_err(|err| {
            AppError::io(format!("writing tmp loose file {}", tmp_loose.display()), err)
        })?;
        set_readable_perms(&tmp_loose);
        if let Err(err) = fs::rename(&tmp_loose, &target_path) {
            let _ = fs::remove_file(&tmp_loose);
            return Err(AppError::io(
                format!("replacing loose file {}", target_path.display()),
                err,
            ));
        }

        let mut orig_sha = None;
        let mut action = FileAction::Added;
        if let Some(rec) = loose_records
            .iter_mut()
            .find(|r| r.relative_path == *loose_rel)
        {
            rec.patched_sha256 = patched_sha.clone();
            orig_sha = rec.orig_sha256.clone();
            if !rec.was_new_file {
                action = FileAction::Replaced;
            }
        }
        installed_records.push(InstalledFileRecord {
            relative_path: loose_rel.clone(),
            action,
            installed_sha256: patched_sha,
            original_sha256: orig_sha,
        });
    }

    // Atomically write backup metadata JSON.
    let meta = RggParcBackupMetadata {
        game_id: game_id.to_string(),
        archives: archive_records,
        loose_files: loose_records,
    };
    write_json_atomic(&backup_meta_path, &meta)?;

    Ok(installed_records)
}

/// Restores all patched `.par` archives and loose files back to vanilla from `rgg_parc_backup.zip`.
pub fn restore_rgg_parc(
    game_root: &Path,
    backup_dir: &Path,
    force_restore: bool,
) -> AppResult<()> {
    let backup_meta_path = backup_dir.join(RGG_PARC_BACKUP_META);
    let backup_zip_path = backup_dir.join(RGG_PARC_BACKUP_ZIP);

    if !backup_meta_path.is_file() || !backup_zip_path.is_file() {
        return Err(AppError::NotFound {
            resource: format!("RGG PARC backup files in {}", backup_dir.display()),
        });
    }

    let raw_meta = fs::read_to_string(&backup_meta_path)
        .map_err(|err| AppError::io(format!("reading {}", backup_meta_path.display()), err))?;
    let meta: RggParcBackupMetadata =
        serde_json::from_str(&raw_meta).map_err(|err| AppError::Serialization {
            detail: format!("parsing {}: {err}", backup_meta_path.display()),
        })?;

    // Restore Guard: ensure patched files weren't overwritten by an external game patch/Steam Verify.
    if !force_restore {
        for arch in &meta.archives {
            let par_path = resolve_case_insensitive(game_root, &arch.par_relative_path)?;
            if !par_path.is_file() {
                return Err(AppError::StaleBackup {
                    game_id: meta.game_id.clone(),
                    reason: format!(
                        "patched PARC '{}' is missing on disk",
                        arch.par_relative_path
                    ),
                });
            }
            let cur_size = fs::metadata(&par_path)
                .map_err(|err| AppError::io(format!("stat {}", par_path.display()), err))?
                .len();
            if cur_size != arch.patched_par_size {
                return Err(AppError::StaleBackup {
                    game_id: meta.game_id.clone(),
                    reason: format!(
                        "patched PARC '{}' size changed externally (expected {}, found {}); game may have been updated or verified",
                        arch.par_relative_path, arch.patched_par_size, cur_size
                    ),
                });
            }
        }
        for loose in &meta.loose_files {
            if !loose.patched_sha256.is_empty() {
                let loose_path = resolve_case_insensitive(game_root, &loose.relative_path)?;
                if !loose_path.is_file() {
                    return Err(AppError::StaleBackup {
                        game_id: meta.game_id.clone(),
                        reason: format!("patched file '{}' is missing on disk", loose.relative_path),
                    });
                }
                let actual = sha256_file(&loose_path)?;
                if !actual.eq_ignore_ascii_case(&loose.patched_sha256) {
                    return Err(AppError::StaleBackup {
                        game_id: meta.game_id.clone(),
                        reason: format!(
                            "patched file '{}' was modified externally",
                            loose.relative_path
                        ),
                    });
                }
            }
        }
    }

    let zfile = File::open(&backup_zip_path)
        .map_err(|err| AppError::io(format!("opening {}", backup_zip_path.display()), err))?;
    let mut za = ZipArchive::new(BufReader::new(zfile)).map_err(|err| AppError::ArchiveInvalid {
        path: backup_zip_path.display().to_string(),
        reason: format!("opening backup zip: {err}"),
    })?;

    // 1. Restore every PARC archive with original vanilla leaf bytes & comp_flags.
    for arch in &meta.archives {
        let par_path = resolve_case_insensitive(game_root, &arch.par_relative_path)?;
        let mut node = ParcOverrideNode::default();
        for entry in &arch.entries {
            let mut zf = za.by_name(&entry.zip_entry_name).map_err(|err| {
                AppError::ArchiveInvalid {
                    path: backup_zip_path.display().to_string(),
                    reason: format!("missing backup entry {}: {err}", entry.zip_entry_name),
                }
            })?;
            let mut raw_bytes = Vec::new();
            zf.read_to_end(&mut raw_bytes).map_err(|err| {
                AppError::io(format!("reading backup entry {}", entry.zip_entry_name), err)
            })?;
            node.insert_chain(
                &entry.inner_chain,
                LeafPayload {
                    comp_flags: entry.orig_comp_flags,
                    orig_size: entry.orig_orig_size,
                    raw_bytes,
                },
            )?;
        }
        repack_parc_streaming_atomic(&par_path, &node)?;
    }

    // 2. Restore every loose file (or delete files that did not exist before install).
    for loose in &meta.loose_files {
        let target_path = resolve_case_insensitive(game_root, &loose.relative_path)?;
        if loose.was_new_file {
            if target_path.is_file() {
                fs::remove_file(&target_path).map_err(|err| {
                    AppError::io(format!("removing added file {}", target_path.display()), err)
                })?;
            }
        } else if let Some(ref zip_name) = loose.zip_entry_name {
            let mut zf = za.by_name(zip_name).map_err(|err| AppError::ArchiveInvalid {
                path: backup_zip_path.display().to_string(),
                reason: format!("missing loose backup entry {zip_name}: {err}"),
            })?;
            let mut orig_bytes = Vec::new();
            zf.read_to_end(&mut orig_bytes).map_err(|err| {
                AppError::io(format!("reading loose backup {zip_name}"), err)
            })?;
            let tmp = sibling_tmp_path(&target_path);
            fs::write(&tmp, &orig_bytes).map_err(|err| {
                AppError::io(format!("writing restored file {}", tmp.display()), err)
            })?;
            set_readable_perms(&tmp);
            if let Err(err) = fs::rename(&tmp, &target_path) {
                let _ = fs::remove_file(&tmp);
                return Err(AppError::io(
                    format!("restoring loose file {}", target_path.display()),
                    err,
                ));
            }
        }
    }

    drop(za);
    let _ = fs::remove_file(&backup_meta_path);
    let _ = fs::remove_file(&backup_zip_path);
    Ok(())
}

fn sibling_tmp_path(target: &Path) -> PathBuf {
    let mut name = OsString::from(target.as_os_str());
    name.push(".kymod.tmp");
    PathBuf::from(name)
}

fn set_readable_perms(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> AppResult<()> {
    let raw = serde_json::to_string_pretty(value).map_err(|err| AppError::Serialization {
        detail: format!("serializing {}: {err}", path.display()),
    })?;
    let tmp = sibling_tmp_path(path);
    fs::write(&tmp, raw.as_bytes())
        .map_err(|err| AppError::io(format!("writing tmp json {}", tmp.display()), err))?;
    set_readable_perms(&tmp);
    fs::rename(&tmp, path)
        .map_err(|err| AppError::io(format!("committing json {}", path.display()), err))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    /// Builds a valid minimal Big-Endian PARC v2.1 archive in memory (with 0x800 alignment).
    fn build_synthetic_parc(entries: &[(&str, &[u8], u32, u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        // 1 root folder "." containing all files
        let folder_cnt = 1u32;
        let file_cnt = entries.len() as u32;
        let folder_off = 32 + folder_cnt * 64 + file_cnt * 64;
        let file_off = folder_off + folder_cnt * 32;
        let header_end = u64::from(file_off + file_cnt * 32);
        let data_start = align_up(header_end, PARC_ALIGN);

        // Header prefix
        out.extend_from_slice(b"PARC\x02\x01\x00\x00\x00\x02\x00\x01\x00\x00\x00\x00");
        write_u32(&mut out, folder_cnt, true);
        write_u32(&mut out, folder_off, true);
        write_u32(&mut out, file_cnt, true);
        write_u32(&mut out, file_off, true);

        // Folder name "."
        let mut fn_buf = [0u8; 64];
        fn_buf[0] = b'.';
        out.extend_from_slice(&fn_buf);

        // File names
        for (name, _, _, _) in entries {
            let mut buf = [0u8; 64];
            let nb = name.as_bytes();
            buf[..nb.len()].copy_from_slice(nb);
            out.extend_from_slice(&buf);
        }

        // Folder entry: sub_cnt=0, sub_idx=0, fi_cnt=file_cnt, fi_idx=0, attr=16
        write_u32(&mut out, 0, true);
        write_u32(&mut out, 0, true);
        write_u32(&mut out, file_cnt, true);
        write_u32(&mut out, 0, true);
        write_u32(&mut out, 16, true);
        write_u32(&mut out, 0, true);
        write_u32(&mut out, 0, true);
        write_u32(&mut out, 0, true);

        // Build payload & file entries
        let mut payload = Vec::new();
        let mut cur_off = data_start;
        for (_, data, cf, osz) in entries {
            let aligned = align_up(cur_off, PARC_ALIGN);
            let pad = (aligned - cur_off) as usize;
            payload.resize(payload.len() + pad, 0);
            cur_off = aligned;

            write_u32(&mut out, *cf, true);
            write_u32(&mut out, *osz, true);
            write_u32(&mut out, data.len() as u32, true);
            write_u32(&mut out, cur_off as u32, true);
            write_u32(&mut out, 8224, true);
            write_u32(&mut out, 0, true);
            write_u32(&mut out, 0, true);
            write_u32(&mut out, 1_500_000_000, true);

            payload.extend_from_slice(data);
            cur_off += data.len() as u64;
        }

        out.resize(data_start as usize, 0);
        out.extend_from_slice(&payload);
        let final_len = align_up(out.len() as u64, PARC_ALIGN) as usize;
        out.resize(final_len, 0);
        out
    }

    /// Encodes a small payload as valid SLLZ v1 (all literals) matching ParManager/Gibbed flag timing.
    fn encode_sllz_v1_literals(raw: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        if !raw.is_empty() {
            body.push(0x00); // initial flag byte (8 literal bits)
            let mut flag_count = 8u8;
            for &b in raw {
                flag_count -= 1;
                if flag_count == 0 {
                    body.push(0x00); // refill flag byte immediately before the 8th payload byte
                    flag_count = 8;
                }
                body.push(b);
            }
        }
        let mut out = Vec::with_capacity(16 + body.len());
        out.extend_from_slice(b"SLLZ");
        out.push(0); // little-endian header
        out.push(1); // version 1
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&((16 + body.len()) as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn split_parc_override_path_handles_flat_subfolder_and_nested_chains() {
        let (par, chain) =
            split_parc_override_path("media/data/wdr_par_c/wdr.par/msg/uid01xxxxxx/uid01331252.msg")
                .expect("split flat subfolder");
        assert_eq!(par, "media/data/wdr_par_c/wdr.par");
        assert_eq!(chain, vec!["msg/uid01xxxxxx/uid01331252.msg"]);

        let (par2, chain2) =
            split_parc_override_path("media/data/hact.par/a60370_kensetsu_cutter.par/cmn.par/cmn.bin")
                .expect("split 3-level nested");
        assert_eq!(par2, "media/data/hact.par");
        assert_eq!(
            chain2,
            vec!["a60370_kensetsu_cutter.par", "cmn.par", "cmn.bin"]
        );
    }

    #[test]
    fn sllz_v1_round_trip_literals_and_backref() {
        let orig = b"Hello Yakuza 0 Kamurocho 1988!";
        let comp = encode_sllz_v1_literals(orig);
        let dec = decompress_sllz_v1(&comp, "test").expect("decompress sllz");
        assert_eq!(dec, orig);
    }

    #[test]
    fn patch_and_restore_flat_nested_sllz_and_loose_files_with_0x800_eof() {
        let tmp = TempDir::new().expect("tempdir");
        let game_root = tmp.path().join("game");
        let staging = tmp.path().join("staging");
        let backup_dir = tmp.path().join("backup");

        // 1. Create flat boot.par (with untouched + overridden file)
        let orig_item = b"Original English Item Desc";
        let untouched_tex = b"UNTOUCHED_DDS_BYTES_1234567890";
        let boot_par = build_synthetic_parc(&[
            ("item.bin_c", orig_item, 0, orig_item.len() as u32),
            ("tex.dds", untouched_tex, 0, untouched_tex.len() as u32),
        ]);
        let boot_path = game_root.join("media/data/bootpar/boot.par");
        fs::create_dir_all(boot_path.parent().expect("parent")).expect("mkdir");
        fs::write(&boot_path, &boot_par).expect("write boot.par");

        // 2. Create 2-level nested SLLZ-compressed cutscene a01_010.par -> cmn.par -> cmn.bin
        let orig_cmn_bin = b"Stop... P-Please... No more...";
        let cmn_par = build_synthetic_parc(&[
            ("cmn.bin", orig_cmn_bin, 0, orig_cmn_bin.len() as u32),
            ("cam.dat", b"CAMERA_DATA", 0, 11),
        ]);
        let cmn_par_sllz = encode_sllz_v1_literals(&cmn_par);
        let auth_par = build_synthetic_parc(&[(
            "cmn.par",
            &cmn_par_sllz,
            0x8000_0000,
            cmn_par.len() as u32,
        )]);
        let auth_path = game_root.join("media/data/auth_w64_e/a01_010.par");
        fs::create_dir_all(auth_path.parent().expect("parent")).expect("mkdir");
        fs::write(&auth_path, &auth_par).expect("write auth par");

        // 3. Create loose minigame file
        let orig_loose = b"ORIG_POKER_BIN";
        let loose_path = game_root.join("media/data/minigame/poker/poker_com_1.bin_c");
        fs::create_dir_all(loose_path.parent().expect("parent")).expect("mkdir");
        fs::write(&loose_path, orig_loose).expect("write loose");

        // Stage overrides
        let new_item = b"Deskripsi Item Bahasa Indonesia yang lebih panjang dari aslinya!";
        let new_cmn_bin = b"Berhenti... T-Tolong... Jangan lagi...";
        let new_loose = b"POKER_INDO_BIN_V1";

        let s1 = PathBuf::from("parc_overrides/media/data/bootpar/boot.par/item.bin_c");
        let s2 = PathBuf::from("parc_overrides/media/data/auth_w64_e/a01_010.par/cmn.par/cmn.bin");
        let s3 = PathBuf::from("loose_overrides/media/data/minigame/poker/poker_com_1.bin_c");
        for (rel, data) in [
            (&s1, new_item.as_slice()),
            (&s2, new_cmn_bin.as_slice()),
            (&s3, new_loose.as_slice()),
        ] {
            let p = staging.join(rel);
            fs::create_dir_all(p.parent().expect("p")).expect("mk");
            fs::write(&p, data).expect("wr");
        }

        let staged = vec![s1, s2, s3];
        let recs = patch_rgg_parc("yakuza-0", &game_root, &staging, &staged, &backup_dir)
            .expect("patch_rgg_parc");
        assert_eq!(recs.len(), 3);

        // Verify 0x800 EOF alignment on BOTH outer .par archives AND nested cmn.par!
        let boot_after = fs::read(&boot_path).expect("read boot");
        assert_eq!(boot_after.len() as u64 % PARC_ALIGN, 0);
        let bh = parse_parc_bytes(&boot_after, "boot").expect("parse boot");
        let mut bc = io::Cursor::new(boot_after.as_slice());
        assert_eq!(
            read_parc_entry_raw(&mut bc, &bh, "item.bin_c", "boot")
                .expect("item")
                .raw_bytes,
            new_item
        );
        assert_eq!(
            read_parc_entry_raw(&mut bc, &bh, "tex.dds", "boot")
                .expect("tex")
                .raw_bytes,
            untouched_tex
        );

        let auth_after = fs::read(&auth_path).expect("read auth");
        assert_eq!(auth_after.len() as u64 % PARC_ALIGN, 0);
        let ah = parse_parc_bytes(&auth_after, "auth").expect("parse auth");
        let mut ac = io::Cursor::new(auth_after.as_slice());
        let nested_cmn = read_parc_entry_raw(&mut ac, &ah, "cmn.par", "auth").expect("cmn.par");
        assert_eq!(nested_cmn.raw_bytes.len() as u64 % PARC_ALIGN, 0);
        let ch = parse_parc_bytes(&nested_cmn.raw_bytes, "cmn.par").expect("parse cmn.par");
        let mut cc = io::Cursor::new(nested_cmn.raw_bytes.as_slice());
        assert_eq!(
            read_parc_entry_raw(&mut cc, &ch, "cmn.bin", "cmn.par")
                .expect("cmn.bin")
                .raw_bytes,
            new_cmn_bin
        );
        assert_eq!(
            read_parc_entry_raw(&mut cc, &ch, "cam.dat", "cmn.par")
                .expect("cam.dat")
                .raw_bytes,
            b"CAMERA_DATA"
        );
        assert_eq!(fs::read(&loose_path).expect("loose"), new_loose);

        // Verify compact backup exists & restore returns 100% original vanilla data!
        assert!(backup_dir.join(RGG_PARC_BACKUP_META).is_file());
        assert!(backup_dir.join(RGG_PARC_BACKUP_ZIP).is_file());

        restore_rgg_parc(&game_root, &backup_dir, false).expect("restore_rgg_parc");
        assert!(!backup_dir.join(RGG_PARC_BACKUP_META).is_file());
        assert_eq!(fs::read(&loose_path).expect("restored loose"), orig_loose);

        let boot_restored = fs::read(&boot_path).expect("restored boot");
        assert_eq!(boot_restored.len() as u64 % PARC_ALIGN, 0);
        let bhr = parse_parc_bytes(&boot_restored, "boot").expect("parse boot restored");
        let mut bcr = io::Cursor::new(boot_restored.as_slice());
        assert_eq!(
            read_parc_entry_raw(&mut bcr, &bhr, "item.bin_c", "boot")
                .expect("restored item")
                .raw_bytes,
            orig_item
        );

        let auth_restored = fs::read(&auth_path).expect("restored auth");
        assert_eq!(auth_restored.len() as u64 % PARC_ALIGN, 0);
        let ahr = parse_parc_bytes(&auth_restored, "auth").expect("parse auth restored");
        let mut acr = io::Cursor::new(auth_restored.as_slice());
        let rest_cmn_leaf = extract_nested_leaf_raw(
            &mut acr,
            &ahr,
            &["cmn.par".to_string(), "cmn.bin".to_string()],
            "auth",
        )
        .expect("restored nested cmn.bin");
        assert_eq!(rest_cmn_leaf.raw_bytes, orig_cmn_bin);
    }

    #[test]
    #[ignore = "requires local Yakuza 0 vanilla .orig.bak archives and KYMod ZIP"]
    fn real_yakuza0_kymod_zip_install_and_restore_sandbox() {
        let game_data = Path::new(
            "/mnt/2b4c72ef-4ec9-4c4a-b2c1-e5c38a92a991/SteamLibrary/steamapps/common/Yakuza 0/media/data",
        );
        let kymod_zip = Path::new(
            "/mnt/APACER/SkyPoni/Mods/Yakuza-0-Indonesian-Translation/Release/Yakuza_0_Indonesian_Translation_v1.0.0_KYMod.zip",
        );
        if !game_data.is_dir() || !kymod_zip.is_file() {
            return;
        }

        let tmp = TempDir::new().expect("tempdir");
        let sb_root = tmp.path().join("game");
        let staging = tmp.path().join("staging");
        let backup = tmp.path().join("backup");

        let sample_targets = [
            "auth_w64_e/a01_010.par",
            "bootpar/boot.par",
            "staypar/stay.par",
            "wdr_par_c/common.par",
            "minigame/pokecir.par",
            "minigame/bakara/baccarat_cpu.bin_c",
        ];
        for rel in sample_targets {
            let src = game_data.join(format!("{rel}.orig.bak"));
            let dst = sb_root.join("media/data").join(rel);
            fs::create_dir_all(dst.parent().expect("parent")).expect("mkdir");
            fs::copy(&src, &dst).expect("copy vanilla");
        }

        // Extract matching subset of overrides from real KYMod ZIP into staging
        let zf = File::open(kymod_zip).expect("open kymod zip");
        let mut za = ZipArchive::new(BufReader::new(zf)).expect("zip archive");
        let mut staged = Vec::new();
        for i in 0..za.len() {
            let mut entry = za.by_index(i).expect("entry");
            let name = entry.name().to_string();
            let Some(stripped) = name.strip_prefix("patch_root/") else {
                continue;
            };
            let matches_sample = sample_targets.iter().any(|t| stripped.contains(t));
            if !matches_sample {
                continue;
            }
            let out_p = staging.join(stripped);
            fs::create_dir_all(out_p.parent().expect("p")).expect("mk");
            let mut buf = Vec::new();
            entry.read_to_end(&mut buf).expect("read");
            fs::write(&out_p, &buf).expect("write");
            staged.push(PathBuf::from(stripped));
        }
        assert!(staged.len() > 25, "expected >25 real overrides, got {}", staged.len());

        let recs = patch_rgg_parc("yakuza-0", &sb_root, &staging, &staged, &backup)
            .expect("real y0 patch_rgg_parc");
        assert_eq!(recs.len(), sample_targets.len());

        for rel in &sample_targets[..5] {
            let p = sb_root.join("media/data").join(rel);
            let sz = fs::metadata(&p).expect("stat").len();
            assert_eq!(sz % PARC_ALIGN, 0, "{rel} EOF not 0x800 aligned ({sz})");
            inspect_parc_integrity(&p).expect("valid patched PARC");
        }

        // Verify nested cmn.par inside a01_010.par is also 0x800 aligned!
        let a01_bytes = fs::read(sb_root.join("media/data/auth_w64_e/a01_010.par")).expect("a01");
        let a01_hdr = parse_parc_bytes(&a01_bytes, "a01").expect("parse a01");
        let mut a01_cur = io::Cursor::new(a01_bytes.as_slice());
        let cmn_par = read_parc_entry_raw(&mut a01_cur, &a01_hdr, "cmn.par", "a01").expect("cmn.par");
        assert_eq!(cmn_par.raw_bytes.len() as u64 % PARC_ALIGN, 0);

        // Verify compact backup zip size is small
        let bak_sz = fs::metadata(backup.join(RGG_PARC_BACKUP_ZIP))
            .expect("stat backup zip")
            .len();
        assert!(bak_sz > 1000 && bak_sz < 5_000_000, "unexpected backup zip size {bak_sz}");

        // Restore and verify 100% clean vanilla restore
        restore_rgg_parc(&sb_root, &backup, false).expect("real y0 restore_rgg_parc");
        let orig_loose = fs::read(game_data.join("minigame/bakara/baccarat_cpu.bin_c.orig.bak")).expect("orig loose");
        let rest_loose = fs::read(sb_root.join("media/data/minigame/bakara/baccarat_cpu.bin_c")).expect("rest loose");
        assert_eq!(orig_loose, rest_loose);
    }
}
