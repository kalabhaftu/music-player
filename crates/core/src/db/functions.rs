use rusqlite::{Connection, functions::FunctionFlags};
use std::path::Path;

// A download watermark or a duplicated single must not win just because
// its cache filename sorts last. Each distinct song votes once per cover.
struct AlbumCover;
type Votes = std::collections::BTreeMap<String, std::collections::HashSet<String>>;

impl rusqlite::functions::Aggregate<Votes, Option<String>> for AlbumCover {
    fn init(&self, _: &mut rusqlite::functions::Context<'_>) -> rusqlite::Result<Votes> {
        Ok(Votes::new())
    }

    fn step(&self, ctx: &mut rusqlite::functions::Context<'_>, votes: &mut Votes) -> rusqlite::Result<()> {
        if let Some(path) = ctx.get::<Option<String>>(0)?.filter(|p| !p.is_empty()) {
            votes.entry(path).or_default().insert(ctx.get::<String>(1)?.trim().to_lowercase());
        }
        Ok(())
    }

    fn finalize(&self, _: &mut rusqlite::functions::Context<'_>, votes: Option<Votes>) -> rusqlite::Result<Option<String>> {
        Ok(votes.and_then(|v| v.into_iter().max_by_key(|(_, songs)| songs.len()).map(|(path, _)| path)))
    }
}

/// Registers deterministic scalar helpers used by view queries
/// (mirrors LibraryStore.Open's `musicplayer_directory` function).
pub fn register_query_functions(conn: &Connection) -> rusqlite::Result<()> {
    conn.create_aggregate_function(
        "musicplayer_cover", 2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, AlbumCover,
    )?;
    conn.create_scalar_function(
        "musicplayer_primary_artist",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let album_artist = ctx.get::<Option<String>>(0)?.unwrap_or_default();
            let artist = ctx.get::<Option<String>>(1)?.unwrap_or_default();
            Ok(primary_artist(&album_artist, &artist))
        },
    )?;
    conn.create_scalar_function(
        "musicplayer_album",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            static DISC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                regex::Regex::new(r"(?i)\s*(?:[\[(]|[-:]\s*|\s+)(?:cd|dis[ck])\s*#?\d+(?:\s*(?:of|/)\s*\d+)?[\])]?$").unwrap()
            });
            let raw = ctx.get::<Option<String>>(0)?.unwrap_or_default();
            let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            let base = DISC.replace(&name, "");
            Ok(if base.trim().is_empty() { name.clone() } else { base.trim().to_owned() })
        },
    )?;
    conn.create_scalar_function(
        "musicplayer_directory",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let path: String = ctx.get(0)?;
            Ok(directory_of(&path))
        },
    )?;
    conn.create_scalar_function(
        "musicplayer_contains",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let haystack: String = ctx.get::<Option<String>>(0)?.unwrap_or_default();
            let needle: String = ctx.get::<Option<String>>(1)?.unwrap_or_default();
            if needle.is_empty() {
                return Ok(true);
            }
            Ok(haystack.to_lowercase().contains(&needle.to_lowercase()))
        },
    )?;
    Ok(())
}

fn primary_artist(album_artist: &str, artist: &str) -> String {
    let album_artist = album_artist.trim();
    if !album_artist.is_empty()
        && !matches!(album_artist.to_ascii_lowercase().as_str(), "various artists" | "various" | "va" | "unknown artist")
    {
        return album_artist.to_owned();
    }

    let artist = artist.trim();
    let credit_markers = [" feat. ", " feat ", " ft. ", " ft ", " featuring "];
    let marker_end = artist.char_indices().find_map(|(index, _)| {
        let tail = artist[index..].to_lowercase();
        credit_markers
            .iter()
            .any(|marker| tail.starts_with(marker))
            .then_some(index)
    }).unwrap_or(artist.len());
    artist[..marker_end]
        .split([',', ';'])
        .next()
        .unwrap_or("")
        .trim()
        .to_owned()
}

/// Trimmed parent directory of a track path ("" when none).
pub fn directory_of(path: &str) -> String {
    if path.trim().is_empty() {
        return String::new();
    }
    match Path::new(path).parent() {
        Some(parent) => {
            let s = parent.to_string_lossy().to_string();
            s.trim_end_matches(['/', '\\']).to_string()
        }
        None => String::new(),
    }
}

/// SQL fragment testing that a path is a direct child of the bound folder.
/// Used by the Folders group detail (parent-directory equality, 1:1 with
/// `musicplayer_directory(tracks.path) = $folderPrefix`).
pub const FOLDER_CHILD_PREDICATE: &str = "musicplayer_directory(t.path) = ? COLLATE NOCASE";
