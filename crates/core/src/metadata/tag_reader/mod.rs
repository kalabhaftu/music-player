//! Tag reading (TrackReader.cs + TagLib# parity). Reads every supported
//! container directly: ID3v1/v2, FLAC Xiph, MP4 ilst, Ogg/Opus, WAV (RIFF
//! INFO + embedded ID3), ASF/WMA, APEv2, AIFF, DSF, DFF, TTA, and ADTS AAC.
//!
//! Container naming follows TagLib's `MimeType` strings ("taglib/wav", ...)
//! so `TrackDetails` renders the same audio format rows as the original app.

mod fields;
mod flac;
mod id3;
mod misc_formats;
mod mp4;
mod ogg;
mod wav_asf_ape;

pub use fields::*;
pub use flac::*;
pub(crate) use id3::*;
use misc_formats::*;
pub(crate) use mp4::*;
use ogg::*;
use wav_asf_ape::*;


use crate::metadata::artwork::{save_artwork_to_cache, save_artwork_to_cache_in};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Default)]
pub struct ExtractedTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub year: u32,
    pub track_number: u32,
    pub duration_ms: u64,
    pub artwork_path: Option<String>,
    pub has_lyrics: bool,
    /// Embedded USLT/SYLT (ID3) or WM/Lyrics (ASF) text when present.
    pub lyrics: Option<String>,
}

/// `TrackInformation.Read` result (TrackDetails record).
#[derive(Debug, Clone)]
pub struct TrackDetails {
    pub path: String,
    pub container: String,
    pub duration_ms: u64,
    pub bitrate_kbps: u32,
    pub sample_rate_hz: u32,
    pub bits_per_sample: u32,
    pub file_size: u64,
    pub modified_utc: DateTime<Utc>,
}

/// Where extracted artwork bytes are written.
pub(crate) enum ArtSink<'a> {
    Global,
    Dir(&'a Path),
    None,
}

impl ArtSink<'_> {
    fn save(&self, data: &[u8]) -> Option<String> {
        if data.is_empty() {
            return None;
        }
        let target: PathBuf = match self {
            ArtSink::None => return None,
            ArtSink::Global => save_artwork_to_cache(data).ok()?,
            ArtSink::Dir(dir) => {
                std::fs::create_dir_all(dir).ok()?;
                save_artwork_to_cache_in(dir, data).ok()?
            }
        };
        Some(target.to_string_lossy().to_string())
    }
}

