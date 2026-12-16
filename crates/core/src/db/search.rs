use super::tracks::{query_track_page, TrackQuery};
use crate::models::Track;
use rusqlite::{Connection, Result};

/// Builds the FTS5 MATCH expression for a free-text query: whitespace-split
/// words, alphanumeric-filtered, quoted-prefix form joined with AND. Empty
/// when the query carries no searchable words.
pub fn fts_query_string(query: &str) -> String {
    query
        .split_whitespace()
        .map(|w| {
            let clean: String = w.chars().filter(|c| c.is_alphanumeric()).collect();
            format!("\"{}\"*", clean)
        })
        .filter(|w| w != "\"\"*")
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// Appends case-insensitive per-word metadata predicates using
/// `musicplayer_contains` (full Unicode case folding across title, artist,
/// album, album_artist, genre, and path).
pub fn push_unicode_search_clauses(
    query: &str,
    alias: &str,
    clauses: &mut Vec<String>,
    params: &mut Vec<String>,
) {
    for term in query.split_whitespace().map(str::trim).filter(|t| !t.is_empty()) {
        let col_prefix = if alias.is_empty() {
            String::new()
        } else {
            format!("{alias}.")
        };
        clauses.push(format!(
            "(musicplayer_contains({col_prefix}title, ?) OR musicplayer_contains({col_prefix}artist, ?) OR musicplayer_contains({col_prefix}album, ?) OR musicplayer_contains({col_prefix}album_artist, ?) OR musicplayer_contains({col_prefix}genre, ?) OR musicplayer_contains({col_prefix}path, ?))"
        ));
        let lower = term.to_lowercase();
        for _ in 0..6 {
            params.push(lower.clone());
        }
    }
}

pub fn search_tracks(conn: &Connection, query: &str, limit: u32) -> Result<Vec<Track>> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }

    if limit == 0 { return Ok(Vec::new()); }
    let query = TrackQuery {
        search: Some(trimmed.to_owned()),
        page_size: limit,
        hide_duplicates: super::session::get_setting(conn, crate::settings::keys::HIDE_DUPLICATES)?
            .is_none_or(|value| value == "true"),
        ..TrackQuery::default()
    };
    query_track_page(conn, &query).map(|(tracks, _)| tracks)
}
