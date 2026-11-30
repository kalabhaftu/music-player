//! Parsing and resolving CUE album sheets without changing the source audio.

use std::path::{Path, PathBuf};

/// A single audio track described by a CUE sheet. Positions use CD frames
/// (75 frames per second), avoiding cumulative rounding errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueTrack {
    pub number: u32,
    pub source: PathBuf,
    pub title: String,
    pub performer: String,
    pub start_frame: u64,
    pub end_frame: Option<u64>,
}

impl CueTrack {
    pub fn start_ms(&self) -> u64 {
        self.start_frame.saturating_mul(1000) / 75
    }
    pub fn end_ms(&self) -> Option<u64> {
        self.end_frame.map(|frame| frame.saturating_mul(1000) / 75)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CueSheet {
    pub title: String,
    pub performer: String,
    pub genre: String,
    pub year: Option<u32>,
    pub tracks: Vec<CueTrack>,
}

struct PendingTrack {
    number: u32,
    source: PathBuf,
    title: String,
    performer: String,
    start_frame: Option<u64>,
    audio: bool,
}

fn text_argument(value: &str) -> Result<String, String> {
    let value = value.trim();
    if let Some(quoted) = value.strip_prefix('"') {
        let end = quoted.find('"').ok_or("Unclosed quoted CUE value")?;
        Ok(quoted[..end].to_string())
    } else {
        Ok(value.to_string())
    }
}

fn file_argument(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.starts_with('"') {
        return text_argument(value);
    }
    let (file, _) = value
        .rsplit_once(char::is_whitespace)
        .ok_or("CUE FILE is missing its type")?;
    Ok(file.trim().to_string())
}

fn parse_frame(value: &str) -> Result<u64, String> {
    let mut parts = value.split(':');
    let minutes = parts
        .next()
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or("Invalid CUE minutes")?;
    let seconds = parts
        .next()
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or("Invalid CUE seconds")?;
    let frames = parts
        .next()
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or("Invalid CUE frames")?;
    if parts.next().is_some() || seconds >= 60 || frames >= 75 {
        return Err("Invalid CUE timestamp".into());
    }
    minutes
        .checked_mul(60)
        .and_then(|v| v.checked_add(seconds))
        .and_then(|v| v.checked_mul(75))
        .and_then(|v| v.checked_add(frames))
        .ok_or_else(|| "CUE timestamp is too large".into())
}

/// Parse a sheet using the sheet's path to resolve relative FILE entries.
/// Files are not opened here, so callers can report unavailable media separately.
pub fn parse_cue(text: &str, sheet_path: &Path) -> Result<CueSheet, String> {
    let base = sheet_path.parent().unwrap_or_else(|| Path::new(""));
    let mut sheet = CueSheet {
        title: String::new(),
        performer: String::new(),
        genre: String::new(),
        year: None,
        tracks: Vec::new(),
    };
    let mut source: Option<PathBuf> = None;
    let mut pending: Vec<PendingTrack> = Vec::new();
    for (line_index, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let (keyword, value) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let result: Result<(), String> = (|| {
            match keyword.to_ascii_uppercase().as_str() {
                "FILE" => {
                    let name = file_argument(value)?;
                    if name.is_empty() {
                        return Err("Empty CUE FILE name".into());
                    }
                    let path = Path::new(&name);
                    source = Some(if path.is_absolute() {
                        path.to_path_buf()
                    } else {
                        base.join(path)
                    });
                }
                "TRACK" => {
                    let mut parts = value.split_whitespace();
                    let number = parts
                        .next()
                        .and_then(|s| s.parse::<u32>().ok())
                        .filter(|n| *n > 0)
                        .ok_or("Invalid CUE track number")?;
                    let track_type = parts.next().ok_or("Missing CUE track type")?;
                    let source = source.clone().ok_or("CUE TRACK appears before FILE")?;
                    if pending.iter().any(|t| t.number == number) {
                        return Err("Duplicate CUE track number".into());
                    }
                    pending.push(PendingTrack {
                        number,
                        source,
                        title: String::new(),
                        performer: String::new(),
                        start_frame: None,
                        audio: track_type.eq_ignore_ascii_case("AUDIO"),
                    });
                }
                "INDEX" => {
                    let (index, timestamp) = value
                        .trim()
                        .split_once(char::is_whitespace)
                        .ok_or("Invalid CUE INDEX")?;
                    if index == "01" {
                        let track = pending.last_mut().ok_or("CUE INDEX appears before TRACK")?;
                        if track.start_frame.is_some() {
                            return Err("Duplicate CUE INDEX 01".into());
                        }
                        track.start_frame = Some(parse_frame(timestamp.trim())?);
                    }
                }
                "TITLE" | "PERFORMER" => {
                    let text = text_argument(value)?;
                    if let Some(track) = pending.last_mut() {
                        if keyword.eq_ignore_ascii_case("TITLE") {
                            track.title = text;
                        } else {
                            track.performer = text;
                        }
                    } else if keyword.eq_ignore_ascii_case("TITLE") {
                        sheet.title = text;
                    } else {
                        sheet.performer = text;
                    }
                }
                "REM" => {
                    let (key, val) = value
                        .trim()
                        .split_once(char::is_whitespace)
                        .unwrap_or((value.trim(), ""));
                    if key.eq_ignore_ascii_case("GENRE") {
                        sheet.genre = text_argument(val)?;
                    }
                    if key.eq_ignore_ascii_case("DATE") {
                        sheet.year = text_argument(val)?.get(..4).and_then(|s| s.parse().ok());
                    }
                }
                _ => {}
            }
            Ok(())
        })();
        result.map_err(|error| format!("CUE line {}: {}", line_index + 1, error))?;
    }
    for (index, track) in pending.iter().enumerate() {
        if !track.audio {
            continue;
        }
        let start_frame = track
            .start_frame
            .ok_or_else(|| format!("CUE track {} has no INDEX 01", track.number))?;
        let end_frame = pending
            .get(index + 1)
            .filter(|next| next.source == track.source)
            .and_then(|next| next.start_frame);
        if end_frame.is_some_and(|end| end <= start_frame) {
            return Err(format!("CUE track {} has an invalid end", track.number));
        }
        sheet.tracks.push(CueTrack {
            number: track.number,
            source: track.source.clone(),
            title: if track.title.is_empty() {
                format!("Track {:02}", track.number)
            } else {
                track.title.clone()
            },
            performer: if track.performer.is_empty() {
                sheet.performer.clone()
            } else {
                track.performer.clone()
            },
            start_frame,
            end_frame,
        });
    }
    if sheet.tracks.is_empty() {
        return Err("CUE sheet contains no audio tracks".into());
    }
    Ok(sheet)
}

/// Read a UTF-8, UTF-16, or system-legacy-encoded CUE sheet from disk.
pub fn read_cue(path: &Path) -> Result<CueSheet, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(1024 * 1024 + 1).read_to_end(&mut bytes))
        .map_err(|e| format!("Could not read CUE sheet: {e}"))?;
    if bytes.len() > 1024 * 1024 {
        return Err("CUE sheet exceeds 1 MiB".into());
    }
    let text = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        if (bytes.len() - 2) % 2 != 0 {
            return Err("Invalid UTF-16 CUE sheet".into());
        }
        let words: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|b| {
                if little {
                    u16::from_le_bytes([b[0], b[1]])
                } else {
                    u16::from_be_bytes([b[0], b[1]])
                }
            })
            .collect();
        String::from_utf16(&words).map_err(|_| "Invalid UTF-16 CUE sheet")?
    } else {
        match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) => decode_legacy_encoding(&error.into_bytes()),
        }
    };
    parse_cue(text.strip_prefix('\u{feff}').unwrap_or(&text), path)
}

