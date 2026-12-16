use super::tracks::row_to_track;
use crate::models::{PlaylistEntry, Track};
use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SmartRule {
    pub field: String,
    pub operator: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct SmartPlaylist {
    pub any: bool,
    pub sort: String,
    pub limit: u32,
    pub rules: Vec<SmartRule>,
}

impl SmartPlaylist {
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.rules.is_empty() || self.rules.len() > 12 {
            return Err("Add between 1 and 12 rules.".into());
        }
        if self.limit > 100_000 {
            return Err("The song limit must be at most 100,000.".into());
        }
        for rule in &self.rules {
            if condition(rule, &mut Vec::new()).is_none() {
                return Err(format!("Check the {} rule and its value.", rule.field));
            }
        }
        Ok(())
    }
}

fn condition(rule: &SmartRule, bindings: &mut Vec<Value>) -> Option<String> {
    let value = rule.value.trim();
    let col = match rule.field.as_str() {
        "Title" => "t.title",
        "Artist" => "t.artist",
        "Album" => "t.album",
        "Genre" => "t.genre",
        "Folder" => "t.path",
        "Year" => "t.year",
        "Plays" => "t.play_count",
        "Rating" => "t.rating",
        "Length (minutes)" => "t.duration_ms",
        "Last played" => "t.last_played_utc",
        "Date added" => "t.added_utc",
        "Favorite" => {
            return match rule.operator.as_str() {
                "Yes" => Some("t.favorite = 1".into()),
                "No" => Some("t.favorite = 0".into()),
                _ => None,
            }
        }
        _ => return None,
    };
    if rule.field == "Last played" && rule.operator == "Never" {
        return Some("(t.last_played_utc IS NULL OR t.last_played_utc = '')".into());
    }
    if value.is_empty() || value.len() > 512 {
        return None;
    }
    let index = bindings.len() + 1;
    match rule.field.as_str() {
        "Title" | "Artist" | "Album" | "Genre" => {
            let expression = match rule.operator.as_str() {
                "Contains" => format!("instr(lower({col}), lower(?{index})) > 0"),
                "Does not contain" => format!("instr(lower({col}), lower(?{index})) = 0"),
                "Is" => format!("{col} = ?{index} COLLATE NOCASE"),
                "Is not" => format!("{col} != ?{index} COLLATE NOCASE"),
                _ => return None,
            };
            bindings.push(Value::Text(value.to_string()));
            Some(expression)
        }
        "Folder" => {
            let folder = value
                .trim_end_matches(['\\', '/'])
                .replace('/', "\\")
                .to_lowercase();
            let positive = match rule.operator.as_str() {
                "Is in" => "> 0",
                "Is not in" => "= 0",
                _ => return None,
            };
            bindings.push(Value::Text(format!("{folder}\\")));
            Some(
                format!("instr(lower(replace({col}, '/', char(92))), ?{index}) = 1")
                    + if positive == "> 0" { "" } else { " IS FALSE" },
            )
        }
        "Last played" | "Date added" => {
            let days = value.parse::<u32>().ok().filter(|days| *days <= 36500)?;
            let comparison = match rule.operator.as_str() {
                "Within last days" => format!("julianday({col}) >= julianday('now', ?{index})"),
                "Before last days" => {
                    format!("({col} IS NULL OR julianday({col}) < julianday('now', ?{index}))")
                }
                _ => return None,
            };
            bindings.push(Value::Text(format!("-{days} days")));
            Some(comparison)
        }
        _ => {
            let operator = match rule.operator.as_str() {
                "At least" => ">=",
                "At most" => "<=",
                "Exactly" => "=",
                _ => return None,
            };
            let raw = value.parse::<f64>().ok()?;
            if !raw.is_finite() || !(0.0..=1_000_000.0).contains(&raw) {
                return None;
            }
            let numeric = if rule.field == "Length (minutes)" {
                (raw * 60_000.0).round() as i64
            } else {
                if raw.fract() != 0.0 {
                    return None;
                }
                raw as i64
            };
            bindings.push(Value::Integer(numeric));
            Some(format!("{col} {operator} ?{index}"))
        }
    }
}

