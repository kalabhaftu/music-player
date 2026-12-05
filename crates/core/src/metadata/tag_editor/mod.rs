//! `TagEditor` port: backup history plus per-container tag writers.
//!
//! The C# version leans on TagLib#'s unified `Tag` abstraction; here every
//! container carries its own writer that mirrors the read-side mappings in
//! `tag_reader.rs` so a save → read round trip is stable:
//!
//! - MP3/AAC: surgical ID3v2 head replacement that preserves unknown and
//!   binary frames verbatim.
//! - WAV/AIFF: the `ID3` chunk body is replaced inside the container.
//! - DSF: the ID3 payload is appended after the audio stream and the metadata
//!   pointer/total size in the DSD chunk are updated.
//! - FLAC: metadata blocks are rebuilt (VORBIS_COMMENT / PICTURE).
//! - APE (ape/wv/mpc): the APEv2 tag range is replaced, keeping any trailing
//!   ID3v1 block.
//! - ASF (wma): the header objects are rebuilt; stream data stays raw.
//! - MP4 (m4a/m4b/mp4): the `moov/udta/meta/ilst` chain is rebuilt with
//!   size-chain awareness; audio atoms are untouched.
//! - OGG/OGA/OPUS: tag writing is not implemented; saves fail explicitly
//!   before a backup or staged copy is created.
//! - DFF/TTA: saving is not supported and fails with "unsupported format",
//!   leaving the file bytes intact (TagLib parity).

mod ape;
mod asf;
mod flac;
mod id3;
mod mp4;
mod riff_dsf;
mod validation;

use ape::*;
use asf::*;
use flac::*;
use id3::*;
use mp4::*;
use riff_dsf::*;
use validation::*;


use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use sha2::{Digest, Sha256};

use crate::lock::FilePathLock;
use crate::metadata::tag_reader::{
    decode_id3_strings, decode_ilst_name, is_common_field, mp4_data_payloads,
    mp4_freeform_key, normalize_v22_frame_id, parse_vorbis_comments, split_id3_string,
    ADDITIONAL_STANDARD_FIELDS,
};
use crate::models::{TagBackup, TagEdit};

const BACKUP_RETENTION_PER_TRACK: usize = 5;
const DEFAULT_BACKUP_MAX_TOTAL_BYTES: u64 = 100 * 1024 * 1024;

// ======================================================================
// Container dispatch
// ======================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveContainer {
    /// ID3v2 at the head of an MPEG audio stream (.mp3).
    Id3Head,
    /// ID3v2 at the head of an ADTS stream (.aac).
    Id3HeadAac,
    /// RIFF/WAVE container with an `ID3 ` chunk.
    Wav,
    /// FORM/AIFF container with an `ID3 ` chunk.
    Aiff,
    /// DSD stream with a metadata pointer to an ID3v2 tail tag.
    Dsf,
    /// FLAC metadata blocks.
    Flac,
    /// ASF header objects (.wma).
    Asf,
    /// APEv2 item collections (.ape/.wv/.mpc).
    Ape,
    /// QuickTime atoms (.m4a/.m4b/.mp4).
    Mp4,
    /// Tag reading is supported, but writing is not implemented for .ogg family.
    UnsupportedTagWrite,
    /// Saving this container is not supported.
    FailUnsupported,
}

impl SaveContainer {
    fn resolve(extension: &str) -> Self {
        match extension {
            "mp3" => SaveContainer::Id3Head,
            "aac" => SaveContainer::Id3HeadAac,
            "wav" | "wave" => SaveContainer::Wav,
            "aif" | "aiff" => SaveContainer::Aiff,
            "dsf" => SaveContainer::Dsf,
            "flac" => SaveContainer::Flac,
            "wma" => SaveContainer::Asf,
            "ape" | "wv" | "mpc" => SaveContainer::Ape,
            "m4a" | "m4b" | "mp4" => SaveContainer::Mp4,
            "ogg" | "oga" | "opus" => SaveContainer::UnsupportedTagWrite,
            // .dff and .tta plus anything unrecognized: TagLib reports
            // "unsupported format" for these extensions.
            _ => SaveContainer::FailUnsupported,
        }
    }