/// CUE sheets produced by Windows ripping tools often use the system ANSI code
/// page, which varies by locale. Decode with that page on Windows; CP-1252 is
/// the portable fallback for CUE files opened on other platforms.
fn decode_legacy_encoding(bytes: &[u8]) -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_ACP};
        if bytes.len() <= i32::MAX as usize {
            let input_len = bytes.len() as i32;
            let needed = unsafe {
                MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), input_len, std::ptr::null_mut(), 0)
            };
            if needed > 0 {
                let mut wide = vec![0u16; needed as usize];
                let written = unsafe {
                    MultiByteToWideChar(
                        CP_ACP,
                        0,
                        bytes.as_ptr(),
                        input_len,
                        wide.as_mut_ptr(),
                        needed,
                    )
                };
                if written > 0 {
                    wide.truncate(written as usize);
                    if let Ok(text) = String::from_utf16(&wide) {
                        return text;
                    }
                }
            }
        }
    }

    decode_windows_1252(bytes)
}

fn decode_windows_1252(bytes: &[u8]) -> String {
    const WINDOWS_1252_EXTENSIONS: [char; 32] = [
        '\u{20ac}', '\u{0081}', '\u{201a}', '\u{0192}', '\u{201e}', '\u{2026}', '\u{2020}',
        '\u{2021}', '\u{02c6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008d}',
        '\u{017d}', '\u{008f}', '\u{0090}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}',
        '\u{2022}', '\u{2013}', '\u{2014}', '\u{02dc}', '\u{2122}', '\u{0161}', '\u{203a}',
        '\u{0153}', '\u{009d}', '\u{017e}', '\u{0178}',
    ];
    bytes
        .iter()
        .map(|byte| match byte {
            0x80..=0x9f => WINDOWS_1252_EXTENSIONS[(byte - 0x80) as usize],
            _ => char::from(*byte),
        })
        .collect()
}

