use rusqlite::{params, Connection, Result};

#[derive(Debug, Default)]
pub struct ListeningProfile {
    pub total_plays: u64,
    pub heard_ms: u64,
    pub tracks_played: u64,
    pub top_tracks: Vec<ListeningTrack>,
    pub top_artists: Vec<(String, u64)>,
    pub top_genres: Vec<(String, u64)>,
    pub recent_plays: Vec<HistoryEntry>,
}

#[derive(Debug)]
pub struct ListeningTrack {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork_path: Option<String>,
    pub plays: u64,
}

#[derive(Debug)]
pub struct HistoryEntry {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub played_utc: String,
    pub artwork_path: Option<String>,
}

fn leaderboard(conn: &Connection, sql: &str) -> Result<Vec<(String, u64)>> {
    let mut stmt = conn.prepare(sql)?;
    let result = stmt
        .query_map([], |row| {
            Ok((row.get(0)?, row.get::<_, i64>(1)?.max(0) as u64))
        })?
        .collect();
    result
}

pub fn profile(conn: &Connection) -> Result<ListeningProfile> {
    let total_plays = conn
        .query_row(
            "SELECT COALESCE(SUM(play_count),0) FROM tracks",
            [],
            |row| row.get::<_, i64>(0),
        )?
        .max(0) as u64;
    let heard_ms = conn
        .query_row(
            "SELECT heard_ms FROM listening_totals WHERE id=1",
            [],
            |row| row.get::<_, i64>(0),
        )?
        .max(0) as u64;
    let tracks_played = conn
        .query_row(
            "SELECT COUNT(*) FROM tracks WHERE play_count>0",
            [],
            |row| row.get::<_, i64>(0),
        )?
        .max(0) as u64;
    let mut stmt = conn.prepare(
        "SELECT path,title,artist,album,artwork_path,play_count
         FROM tracks WHERE play_count>0
         ORDER BY play_count DESC,title COLLATE NOCASE,path LIMIT 10",
    )?;
    let top_tracks = stmt
        .query_map([], |row| {
            Ok(ListeningTrack {
                path: row.get(0)?,
                title: row.get(1)?,
                artist: row.get(2)?,
                album: row.get(3)?,
                artwork_path: row.get(4)?,
                plays: row.get::<_, i64>(5)?.max(0) as u64,
            })
        })?
        .collect::<Result<_>>()?;
    let top_artists = leaderboard(
        conn,
        "SELECT MIN(artist), SUM(play_count) FROM tracks
        WHERE play_count>0 AND trim(artist)!='' GROUP BY lower(trim(artist))
        ORDER BY SUM(play_count) DESC, MIN(artist) COLLATE NOCASE LIMIT 10",
    )?;
    let top_genres = leaderboard(
        conn,
        "SELECT MIN(genre), SUM(play_count) FROM tracks
        WHERE play_count>0 AND trim(genre)!='' GROUP BY lower(trim(genre))
        ORDER BY SUM(play_count) DESC, MIN(genre) COLLATE NOCASE LIMIT 10",
    )?;
    let mut stmt = conn.prepare(
        "SELECT h.path,h.title,h.artist,h.played_utc,t.artwork_path
         FROM play_history h
         LEFT JOIN tracks t ON t.path=h.path
         ORDER BY h.id DESC LIMIT 100",
    )?;
    let recent_plays = stmt
        .query_map([], |row| {
            Ok(HistoryEntry {
                path: row.get(0)?,
                title: row.get(1)?,
                artist: row.get(2)?,
                played_utc: row.get(3)?,
                artwork_path: row.get(4)?,
            })
        })?
        .collect::<Result<_>>()?;
    Ok(ListeningProfile {
        total_plays,
        heard_ms,
        tracks_played,
        top_tracks,
        top_artists,
        top_genres,
        recent_plays,
    })
}

pub fn add_heard(conn: &Connection, heard_ms: u64) -> Result<()> {
    conn.execute(
        "UPDATE listening_totals SET heard_ms=heard_ms+?1 WHERE id=1",
        [heard_ms.min(i64::MAX as u64) as i64],
    )?;
    Ok(())
}

pub fn record_play(conn: &Connection, path: &str) -> Result<()> {
    let stamp = chrono::Utc::now().to_rfc3339();
    let transaction = conn.unchecked_transaction()?;
    transaction.execute(
        "UPDATE tracks SET play_count=play_count+1, last_played_utc=?1 WHERE path=?2",
        params![stamp, path],
    )?;
    transaction.execute(
        "INSERT INTO play_history(path,title,artist,played_utc)
         SELECT path,title,artist,?1 FROM tracks WHERE path=?2",
        params![stamp, path],
    )?;
    transaction.commit()
}