    /// `TagEditor.FormatFor`: which custom-field storage a file format uses.
    fn custom_format(extension: &str) -> Option<&'static str> {
        match extension {
            "flac" | "ogg" | "oga" | "opus" => Some("xiph"),
            "wma" => Some("asf"),
            "ape" | "wv" | "mpc" => Some("ape"),
            "mp3" | "wav" | "wave" | "aif" | "aiff" | "aac" | "tta" | "dsf" | "dff" => Some("id3"),
            _ => None,
        }
    }
}

// ======================================================================
// TagEditor
// ======================================================================

pub struct TagEditor {
    backup_directory: PathBuf,
    max_total_bytes: u64,
}

impl TagEditor {
    pub fn new<P: AsRef<Path>>(backup_directory: P) -> Self {
        Self {
            backup_directory: backup_directory.as_ref().to_path_buf(),
            max_total_bytes: DEFAULT_BACKUP_MAX_TOTAL_BYTES,
        }
    }

    pub fn with_max_total_bytes(mut self, max_bytes: u64) -> Self {
        self.max_total_bytes = max_bytes;
        self
    }

    pub fn backup_directory(&self) -> &Path {
        &self.backup_directory
    }

    /// Computes the 10-character hex suffix of the SHA-256 hash of the canonical full file path.
    pub fn backup_suffix<P: AsRef<Path>>(path: P) -> String {
        let full_path = crate::normalize_windows_path(
            fs::canonicalize(path.as_ref()).unwrap_or_else(|_| path.as_ref().to_path_buf()),
        )
        .to_string_lossy()
        .to_string();
        let mut hasher = Sha256::new();
        hasher.update(full_path.as_bytes());
        let hash = hasher.finalize();
        let hex_str: String = hash.iter().map(|b| format!("{:02X}", b)).collect();
        hex_str[..10].to_string()
    }