pub fn definition(conn: &Connection, id: &str) -> Result<Option<SmartPlaylist>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT definition FROM smart_playlist_rules WHERE playlist_id = ?1",
            [id],
            |row| row.get(0),
        )
        .optional()?;
    raw.map(|raw| {
        serde_json::from_str(&raw).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })
    })
    .transpose()
}

pub fn save(conn: &Connection, id: &str, name: &str, rules: &SmartPlaylist) -> Result<()> {
    rules
        .validate()
        .map_err(rusqlite::Error::InvalidParameterName)?;
    let raw = serde_json::to_string(rules)
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    let transaction = conn.unchecked_transaction()?;
    transaction.execute(
        "INSERT INTO playlists(id,name,created_utc) VALUES (?1,?2,?3)
         ON CONFLICT(id) DO UPDATE SET name=excluded.name
         WHERE EXISTS (SELECT 1 FROM smart_playlist_rules WHERE playlist_id=excluded.id)",
        params![id, name, chrono::Utc::now().to_rfc3339()],
    )?;
    let manual_entries: i64 = transaction.query_row(
        "SELECT count(*) FROM playlist_tracks WHERE playlist_id=?1",
        [id],
        |row| row.get(0),
    )?;
    if manual_entries != 0 {
        return Err(rusqlite::Error::InvalidParameterName(
            "The playlist contains manually added songs.".into(),
        ));
    }
    transaction.execute(
        "INSERT INTO smart_playlist_rules(playlist_id,definition) VALUES (?1,?2)
         ON CONFLICT(playlist_id) DO UPDATE SET definition=excluded.definition",
        params![id, raw],
    )?;
    transaction.commit()
}

pub fn tracks(conn: &Connection, rules: &SmartPlaylist) -> Result<Vec<Track>> {
    rules
        .validate()
        .map_err(rusqlite::Error::InvalidParameterName)?;
    let mut bindings = Vec::new();
    let clauses: Vec<_> = rules
        .rules
        .iter()
        .filter_map(|rule| condition(rule, &mut bindings))
        .collect();
    let join = if rules.any { " OR " } else { " AND " };
    let order = match rules.sort.as_str() {
        "Artist" => "t.artist COLLATE NOCASE, t.album COLLATE NOCASE, t.track_number",
        "Album" => "t.album COLLATE NOCASE, t.track_number",
        "Newest year" => "t.year DESC",
        "Recently added" => "t.added_utc DESC",
        "Recently played" => "t.last_played_utc DESC",
        "Most played" => "t.play_count DESC",
        _ => "t.title COLLATE NOCASE",
    };
    let limit = if rules.limit == 0 {
        -1
    } else {
        i64::from(rules.limit)
    };
    bindings.push(Value::Integer(limit));
    let mut predicate = format!("t.unavailable=0 AND ({})", clauses.join(join));
    if super::session::get_setting(conn, crate::settings::keys::HIDE_DUPLICATES)?
        .is_none_or(|value| value == "true") {
        predicate = super::tracks::distinct_recordings("tracks", &predicate);
    }
    let sql = format!(
        "SELECT t.* FROM tracks t WHERE {predicate}
        ORDER BY {order}, t.path COLLATE NOCASE LIMIT ?{}",
        bindings.len()
    );
    let mut statement = conn.prepare(&sql)?;
    let result = statement
        .query_map(params_from_iter(bindings), row_to_track)?
        .collect();
    result
}

pub fn entries(conn: &Connection, rules: &SmartPlaylist) -> Result<Vec<PlaylistEntry>> {
    Ok(tracks(conn, rules)?
        .into_iter()
        .enumerate()
        .map(|(position, track)| PlaylistEntry {
            position: position as u32,
            path: track.path.clone(),
            track: Some(track),
        })
        .collect())
}
