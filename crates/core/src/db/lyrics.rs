//! Durable lyrics cache, independent of music-file tags and sidecars.

use rusqlite::{params, Connection, OptionalExtension, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedLyrics {
    pub raw: String,
    pub source: String,
    pub timed: bool,
    pub pinned: bool,
}

pub fn get(conn: &Connection, path: &str) -> Result<Option<CachedLyrics>> {
    conn.query_row(
        "SELECT raw, source, timed, pinned FROM lyrics_cache WHERE path = ?1 COLLATE NOCASE",
        [path],
        |row| {
            Ok(CachedLyrics {
                raw: row.get(0)?,
                source: row.get(1)?,
                timed: row.get::<_, i64>(2)? != 0,
                pinned: row.get::<_, i64>(3)? != 0,
            })
        },
    )
    .optional()
}

pub fn put(conn: &Connection, path: &str, value: &CachedLyrics) -> Result<()> {
    let mut explicit_upgrade = false;
    if !value.pinned {
        if let Some(current) = get(conn, path)? {
            let incoming_censored = crate::lyrics::is_censored_lyrics(&value.raw);
            let current_censored = crate::lyrics::is_censored_lyrics(&current.raw);
            if incoming_censored && !current_censored {
                return Ok(());
            }
            explicit_upgrade = current_censored && !incoming_censored;
        }
    }
    conn.execute(
        "INSERT INTO lyrics_cache(path, raw, source, timed, pinned, updated_utc) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
         ON CONFLICT(path) DO UPDATE SET raw=excluded.raw, source=excluded.source, timed=excluded.timed, pinned=excluded.pinned, updated_utc=excluded.updated_utc \
         WHERE excluded.pinned = 1 OR (lyrics_cache.pinned = 0 AND (excluded.timed >= lyrics_cache.timed OR ?7))",
        params![path, value.raw, value.source, value.timed as i64, value.pinned as i64, chrono::Utc::now().to_rfc3339(), explicit_upgrade],
    )?;
    Ok(())
}

pub fn clear(conn: &Connection, path: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM lyrics_cache WHERE path = ?1 COLLATE NOCASE",
        [path],
    )?;
    Ok(())
}
