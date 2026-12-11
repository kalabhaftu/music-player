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
pub use parser::{calibrate_lrc, format_lrc, parse_lrc, plain_text};
pub use sidecar::{has_sidecar, read_sidecar, remove_sidecar, sidecar_path, write_sidecar};

fn extract_leading_offset(raw: &str) -> (Option<i64>, String) {
    let mut offset_ms = None;
    let mut output = String::with_capacity(raw.len());
    for line in raw.split_inclusive('\n') {
        let content = line
            .trim_start_matches('\u{feff}')
            .trim_end_matches(['\r', '\n'])
            .trim();
        let parsed_offset = content
            .strip_prefix('[')
            .and_then(|tag| tag.strip_suffix(']'))
            .and_then(|tag| tag.split_once(':'))
            .filter(|(key, _)| key.eq_ignore_ascii_case("offset"))
            .and_then(|(_, val)| val.trim().parse::<i64>().ok());
        if let Some(ms) = parsed_offset {
            offset_ms = Some(ms);
        } else {
            output.push_str(line);
        }
    }
    (offset_ms, output)
}

fn is_ttml_payload(text: &str) -> bool {
    text.trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with('<')
}

/// Parses synced text while allowing existing callers to handle plain text.
pub fn parse_lyrics(raw: &str) -> LyricsDocument {
    let (leading_offset, stripped) = extract_leading_offset(raw);
    if is_ttml_payload(&stripped) {
        let mut doc = ttml::parse_ttml(&stripped)
            .map(|(document, _)| document)
            .unwrap_or_default();
        if let Some(ms) = leading_offset {
            doc.offset_ms = ms;
        }
        return doc;
    }
    if let Some(value) = stripped.strip_prefix(DOCUMENT_MARKER) {
        let mut doc: LyricsDocument = serde_json::from_str(value).unwrap_or_default();
        if let Some(ms) = leading_offset {
            doc.offset_ms = ms;
        }
        return doc;
    }
    let mut karaoke = parser::parse_karaoke_lrc(&stripped);
    if !karaoke.lines.is_empty() {
        if let Some(ms) = leading_offset {
            karaoke.offset_ms = ms;
        }
        return karaoke;
    }
    parse_lrc(raw)
}

pub fn display_plain_lyrics(raw: &str) -> String {
    let (_, stripped) = extract_leading_offset(raw);
    if is_ttml_payload(&stripped) {
        return ttml::parse_ttml(&stripped)
            .map(|(_, plain)| plain)
            .unwrap_or_default();
    }
    if let Some(value) = stripped.strip_prefix(DOCUMENT_MARKER) {
        if let Ok(doc) = serde_json::from_str::<LyricsDocument>(value) {
            return doc
                .lines
                .into_iter()
                .map(|line| line.text)
                .filter(|line| !line.trim().is_empty())
                .collect::<Vec<_>>()
                .join("\n");
        }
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
    let (_, stripped) = extract_leading_offset(raw);
    if is_ttml_payload(&stripped) {
        let formatted = ttml::parse_ttml(&stripped)
            .map(|(document, _)| format_lrc(&document))
            .unwrap_or_default();
        return without_offset_metadata(&formatted);
    }
    if let Some(value) = stripped.strip_prefix(DOCUMENT_MARKER) {
        let formatted = serde_json::from_str(value)
            .map(|document| format_lrc(&document))
            .unwrap_or_default();
        return without_offset_metadata(&formatted);
    }
    without_offset_metadata(raw)
}

/// Replaces any existing LRC offset tag while preserving the lyric lines and
/// their timestamps cleanly (converting structured TTML/JSON inputs to LRC).
pub fn apply_lyrics_offset(raw: &str, offset_ms: i64) -> String {
    let body = editable_lyrics(raw);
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