fn file_ext(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Multi-value display join (TagLib joins value lists with "; ").
fn join_values(values: &[String]) -> Option<String> {
    let joined = values
        .iter()
        .filter(|v| !v.trim().is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if joined.trim().is_empty() {
        None
    } else {
        Some(joined)
    }
}

fn first_value(values: &[String]) -> Option<String> {
    values.iter().find(|v| !v.trim().is_empty()).cloned()
}

/// True when the text would be usable lyrics (Lyrics.HasUsableContent port).
fn has_usable_lyrics(text: &str) -> bool {
    if text.trim().is_empty() {
        return false;
    }
    let doc = crate::lyrics::parse_lrc(text);
    doc.lines.iter().any(|l| !l.text.trim().is_empty())
        || !crate::lyrics::plain_text(text).trim().is_empty()
}

/// Reads tags for any supported container, saving artwork to the global cache.
pub fn read_tags<P: AsRef<Path>>(path: P) -> ExtractedTags {
    let cache = crate::metadata::artwork_cache_dir();
    read_tags_in_cache(path, &cache)
}

/// Same, but artwork is written under `cache_dir` (scan-session parity with
/// `TrackReader.Read(path, artworkCache)`).
pub fn read_tags_in_cache<P: AsRef<Path>>(path: P, cache_dir: &Path) -> ExtractedTags {
    let engine = super::composite::HybridMetadataEngine::new();
    engine
        .read_metadata(path.as_ref(), Some(cache_dir))
        .unwrap_or_else(|_| legacy_read_tags_with_sink(path.as_ref(), ArtSink::Dir(cache_dir)))
}

pub fn legacy_read_tags_in_cache(path: &Path, cache_dir: Option<&Path>) -> ExtractedTags {
    let sink = match cache_dir {
        Some(dir) => ArtSink::Dir(dir),
        None => ArtSink::None,
    };
    legacy_read_tags_with_sink(path, sink)
}

pub(crate) fn legacy_read_tags_with_sink(path: &Path, sink: ArtSink<'_>) -> ExtractedTags {
    match file_ext(path).as_str() {
        "dff" => ExtractedTags {
            duration_ms: crate::metadata::read_dff_duration_ms(path),
            ..Default::default()
        },
        "mp3" => read_id3_container(path, sink).unwrap_or_default(),
        "flac" => read_flac_file(path, sink).unwrap_or_default(),
        "m4a" | "mp4" | "m4b" => read_mp4_file(path, sink).unwrap_or_default(),
        "ogg" | "oga" | "opus" => read_ogg_file(path, sink).unwrap_or_default(),
        "wav" | "wave" => read_wav_file(path, sink).unwrap_or_default(),
        "wma" => read_asf_file(path, sink).unwrap_or_default(),
        "aif" | "aiff" => read_aiff_file(path, sink).unwrap_or_default(),
        "ape" | "wv" | "mpc" => read_ape_container(path, sink).unwrap_or_default(),
        "dsf" => read_dsf_file(path, sink).unwrap_or_default(),
        "tta" => read_tta_file(path, sink).unwrap_or_default(),
        "aac" => read_aac_file(path, sink).unwrap_or_default(),
        _ => ExtractedTags::default(),
    }
}

/// `TrackInformation.Read` port: container + duration + audio quality.
pub fn inspect_file(path: &Path) -> Option<TrackDetails> {
    let engine = super::composite::HybridMetadataEngine::new();
    engine
        .inspect_file(path)
        .ok()
        .or_else(|| legacy_inspect_file(path))
}

pub fn legacy_inspect_file(path: &Path) -> Option<TrackDetails> {
    let info = std::fs::metadata(path).ok()?;
    let full = crate::normalize_windows_path(
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
    )
    .to_string_lossy()
    .to_string();
    let modified: DateTime<Utc> = info
        .modified()
        .map(DateTime::from)
        .unwrap_or_else(|_| Utc::now());
    let ext = file_ext(path);
    let size = info.len();
    let quality = match ext.as_str() {
        "dff" => {
            let duration = crate::metadata::read_dff_duration_ms(path);
            Quality {
                container: "taglib/dff",
                duration_ms: duration,
                bitrate_kbps: bitrate_from_size(size, duration),
                sample_rate_hz: 0,
                bits_per_sample: 0,
            }
        }
        "mp3" => {
            let (duration, bitrate) = mp3_duration_and_bitrate(path);
            Quality {
                container: "taglib/mpeg",
                duration_ms: duration,
                bitrate_kbps: bitrate,
                sample_rate_hz: mp3_sample_rate(path).unwrap_or(0),
                bits_per_sample: 0,
            }
        }
        "flac" => {
            let q = flac_quality(path, size);
            Quality {
                container: "taglib/x-flac",
                ..q
            }
        }
        "m4a" | "mp4" | "m4b" => {
            let q = mp4_quality(path, size);
            Quality {
                container: "taglib/mp4",
                ..q
            }
        }
        "ogg" | "oga" => {
            let q = ogg_quality(path, size);
            Quality {
                container: "taglib/ogg",
                ..q
            }
        }
        "opus" => {
            let q = ogg_quality(path, size);
            Quality {
                container: "taglib/opus",
                ..q
            }
        }
        "wav" | "wave" => {
            let q = wav_quality(path);
            Quality {
                container: "taglib/wav",
                ..q
            }
        }
        "wma" => {
            let q = asf_quality(path);
            Quality {
                container: "taglib/asf",
                ..q
            }
        }
        "aif" | "aiff" => {
            let q = aiff_quality(path);
            Quality {
                container: "taglib/aiff",
                ..q
            }
        }
        "dsf" => {
            let q = dsf_quality(path);
            Quality {
                container: "taglib/dsf",
                ..q
            }
        }
        "tta" => {
            let q = tta_quality(path);
            Quality {
                container: "taglib/tta",
                ..q
            }
        }
        "aac" => {
            let data = std::fs::read(path).unwrap_or_default();
            let (duration, bitrate, sample_rate) = aac_adts_quality(&data);
            Quality {
                container: "taglib/aac",
                duration_ms: duration,
                bitrate_kbps: bitrate,
                sample_rate_hz: sample_rate,
                bits_per_sample: 0,
            }
        }
        "ape" => Quality {
            container: "taglib/ape",
            ..Default::default()
        },
        "wv" => {
            let q = wavpack_quality(path);
            Quality {
                container: "taglib/wavpack",
                ..q
            }
        }
        "mpc" => Quality {
            container: "taglib/mpc",
            ..Default::default()
        },
        _ => return None,
    };
    Some(TrackDetails {
        path: full,
        container: quality.container.to_string(),
        duration_ms: quality.duration_ms,
        bitrate_kbps: quality.bitrate_kbps,
        sample_rate_hz: quality.sample_rate_hz,
        bits_per_sample: quality.bits_per_sample,
        file_size: size,
        modified_utc: modified,
    })
}

#[derive(Debug, Clone, Default)]
struct Quality {
    container: &'static str,
    duration_ms: u64,
    bitrate_kbps: u32,
    sample_rate_hz: u32,
    bits_per_sample: u32,
}

fn bitrate_from_size(size: u64, duration_ms: u64) -> u32 {
    if duration_ms == 0 {
        0
    } else {
        ((size * 8).saturating_mul(1000) / duration_ms / 1000) as u32
    }
}