const ENTRY_MARKER: &str = "#music-player-cue-";

pub fn entry_identity(path: &str) -> Option<(&Path, u32)> {
    let (sheet, number) = path.rsplit_once(ENTRY_MARKER)?;
    is_sheet(Path::new(sheet)).then_some((Path::new(sheet), number.parse().ok()?))
}

pub fn is_sheet(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cue"))
}

pub fn resolve_entry(path: &str) -> Option<CueTrack> {
    let (sheet, number) = entry_identity(path)?;
    read_cue(sheet)
        .ok()?
        .tracks
        .into_iter()
        .find(|track| track.number == number)
}

pub fn playable_exists(path: &str) -> bool {
    if entry_identity(path).is_some() {
        return resolve_entry(path).is_some_and(|chapter| chapter.source.is_file());
    }
    Path::new(path).is_file()
}

/// The track ID is derived from the sheet path and its declared track number.
/// Cataloguing a chapter leaves the full audio file available as a separate track.
pub fn catalog_tracks(
    sheet_path: &Path,
    artwork_cache: &Path,
    allow_source: impl Fn(&Path) -> bool,
) -> Result<Vec<crate::models::Track>, String> {
    use crate::metadata::HybridMetadataEngine;
    use crate::models::Track;
    use chrono::{DateTime, Utc};
    use std::collections::HashMap;

    let sheet_path = crate::scanner::scan::normalize_path(sheet_path);
    let sheet = read_cue(&sheet_path)?;
    let time = std::fs::metadata(&sheet_path)
        .and_then(|meta| meta.modified())
        .ok()
        .map(DateTime::<Utc>::from)
        .unwrap_or_else(Utc::now);
    let engine = HybridMetadataEngine::new();
    let mut sources = HashMap::new();
    let mut tracks = Vec::new();
    for chapter in sheet.tracks {
        let source = crate::scanner::scan::normalize_path(&chapter.source);
        if !allow_source(&source) {
            continue;
        }
        let tags = sources.entry(source.clone()).or_insert_with(|| {
            source
                .is_file()
                .then(|| engine.read_metadata(&source, Some(artwork_cache)).ok())
                .flatten()
        });
        let Some(tags) = tags else {
            continue;
        };
        let start = chapter.start_ms();
        let end = chapter
            .end_ms()
            .map_or(tags.duration_ms, |end| end.min(tags.duration_ms));
        if end <= start {
            continue;
        }
        let album_artist = if sheet.performer.is_empty() {
            tags.album_artist
                .clone()
                .or(tags.artist.clone())
                .unwrap_or_default()
        } else {
            sheet.performer.clone()
        };
        let artist = if chapter.performer.is_empty() {
            album_artist.clone()
        } else {
            chapter.performer
        };
        let album = if sheet.title.is_empty() {
            tags.album.clone().unwrap_or_else(|| {
                sheet_path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string()
            })
        } else {
            sheet.title.clone()
        };
        tracks.push(Track {
            path: format!(
                "{}{ENTRY_MARKER}{}",
                sheet_path.to_string_lossy(),
                chapter.number
            ),
            title: chapter.title,
            artist,
            album,
            album_artist,
            genre: if sheet.genre.is_empty() {
                tags.genre.clone().unwrap_or_default()
            } else {
                sheet.genre.clone()
            },
            year: sheet.year.unwrap_or(tags.year),
            track_number: chapter.number,
            duration_ms: end - start,
            file_size: 0,
            modified_utc: time,
            added_utc: Utc::now(),
            favorite: false,
            rating: 0,
            play_count: 0,
            last_played_utc: None,
            artwork_path: tags.artwork_path.clone(),
            has_lyrics: false,
            unavailable: false,
        });
    }
    Ok(tracks)
}