    /// Lists up to 5 of the most recent backups for a given track file, ordered newest first.
    pub fn list_backups<P: AsRef<Path>>(&self, path: P) -> Vec<TagBackup> {
        let original = path.as_ref();
        let suffix = Self::backup_suffix(original);
        let orig_str = original.to_string_lossy().to_string();

        if !self.backup_directory.exists() {
            return Vec::new();
        }

        let mut backups = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.backup_directory) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Some(file_name) = p.file_name().and_then(|n| n.to_str()) {
                    if file_name.contains(&format!("-{}-", suffix)) && file_name.ends_with(".bak") {
                        let created = Self::parse_backup_stamp(&p);
                        backups.push(TagBackup {
                            original_path: orig_str.clone(),
                            backup_path: p.to_string_lossy().to_string(),
                            created_utc: created,
                        });
                    }
                }
            }
        }

        backups.sort_by(|a, b| {
            b.created_utc
                .cmp(&a.created_utc)
                .then_with(|| b.backup_path.cmp(&a.backup_path))
        });
        backups.truncate(BACKUP_RETENTION_PER_TRACK);
        backups
    }

    /// Saves updated tags to an audio file: stage a copy, back up the
    /// original, rewrite the staged copy, then replace the original.
    pub fn save<P: AsRef<Path>>(
        &self,
        path: P,
        edit: &TagEdit,
    ) -> Result<TagBackup, Box<dyn std::error::Error>> {
        let original = full_path(path.as_ref());
        if let Ok(metadata) = fs::metadata(&original) {
            if metadata.permissions().readonly() {
                return Err("The file is marked read-only in Windows. Please uncheck 'Read-only' in file properties to edit its tags.".into());
            }
        }
        let _path_mutex = FilePathLock::acquire(&original);
        fs::create_dir_all(&self.backup_directory)?;

        let extension = file_extension(&original);
        let container = SaveContainer::resolve(&extension);

        // TagLib's AudioTags.Open fails for unsupported containers before any
        // field validation runs, so mirror that order here.
        if container == SaveContainer::FailUnsupported {
            return Err("unsupported format".into());
        }
        if container == SaveContainer::UnsupportedTagWrite {
            return Err(
                "Tag editing is not available for OGG, OGA, or Opus files yet. The file was not changed."
                    .into(),
            );
        }

        let plan = build_edit_plan(edit)?;
        let custom = validated_custom_fields(
            edit.custom_fields.as_ref(),
            SaveContainer::custom_format(&extension),
        )?;
        let mut plan = plan;
        plan.custom = custom;

        let backup_path = self.new_backup_path(&original);
        let backup_stage = backup_stage_path(&backup_path);
        let staged = temporary_path(&original, "stage");

        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            fs::copy(&original, &staged)?;
            fs::copy(&original, &backup_stage)?;
            let data = fs::read(&staged)?;
            let rewritten = rewrite_staged(container, &plan, data)?;
            if let Some(bytes) = rewritten {
                fs::write(&staged, bytes)?;
            }
            fs::rename(&backup_stage, &backup_path)?;
            safe_atomic_replace(&staged, &original)?;
            Ok(())
        })();

        // The original is untouched whenever the rewrite or rename failed.
        let _ = fs::remove_file(&staged);
        let _ = fs::remove_file(&backup_stage);
        result?;
        self.prune_backup_files();
        Ok(TagBackup {
            original_path: original.to_string_lossy().to_string(),
            backup_path: backup_path.to_string_lossy().to_string(),
            created_utc: Self::parse_backup_stamp(&backup_path),
        })
    }

    /// Restores a backup snapshot, first preserving the current file as a new
    /// undo snapshot (RestoreCore port).
    pub fn restore(&self, backup: &TagBackup) -> Result<TagBackup, Box<dyn std::error::Error>> {
        let original = full_path(Path::new(&backup.original_path));
        let source = full_path(Path::new(&backup.backup_path));
        if !self.is_managed_backup(&original, &source) {
            return Err("The selected backup does not belong to this track's Music Player backup history.".into());
        }
        if !source.exists() {
            return Err("The saved tag backup is missing.".into());
        }

        let _path_mutex = FilePathLock::acquire(&original);
        fs::create_dir_all(&self.backup_directory)?;
        let undo_backup = self.new_backup_path(&original);
        let backup_stage = backup_stage_path(&undo_backup);
        let restore_stage = temporary_path(&original, "restore");

        let result = (|| -> Result<(), Box<dyn std::error::Error>> {
            fs::copy(&original, &backup_stage)?;
            fs::copy(&source, &restore_stage)?;
            fs::rename(&backup_stage, &undo_backup)?;
            safe_atomic_replace(&restore_stage, &original)?;
            Ok(())
        })();

        let _ = fs::remove_file(&restore_stage);
        let _ = fs::remove_file(&backup_stage);
        result?;
        self.prune_backup_files();
        Ok(TagBackup {
            original_path: original.to_string_lossy().to_string(),
            backup_path: undo_backup.to_string_lossy().to_string(),
            created_utc: Self::parse_backup_stamp(&undo_backup),
        })
    }

    /// True when the candidate lives in this editor's backup directory and
    /// carries the original's path suffix (IsManagedBackup port).
    fn is_managed_backup(&self, original: &Path, candidate: &Path) -> bool {
        let candidate_dir = candidate.parent().map(|p| full_path(p));
        let Some(directory) = candidate_dir else {
            return false;
        };
        let same_dir = directory
            .to_string_lossy()
            .eq_ignore_ascii_case(self.backup_directory.to_string_lossy().as_ref());
        if !same_dir {
            return false;
        }
        let Some(name) = candidate.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        name.contains(&format!("-{}-", Self::backup_suffix(original)))
    }

    fn new_backup_path(&self, original: &Path) -> PathBuf {
        let stamp = backup_stamp_now();
        let suffix = Self::backup_suffix(original);
        self.backup_directory
            .join(format!("{}-{}-{}.bak", stamp, suffix, unique_token()))
    }

    fn parse_backup_stamp(path: &Path) -> DateTime<Utc> {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return file_modified_utc(path);
        };
        parse_backup_stamp_text(name).unwrap_or_else(|| file_modified_utc(path))
    }

    /// Deletes the oldest backups beyond the per-track retention window
    /// (PruneBackupFiles port).
    fn prune_backup_files(&self) {
        let Ok(entries) = fs::read_dir(&self.backup_directory) else {
            return;
        };
        let mut groups: BTreeMap<String, Vec<(String, String, String, PathBuf)>> = BTreeMap::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.to_ascii_lowercase().ends_with(".bak") {
                continue;
            }
            let parts: Vec<&str> = name.split('-').collect();
            if parts.len() != 4 || !parts[3].to_ascii_lowercase().ends_with(".bak") {
                continue;
            }
            groups.entry(parts[2].to_string()).or_default().push((
                parts[0].to_string(),
                parts[1].to_string(),
                parts[3].to_string(),
                path.clone(),
            ));
        }
        for mut group in groups.into_values() {
            group.sort_by(|a, b| (&b.0, &b.1, &b.2).cmp(&(&a.0, &a.1, &a.2)));
            for (_, _, _, path) in group.into_iter().skip(BACKUP_RETENTION_PER_TRACK) {
                let _ = fs::remove_file(path);
            }
        }
        if self.max_total_bytes > 0 {
            let _ = prune_backup_directory_to_bytes(&self.backup_directory, self.max_total_bytes);
        }
    }
}

