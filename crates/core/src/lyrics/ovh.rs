//! Optional plain-text fallback using lyrics.ovh.
use super::lrclib::{normalize_query, urlencoding, LyricsMatch, LyricsSearchResult};
use std::time::Duration;

pub fn search(title: &str, artist: &str) -> Result<Option<LyricsMatch>, String> {
    let (title, artist) = normalize_query(title, artist);
    if title.is_empty() || artist.is_empty() {
        return Ok(None);
    }
    let url = format!(
        "https://api.lyrics.ovh/v1/{}/{}",
        urlencoding(&artist),
        urlencoding(&title)
    );
    let response = super::http::get(&url, "MusicPlayer/2.0", Duration::from_secs(8))?;
    if response.status == 404 {
        return Ok(None);
    }
    if response.status != 200 {
        return Err(format!("lyrics.ovh returned HTTP {}", response.status));
    }
    let data: serde_json::Value =
        serde_json::from_slice(&response.body).map_err(|e| e.to_string())?;
    let raw = data
        .get("lyrics")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim();
    if raw.is_empty() {
        return Ok(None);
    }
    Ok(Some(LyricsMatch {
        source: "lyrics.ovh".into(),
        raw: raw.to_string(),
        timed: false,
        score: 1.0,
        result: LyricsSearchResult {
            track_name: title,
            artist_name: artist,
            plain_lyrics: Some(raw.to_string()),
            ..Default::default()
        },
    }))
}
