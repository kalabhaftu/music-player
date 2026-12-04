mod http;
pub mod lrclib;
pub mod ovh;
pub mod parser;
pub mod providers;
pub mod sidecar;
mod ttml;

pub use crate::models::{LyricsDocument, LyricsLine, LyricsWord};
pub use lrclib::{
    is_censored_lyrics, lyric_match_score, normalize_query, select_lyrics_match,
    swapped_query_pair, timing_matches, LrclibSearchClient, LyricsMatch, LyricsSearchResult,
};
pub use parser::{format_lrc, parse_lrc, plain_text};
pub use sidecar::{has_sidecar, read_sidecar, remove_sidecar, sidecar_path, write_sidecar};

/// Parses synced text while allowing existing callers to handle plain text.
pub fn parse_lyrics(raw: &str) -> LyricsDocument {
    if raw
        .trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with('<')
    {
        return ttml::parse_ttml(raw)
            .map(|(document, _)| document)
            .unwrap_or_default();
    }
    if let Some(value) = raw.strip_prefix(DOCUMENT_MARKER) {
        return serde_json::from_str(value).unwrap_or_default();
    }
    let karaoke = parser::parse_karaoke_lrc(raw);
    if !karaoke.lines.is_empty() {
        return karaoke;
    }
    parse_lrc(raw)
}

pub fn display_plain_lyrics(raw: &str) -> String {
    if raw
        .trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with('<')
    {
        return ttml::parse_ttml(raw)
            .map(|(_, plain)| plain)
            .unwrap_or_default();
    }
    plain_text(raw)
}

const DOCUMENT_MARKER: &str = "music-player-lyrics-v1\n";

fn serialize_document(document: &LyricsDocument) -> Option<String> {
    Some(format!(
        "{DOCUMENT_MARKER}{}",
        serde_json::to_string(document).ok()?
    ))
}

/// A portable text format for editing a provider's structured result.
pub fn editable_lyrics(raw: &str) -> String {
    let trimmed = raw.trim_start_matches('\u{feff}').trim_start();
    if raw.starts_with(DOCUMENT_MARKER) || trimmed.starts_with('<') {
        let document = parse_lyrics(raw);
        if !document.lines.is_empty() {
            return without_offset_metadata(&format_lrc(&document));
        }
    }
    without_offset_metadata(raw)
}

/// Replaces any existing LRC offset tag while preserving the lyric lines and
/// their timestamps exactly as entered in the editor.
pub fn apply_lyrics_offset(raw: &str, offset_ms: i64) -> String {
    let trimmed = raw.trim_start_matches('\u{feff}').trim_start();
    if raw.starts_with(DOCUMENT_MARKER) || trimmed.starts_with('<') {
        let mut document = parse_lyrics(raw);
        if !document.lines.is_empty() {
            document.offset_ms = offset_ms;
            return format_lrc(&document);
        }
    }
    let body = without_offset_metadata(raw);
    if offset_ms == 0 {
        body
    } else if body.is_empty() {
        format!("[offset:{offset_ms}]\n")
    } else {
        format!("[offset:{offset_ms}]\n{body}")
    }
}

fn without_offset_metadata(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    for line in raw.split_inclusive('\n') {
        let content = line.trim_end_matches(['\r', '\n']).trim();
        let is_offset = content
            .strip_prefix('[')
            .and_then(|tag| tag.strip_suffix(']'))
            .and_then(|tag| tag.split_once(':'))
            .is_some_and(|(key, _)| key.eq_ignore_ascii_case("offset"));
        if !is_offset {
            output.push_str(line);
        }
    }
    output
}