/// Returns `(file_count, total_bytes)` for all `.bak` files in `dir`.
pub fn backup_directory_stats(dir: &Path) -> (usize, u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return (0, 0);
    };
    let mut count = 0usize;
    let mut bytes = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("bak"))
            .unwrap_or(false)
        {
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    count += 1;
                    bytes = bytes.saturating_add(meta.len());
                }
            }
        }
    }
    (count, bytes)
}

/// Removes all `.bak` files in `dir`, returning the number of removed files.
pub fn clear_backup_directory(dir: &Path) -> usize {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("bak"))
            .unwrap_or(false)
        {
            if fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

/// Evicts oldest `.bak` files from `dir` until total byte size is at or below
/// `max_bytes` (preserving at least the single newest backup file if non-empty).
pub fn prune_backup_directory_to_bytes(dir: &Path, max_bytes: u64) -> usize {
    if max_bytes == 0 {
        return 0;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut files: Vec<(DateTime<Utc>, u64, PathBuf)> = Vec::new();
    let mut total: u64 = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("bak"))
            .unwrap_or(false)
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let len = meta.len();
        let stamp = TagEditor::parse_backup_stamp(&path);
        total = total.saturating_add(len);
        files.push((stamp, len, path));
    }
    if total <= max_bytes || files.len() <= 1 {
        return 0;
    }
    // Sort oldest first so we evict the stalest backups first, always leaving the newest one.
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut removed = 0usize;
    let limit = files.len().saturating_sub(1);
    for (_, len, path) in files.into_iter().take(limit) {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
            removed += 1;
        }
    }
    removed
}

fn backup_stage_path(backup_path: &Path) -> PathBuf {
    let name = backup_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut stage = backup_path.to_path_buf();
    stage.set_file_name(format!("{}.partial", name));
    stage
}

/// `.musicplayer-{purpose}-{token}{extension}` in the file's own directory.
fn temporary_path(original: &Path, purpose: &str) -> PathBuf {
    let extension = original
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    original.with_file_name(format!(
        ".musicplayer-{}-{}{}",
        purpose,
        unique_token(),
        extension
    ))
}

