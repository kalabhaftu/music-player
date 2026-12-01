use super::ExactDuplicateGroup;
use crate::db::tracks::row_to_track;
use crate::metadata::HybridMetadataEngine;
use crate::models::Track;
use rusqlite::{params, Connection, Result};
use std::path::Path;

const DURATION_WINDOW_MS: u64 = 2500;

pub fn groups(conn: &Connection) -> Result<Vec<ExactDuplicateGroup>> {
    let mut statement = conn.prepare(
        "SELECT t.* FROM tracks t
         JOIN (SELECT lower(trim(title)) title_key, lower(trim(artist)) artist_key
            FROM tracks WHERE unavailable=0 AND duration_ms>0
            GROUP BY title_key,artist_key HAVING count(*)>1) recurring
            ON lower(trim(t.title))=recurring.title_key AND lower(trim(t.artist))=recurring.artist_key
         WHERE t.unavailable=0 AND t.duration_ms>0 AND trim(t.artist)!='' AND trim(t.title)!=''
         ORDER BY recurring.title_key, recurring.artist_key, t.duration_ms, t.path COLLATE NOCASE"
    )?;
    let rows = statement.query_map([], row_to_track)?;
    let mut groups = Vec::new();
    let mut current: Option<ExactDuplicateGroup> = None;
    for row in rows {
        let track = row?;
        if let Some(group) = current.as_mut().filter(|group| {
            track
                .title
                .trim()
                .eq_ignore_ascii_case(group.representative.title.trim())
                && track
                    .artist
                    .trim()
                    .eq_ignore_ascii_case(group.representative.artist.trim())
                && track
                    .duration_ms
                    .saturating_sub(group.representative.duration_ms)
                    <= DURATION_WINDOW_MS
        }) {
            group.copy_count += 1;
        } else {
            if let Some(previous) = current.take().filter(|group| group.copy_count > 1) {
                groups.push(previous);
            }
            current = Some(ExactDuplicateGroup {
                sha256: String::new(),
                file_size: track.file_size as i64,
                copy_count: 1,
                representative: track,
            });
        }
    }
    if let Some(previous) = current.filter(|group| group.copy_count > 1) {
        groups.push(previous);
    }
    Ok(groups)
}

pub fn candidates(conn: &Connection, track: &Track) -> Result<Vec<Track>> {
    let mut statement = conn.prepare(
        "SELECT * FROM tracks
        WHERE unavailable=0 AND trim(title)=trim(?1) COLLATE NOCASE
          AND trim(artist)=trim(?2) COLLATE NOCASE AND duration_ms BETWEEN ?3 AND ?4",
    )?;
    let found = statement
        .query_map(
            params![
                track.title,
                track.artist,
                track.duration_ms as i64,
                track.duration_ms.saturating_add(DURATION_WINDOW_MS) as i64
            ],
            row_to_track,
        )?
        .collect();
    found
}

pub struct ReviewedCopy {
    pub path: String,
    pub details: String,
}

pub fn review(tracks: Vec<Track>) -> Vec<ReviewedCopy> {
    let reader = HybridMetadataEngine::new();
    let mut candidates: Vec<_> = tracks
        .into_iter()
        .filter_map(|track| {
            let path = Path::new(&track.path);
            if !path.is_file() {
                return None;
            }
            let extension = path
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            let lossless = matches!(
                extension.as_str(),
                "flac" | "wav" | "aif" | "aiff" | "ape" | "wv" | "tta" | "dsf" | "dff"
            );
            let info = reader.inspect_file(path).ok();
            let sample_rate = info.as_ref().map_or(0, |data| data.sample_rate_hz);
            let bitrate = info.as_ref().map_or(0, |data| data.bitrate_kbps);
            let bits = info.as_ref().map_or(0, |data| data.bits_per_sample);
            let artwork = track
                .artwork_path
                .as_deref()
                .is_some_and(|art| Path::new(art).is_file());
            let tags = [
                &track.title,
                &track.artist,
                &track.album,
                &track.album_artist,
                &track.genre,
            ]
            .iter()
            .filter(|value| !value.trim().is_empty() && !value.starts_with("Unknown"))
            .count();
            let mut details = vec![extension.to_uppercase()];
            if sample_rate > 0 {
                details.push(format!("{} kHz", f64::from(sample_rate) / 1000.0));
            }
            if lossless && bits > 0 {
                details.push(format!("{bits}-bit"));
            }
            if !lossless && bitrate > 0 {
                details.push(format!("{bitrate} kbps"));
            }
            if artwork {
                details.push("Artwork".into());
            }
            details.push(format!("{tags}/5 tags"));
            let quality = if lossless {
                (bits, sample_rate)
            } else {
                (bitrate, sample_rate)
            };
            Some((
                (lossless, quality, tags, artwork),
                ReviewedCopy {
                    path: track.path,
                    details: details.join(" · "),
                },
            ))
        })
        .collect();
    candidates.sort_by(|(left_score, left), (right_score, right)| {
        right_score
            .cmp(left_score)
            .then_with(|| left.path.cmp(&right.path))
    });
    candidates.into_iter().map(|(_, copy)| copy).collect()
}