/// Atomically replaces target with source, with safe rollback and fallback
/// handling for Windows filesystem semantics.
fn safe_atomic_replace(source: &Path, target: &Path) -> std::io::Result<()> {
    if fs::rename(source, target).is_ok() {
        return Ok(());
    }
    let old_backup = temporary_path(target, "old_backup");
    if fs::rename(target, &old_backup).is_ok() {
        match fs::rename(source, target) {
            Ok(()) => {
                let _ = fs::remove_file(&old_backup);
                Ok(())
            }
            Err(e) => {
                let _ = fs::rename(&old_backup, target);
                Err(e)
            }
        }
    } else {
        fs::copy(source, target)?;
        let _ = fs::remove_file(source);
        Ok(())
    }
}

/// Cleans up any leftover `.musicplayer-*` or `.tmp` files in a directory after a crash.
pub fn clean_stale_temp_files(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                if name.starts_with(".musicplayer-") || name.ends_with(".tmp") || name.ends_with(".partial") {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

static LAST_TIMESTAMP_MILLIS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

fn backup_stamp_now() -> String {
    let now_ms = Utc::now().timestamp_millis();
    let stamp_ms = loop {
        let prev = LAST_TIMESTAMP_MILLIS.load(Ordering::Relaxed);
        let next = if now_ms > prev { now_ms } else { prev + 1 };
        if LAST_TIMESTAMP_MILLIS
            .compare_exchange_weak(prev, next, Ordering::SeqCst, Ordering::Relaxed)
            .is_ok()
        {
            break next;
        }
    };
    let dt = DateTime::from_timestamp_millis(stamp_ms).unwrap_or_else(|| Utc::now());
    format!(
        "{}{:03}",
        dt.format("%Y%m%d-%H%M%S"),
        dt.timestamp_subsec_millis()
    )
}

/// Parses the leading `yyyyMMdd-HHmmssfff` stamp of a backup file name.
fn parse_backup_stamp_text(name: &str) -> Option<DateTime<Utc>> {
    if name.len() < 18 {
        return None;
    }
    let text = &name[..18];
    let date = NaiveDate::parse_from_str(&text[..8], "%Y%m%d").ok()?;
    let hour: u32 = text[9..11].parse().ok()?;
    let minute: u32 = text[11..13].parse().ok()?;
    let second: u32 = text[13..15].parse().ok()?;
    let millis: u32 = text[15..18].parse().ok()?;
    if hour > 23 || minute > 59 || second > 59 || millis > 999 {
        return None;
    }
    Some(
        NaiveDateTime::new(date, chrono::NaiveTime::from_hms_milli_opt(hour, minute, second, millis)?)
            .and_utc(),
    )
}

fn file_modified_utc(path: &Path) -> DateTime<Utc> {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .map(|t| DateTime::<Utc>::from(t))
        .unwrap_or_else(|_| Utc::now())
}

static UNIQUE_COUNTER: AtomicU32 = AtomicU32::new(0);

/// Replaces the C# `Guid.NewGuid()` token in file names: a hex string without
/// separators, unique enough for same-second operations.
fn unique_token() -> String {
    let counter = UNIQUE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut hasher = Sha256::new();
    hasher.update(Utc::now().timestamp_nanos_opt().unwrap_or_default().to_le_bytes());
    hasher.update(counter.to_le_bytes());
    hasher.update(std::process::id().to_le_bytes());
    hasher.update(backup_stamp_now().as_bytes());
    let hash = hasher.finalize();
    let hex: String = hash.iter().map(|b| format!("{:02x}", b)).collect();
    hex[..32].to_string()
}

/// Absolute, normalized path (Path.GetFullPath without symlink resolution).
fn full_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    crate::normalize_windows_path(&absolute)
}

fn file_extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

