use super::lrclib::{
    is_censored_lyrics, normalize_query, urlencoding, LrclibSearchClient, LyricsMatch,
    LyricsSearchResult,
};
use super::{display_plain_lyrics, http, ovh, parse_lyrics, serialize_document};
use crate::models::{LyricsDocument, LyricsLine, LyricsWord, Track};
use base64::prelude::*;
use serde_json::Value;
use std::time::Duration;

pub const PROVIDER_OPTIONS: &[&str] = &[
    "LRCLIB",
    "LRCLIB + lyrics.ovh",
    "Lokal providers",
    "BiniLyrics",
    "BetterLyrics",
    "BetterLyrics Portato",
    "LyricsPlus",
    "Unison",
    "KuGou",
    "Spicy Lyrics",
    "lyrics.ovh",
];

const AGENT: &str = "MusicPlayer/2.0";
const TIMEOUT: Duration = Duration::from_secs(5);

struct Query {
    title: String,
    artist: String,
    album: String,
    duration: u64,
    isrc: String,
}

fn request_url(base: &str, fields: &[(&str, &str)]) -> String {
    let params = fields
        .iter()
        .filter(|(_, value)| !value.is_empty())
        .map(|(key, value)| format!("{key}={}", urlencoding(value)))
        .collect::<Vec<_>>();
    if params.is_empty() {
        base.to_string()
    } else {
        format!("{base}?{}", params.join("&"))
    }
}

fn get(base: &str, fields: &[(&str, &str)], bearer: Option<&str>) -> Option<String> {
    let url = request_url(base, fields);
    let response = http::get_with_headers(&url, AGENT, TIMEOUT, "*/*", bearer).ok()?;
    if response.status != 200 {
        return None;
    }
    match String::from_utf8(response.body) {
        Ok(body) => Some(body),
        Err(error) => {
            crate::log::LocalAppLog::shared().warning(
                "lyrics-provider",
                &format!(
                    "{} returned a non-UTF-8 lyrics response: {error}",
                    service_host(base)
                ),
            );
            None
        }
    }
}

fn json(base: &str, fields: &[(&str, &str)], bearer: Option<&str>) -> Option<Value> {
    let body = get(base, fields, bearer)?;
    match serde_json::from_str(&body) {
        Ok(value) => Some(value),
        Err(error) => {
            crate::log::LocalAppLog::shared().warning(
                "lyrics-provider",
                &format!(
                    "{} returned an unreadable lyrics response: {error}",
                    service_host(base)
                ),
            );
            None
        }
    }
}

fn service_host(base: &str) -> &str {
    base.strip_prefix("https://")
        .unwrap_or(base)
        .split(['/', '?'])
        .next()
        .unwrap_or("lyrics provider")
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|value| value.is_finite())
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_owned)
        .or_else(|| value.as_u64().map(|n| n.to_string()))
}

fn normalized(value: &str) -> Vec<String> {
    super::lrclib::normalized_words(value)
}

fn unwrap_lyrics(value: &Value, depth: u8) -> Option<String> {
    if depth == 0 {
        return None;
    }
    if let Some(raw) = value.as_str() {
        return Some(raw.to_string());
    }
    if let Some(items) = value.as_array() {
        let lines: Vec<_> = items
            .iter()
            .filter_map(|item| unwrap_lyrics(item, depth - 1))
            .collect();
        return (!lines.is_empty()).then(|| lines.join("\n"));
    }
    if let Some(error) = value.get("error") {
        if !error.is_null() && error.as_bool() != Some(false) && error.as_str() != Some("") {
            return None;
        }
    }
    [
        "ttml",
        "ttmlContent",
        "lyrics",
        "syncedLyrics",
        "lrc",
        "content",
        "plainLyrics",
        "text",
        "lines",
        "data",
        "result",
        "response",
    ]
    .iter()
    .find_map(|key| {
        value
            .get(key)
            .and_then(|value| unwrap_lyrics(value, depth - 1))
    })
}

fn raw_match(provider: &str, query: &Query, raw: String) -> Option<LyricsMatch> {
    let mut raw = raw.trim_start_matches('\u{feff}').trim().to_string();
    if let Ok(wrapped) = serde_json::from_str::<Value>(&raw) {
        raw = unwrap_lyrics(&wrapped, 8)?;
    }
    if raw.starts_with("&lt;") {
        raw = raw
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&#39;", "'")
            .replace("&amp;", "&");
    }
    let doc = parse_lyrics(&raw);
    let timed = !doc.lines.is_empty();
    if !timed {
        if raw.trim_start().starts_with("<!DOCTYPE") || raw.trim_start().starts_with("<html") {
            return None;
        }
        raw = display_plain_lyrics(&raw);
        let status = raw.trim().trim_matches('.').to_ascii_lowercase();
        if status.is_empty()
            || matches!(
                status.as_str(),
                "no lyrics" | "not found" | "lyrics not found" | "lyrics unavailable"
            )
        {
            return None;
        }
    }
    let result = LyricsSearchResult {
        track_name: query.title.clone(),
        artist_name: query.artist.clone(),
        album_name: Some(query.album.clone()),
        duration: query.duration as f64,
        synced_lyrics: timed.then(|| raw.clone()),
        plain_lyrics: (!timed).then(|| raw.clone()),
        ..Default::default()
    };
    Some(LyricsMatch {
        source: provider.to_string(),
        raw,
        timed,
        score: 1.0,
        result,
    })
}

fn bini(q: &Query) -> Option<String> {
    let duration = q.duration.to_string();
    let fields = [
        ("track", q.title.as_str()),
        ("artist", q.artist.as_str()),
        ("duration", duration.as_str()),
    ];
    let response = if q.isrc.is_empty() {
        json("https://lyrics-api.binimum.org/", &fields, None)?
    } else {
        json(
            "https://lyrics-api.binimum.org/",
            &[("isrc", &q.isrc)],
            None,
        )?
    };
    let artist = normalized(&q.artist);
    let title = normalized(&q.title);
    let best = response["results"]
        .as_array()?
        .iter()
        .filter_map(|hit| {
            if !q.isrc.is_empty()
                && hit["isrc"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(&q.isrc))
            {
                return Some((20, hit));
            }
            let got_title = normalized(hit["track_name"].as_str()?);
            let got_artist = normalized(hit["artist_name"].as_str()?);
            if !got_title.starts_with(&title)
                || !(got_artist.starts_with(&artist) || artist.starts_with(&got_artist))
            {
                return None;
            }
            let duration = number(&hit["duration"]).unwrap_or_default();
            if q.duration > 0 && duration > 0.0 && (duration - q.duration as f64).abs() > 10.0 {
                return None;
            }
            let score = 4 * i32::from(got_title == title)
                + 2 * i32::from(got_artist == artist)
                + i32::from(hit["timing_type"].as_str() == Some("word"));
            Some((score, hit))
        })
        .max_by_key(|(score, _)| *score)?
        .1;
    let url = best["lyricsUrl"].as_str()?;
    // The catalogue chooses the CDN URL. HTTPS is enforced by the transport.
    get(url, &[], None)
}

fn better(q: &Query, portato: bool) -> Option<String> {
    let endpoint = if portato {
        "https://lyrics-api.boidu.dev/qq/getLyrics"
    } else {
        "https://lyrics-api.boidu.dev/getLyrics"
    };
    get(
        endpoint,
        &[
            ("s", &q.title),
            ("a", &q.artist),
            ("al", &q.album),
            ("d", &q.duration.to_string()),
        ],
        None,
    )
}

fn unison(q: &Query) -> Option<String> {
    let body = json(
        "https://unison.boidu.dev/lyrics",
        &[
            ("song", &q.title),
            ("artist", &q.artist),
            ("album", &q.album),
            ("duration", &q.duration.to_string()),
        ],
        None,
    )?;
    body["success"].as_bool()?.then_some(())?;
    text(&body["data"]["lyrics"])
}

fn timed_words(items: impl Iterator<Item = LyricsWord>) -> Vec<LyricsWord> {
    let mut result: Vec<LyricsWord> = Vec::new();
    for mut word in items {
        let starts_space = word.text.starts_with(char::is_whitespace);
        let ends_space = word.text.ends_with(char::is_whitespace);
        if starts_space {
            if let Some(previous) = result.last_mut() {
                if !previous.text.ends_with(' ') {
                    previous.text.push(' ');
                }
            }
        }
        let compact = word.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if compact.is_empty() {
            continue;
        }
        word.text = compact;
        if ends_space {
            word.text.push(' ');
        }
        result.push(word);
    }
    if let Some(last) = result.last_mut() {
        last.text = last.text.trim_end().to_string();
    }
    result
}

fn document_result(mut doc: LyricsDocument) -> Option<String> {
    if doc.lines.is_empty() {
        return None;
    }
    doc.lines.sort_by_key(|line| line.time_ms);
    serialize_document(&doc)
}

/// Returns whether synchronized lyrics include per-word or per-syllable times.
pub fn has_word_timing(raw: &str) -> bool {
    parse_lyrics(raw).has_word_timing()
}

fn prefer_match_fallback(
    client: &mut LrclibSearchClient,
    track: &Track,
    excluded: &[&str],
    primary: Option<LyricsMatch>,
    prefer_word_timing: bool,
) -> Result<Option<LyricsMatch>, String> {
    if primary.as_ref().is_some_and(|matched| {
        !is_censored_lyrics(&matched.raw) && (!prefer_word_timing || has_word_timing(&matched.raw))
    }) {
        return Ok(primary);
    }

    match search_lokal_fallback(client, track, excluded, prefer_word_timing) {
        Ok(Some(fallback))
            if primary
                .as_ref()
                .is_none_or(|current| is_better_match(&fallback, current, prefer_word_timing)) =>
        {
            Ok(Some(fallback))
        }
        Ok(_) => Ok(primary),
        Err(_) if primary.is_some() => Ok(primary),
        Err(error) => Err(error),
    }
}

fn is_better_match(
    candidate: &LyricsMatch,
    current: &LyricsMatch,
    prefer_word_timing: bool,
) -> bool {
    let candidate_explicit = !is_censored_lyrics(&candidate.raw);
    let current_explicit = !is_censored_lyrics(&current.raw);
    if candidate_explicit != current_explicit {
        return candidate_explicit;
    }
    if prefer_word_timing {
        let candidate_word_timed = has_word_timing(&candidate.raw);
        let current_word_timed = has_word_timing(&current.raw);
        if candidate_word_timed != current_word_timed {
            return candidate_word_timed;
        }
    }
    if candidate.timed != current.timed {
        return candidate.timed;
    }
    candidate.score > current.score
}

fn lyrics_plus(q: &Query) -> Option<String> {
    const MIRRORS: &[&str] = &[
        "https://lyricsplus.prjktla.my.id/v2/lyrics/get",
        "https://lyricsplus.prjktla.workers.dev/v2/lyrics/get",
        "https://lyricsplus-seven.vercel.app/v2/lyrics/get",
        "https://lyrics-plus-backend.vercel.app/v2/lyrics/get",
        "https://lyricsplus.binimum.org/v2/lyrics/get",
        "https://lyricsplus.atomix.one/v2/lyrics/get",
    ];
    let duration = q.duration.to_string();
    let fields = [
        ("title", q.title.as_str()),
        ("artist", q.artist.as_str()),
        ("album", q.album.as_str()),
        ("duration", duration.as_str()),
        ("isrc", q.isrc.as_str()),
    ];
    // Limit each lookup to two concurrent requests and stop dispatching
    // additional mirrors as soon as one returns usable lyrics.
    let (sender, receiver) = std::sync::mpsc::channel();
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    for lane in 0..2 {
        let sender = sender.clone();
        let done = done.clone();
        let owned = fields.map(|(key, value)| (key, value.to_owned()));
        std::thread::spawn(move || {
            use std::sync::atomic::Ordering;
            let fields = owned.each_ref().map(|(key, value)| (*key, value.as_str()));
            for &mirror in MIRRORS.iter().skip(lane).step_by(2) {
                if done.load(Ordering::Acquire) { break; }
                if let Some(lines) = json(mirror, &fields, None).and_then(|value| {
                    value["lyrics"].as_array().filter(|lines| lines.iter()
                        .any(|line| number(&line["time"]).is_some())).cloned()
                }) {
                    done.store(true, Ordering::Release);
                    let _ = sender.send(lines);
                    break;
                }
            }
        });
    }
    drop(sender);
    let lines = receiver.recv().ok()?;
    let mut doc = LyricsDocument::default();
    for line in &lines {
        let Some(start) = number(&line["time"]) else {
            continue;
        };
        let words = timed_words(
            line["syllabus"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|part| {
                    if part["isBackground"].as_bool() == Some(true) {
                        return None;
                    }
                    let time = number(&part["time"])?;
                    let end_ms = number(&part["duration"]).map(|duration| (time + duration) as u64);
                    Some(LyricsWord {
                        time_ms: time as u64,
                        end_ms,
                        text: text(&part["text"])?,
                    })
                }),
        );
        let lyric = if words.is_empty() {
            text(&line["text"]).unwrap_or_default()
        } else {
            words.iter().map(|word| word.text.as_str()).collect()
        };
        let backing = line["syllabus"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|part| part["isBackground"].as_bool() == Some(true))
            .filter_map(|part| text(&part["text"]))
            .collect::<String>();
        if lyric.trim().is_empty() && backing.trim().is_empty() {
            continue;
        }
        let time_ms = words
            .first()
            .map_or(start as u64, |first| (start as u64).min(first.time_ms));
        doc.lines.push(LyricsLine {
            text: lyric,
            time_ms,
            words,
            backing,
            end_ms: number(&line["duration"]).map(|duration| (start + duration) as u64),
            agent: text(&line["element"]["singer"]).unwrap_or_default(),
            ..Default::default()
        });
    }
    document_result(doc)
}

fn kugou(q: &Query) -> Option<String> {
    let duration = q.duration.saturating_mul(1000).to_string();
    let term = format!("{} - {}", q.artist, q.title);
    let results = json(
        "https://lyrics.kugou.com/search",
        &[
            ("ver", "1"),
            ("man", "yes"),
            ("client", "pc"),
            ("keyword", &term),
            ("duration", &duration),
        ],
        None,
    )?;
    let candidate = results["candidates"].as_array()?.iter().find(|candidate| {
        number(&candidate["duration"]).is_none_or(|ms| {
            q.duration == 0 || ms == 0.0 || (ms / 1000.0 - q.duration as f64).abs() <= 8.0
        })
    })?;
    let id = text(&candidate["id"])?;
    let key = text(&candidate["accesskey"])?;
    let response = json(
        "https://lyrics.kugou.com/download",
        &[
            ("fmt", "lrc"),
            ("charset", "utf8"),
            ("client", "pc"),
            ("ver", "1"),
            ("id", &id),
            ("accesskey", &key),
        ],
        None,
    )?;
    let bytes = BASE64_STANDARD.decode(response["content"].as_str()?).ok()?;
    let raw = String::from_utf8(bytes).ok()?;
    Some(
        raw.lines()
            .filter(|line| {
                let body = line.rsplit(']').next().unwrap_or_default().trim();
                ![
                    "作词", "作曲", "编曲", "制作", "演唱", "混音", "录音", "出品",
                ]
                .iter()
                .any(|credit| {
                    body.strip_prefix(credit)
                        .is_some_and(|tail| tail.trim_start().starts_with([':', '：']))
                })
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn spotify_id(q: &Query) -> Option<String> {
    let id = (!q.isrc.is_empty())
        .then(|| {
            json(
                &format!("https://api.deezer.com/track/isrc:{}", urlencoding(&q.isrc)),
                &[],
                None,
            )
            .and_then(|value| value["id"].as_u64())
        })
        .flatten()
        .or_else(|| {
            let term = format!("artist:\"{}\" track:\"{}\"", q.artist, q.title);
            let result = json(
                "https://api.deezer.com/search",
                &[("q", &term), ("limit", "10")],
                None,
            )?;
            result["data"].as_array()?.iter().find(|item| {
                normalized(item["title"].as_str().unwrap_or_default()) == normalized(&q.title)
                    && normalized(item["artist"]["name"].as_str().unwrap_or_default())
                        == normalized(&q.artist)
                    && (q.duration == 0
                        || number(&item["duration"])
                            .is_some_and(|d| (d - q.duration as f64).abs() <= 5.0))
            })?["id"]
                .as_u64()
        })?;
    let url = format!("https://www.deezer.com/track/{id}");
    let links = json(
        "https://api.song.link/v1-alpha.1/links",
        &[("url", &url)],
        None,
    )?;
    let url = links["linksByPlatform"]["spotify"]["url"].as_str()?;
    let track_id = url.split_once("/track/")?.1.split(['?', '/', '#']).next()?;
    (track_id.len() == 22 && track_id.bytes().all(|b| b.is_ascii_alphanumeric()))
        .then(|| track_id.to_string())
}

fn spicy(q: &Query) -> Option<String> {
    let token = std::env::var("MUSIC_PLAYER_SPICY_LYRICS_KEY").ok()?;
    if token.trim().is_empty() {
        return None;
    }
    let id = spotify_id(q)?;
    let response = json(
        &format!("https://api.spicylyrics.org/v1/lyrics/{id}"),
        &[],
        Some(token.trim()),
    )?;
    let body = &response["Body"];
    let kind = body["Type"].as_str()?;
    let lines = body["Content"]
        .as_array()
        .or_else(|| body["Lines"].as_array())?;
    if kind == "Static" {
        return Some(
            lines
                .iter()
                .filter_map(|line| text(line).or_else(|| text(&line["Text"])))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    let mut doc = LyricsDocument::default();
    for line in lines {
        let mut words = Vec::new();
        if kind == "Syllable" {
            words = timed_words(
                line["Lead"]["Syllables"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|part| {
                        let start = number(&part["StartTime"])?;
                        let mut lyric = text(&part["Text"])?;
                        if !part["IsPartOfWord"].as_bool().unwrap_or(false) {
                            lyric.push(' ');
                        }
                        let end_ms =
                            number(&part["EndTime"]).map(|end| (end * 1000.0).round() as u64);
                        Some(LyricsWord {
                            time_ms: (start * 1000.0).round() as u64,
                            end_ms,
                            text: lyric,
                        })
                    }),
            );
        }
        let Some(time_ms) = number(&line["StartTime"])
            .or_else(|| number(&line["Lead"]["StartTime"]))
            .map(|seconds| (seconds * 1000.0).round() as u64)
            .or_else(|| words.first().map(|word| word.time_ms))
        else {
            continue;
        };
        let lyric = if words.is_empty() {
            text(&line["Text"]).unwrap_or_default()
        } else {
            words.iter().map(|word| word.text.as_str()).collect()
        };
        let backing = line["Background"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|group| group["Syllables"].as_array().into_iter().flatten())
            .filter_map(|part| {
                let mut text = text(&part["Text"])?;
                if part["IsPartOfWord"].as_bool() != Some(true) {
                    text.push(' ');
                }
                Some(text)
            })
            .collect::<String>();
        if lyric.is_empty() && backing.is_empty() {
            continue;
        }
        doc.lines.push(LyricsLine {
            text: lyric,
            time_ms,
            words,
            backing,
            end_ms: number(&line["EndTime"])
                .or_else(|| number(&line["Lead"]["EndTime"]))
                .map(|end| (end * 1000.0).round() as u64),
            romanization: text(&line["TransliteratedText"])
                .or_else(|| text(&line["Lead"]["TransliteratedText"]))
                .unwrap_or_default(),
            agent: if line["OppositeAligned"].as_bool() == Some(true) {
                "v2".into()
            } else {
                "v1".into()
            },
            ..Default::default()
        });
    }
    document_result(doc)
}

fn lookup(provider: &str, q: &Query) -> Option<LyricsMatch> {
    let raw = match provider {
        "BiniLyrics" => bini(q),
        "BetterLyrics" => better(q, false),
        "BetterLyrics Portato" => better(q, true),
        "LyricsPlus" => lyrics_plus(q),
        "Unison" => unison(q),
        "KuGou" => kugou(q),
        "Spicy Lyrics" => spicy(q),
        _ => None,
    }?;
    raw_match(provider, q, raw)
}

fn search_lokal_fallback(
    client: &mut LrclibSearchClient,
    track: &Track,
    excluded: &[&str],
    prefer_word_timing: bool,
) -> Result<Option<LyricsMatch>, String> {
    let (title, artist) = normalize_query(&track.title, &track.artist);
    if title.is_empty() || artist.is_empty() {
        return Ok(None);
    }
    let isrc =
        crate::metadata::read_track_isrc(std::path::Path::new(&track.path)).unwrap_or_default();
    let query = Query {
        title,
        artist,
        album: track.album.clone(),
        duration: (track.duration_ms + 500) / 1000,
        isrc,
    };
    let results = std::thread::scope(|scope| {
        let query = &query;
        let workers: Vec<_> = [
            "BiniLyrics",
            "Spicy Lyrics",
            "BetterLyrics",
            "BetterLyrics Portato",
            "LyricsPlus",
            "Unison",
            "KuGou",
        ]
        .into_iter()
        .filter(|source| {
            !excluded
                .iter()
                .any(|item| item.eq_ignore_ascii_case(source))
        })
        .map(|source| scope.spawn(move || lookup(source, query)))
        .collect();
        let primary = (!excluded
            .iter()
            .any(|item| item.eq_ignore_ascii_case("LRCLIB")))
        .then(|| {
            scope.spawn(|| {
                client.search_best_match(
                    &track.title,
                    &track.artist,
                    track.duration_ms as f64 / 1000.0,
                )
            })
        });
        let mut results: Vec<_> = workers
            .into_iter()
            .filter_map(|worker| worker.join().ok().flatten())
            .collect();
        if let Some(position) = results.iter().position(|result| result.source == "KuGou") {
            if let Some(result) = primary
                .and_then(|worker| worker.join().ok())
                .and_then(Result::ok)
                .flatten()
            {
                results.insert(position, result);
            }
        } else if let Some(result) = primary
            .and_then(|worker| worker.join().ok())
            .and_then(Result::ok)
            .flatten()
        {
            results.push(result);
        }
        results
    });
    let best = results
        .into_iter()
        .enumerate()
        .map(|(index, result)| {
            let explicit = !is_censored_lyrics(&result.raw);
            let word_timed = has_word_timing(&result.raw);
            let rating = if word_timed {
                2
            } else if result.timed {
                1
            } else {
                0
            };
            (
                (explicit, prefer_word_timing && word_timed, rating, std::cmp::Reverse(index)),
                result,
            )
        })
        .max_by_key(|(rank, _)| *rank)
        .map(|(_, result)| result);
    if best.as_ref().is_some_and(|result| !is_censored_lyrics(&result.raw)) {
        return Ok(best);
    }
    if excluded
        .iter()
        .any(|item| item.eq_ignore_ascii_case("lyrics.ovh"))
    {
        return Ok(best);
    }
    match ovh::search(&track.title, &track.artist) {
        Ok(Some(candidate)) if best.as_ref().is_none_or(|current| {
            is_better_match(&candidate, current, prefer_word_timing)
        }) => Ok(Some(candidate)),
        Err(error) if best.is_none() => Err(error),
        _ => Ok(best),
    }
}

/// Fetch a track using the chosen policy. Local and cached lyrics are resolved
/// by the caller before any song metadata is sent to online services.
pub fn search(
    client: &mut LrclibSearchClient,
    track: &Track,
    profile: &str,
) -> Result<Option<LyricsMatch>, String> {
    search_with_timing_preference(client, track, profile, false)
}

/// Fetches lyrics using the selected provider first. When word timing is
/// requested, it checks the alternate providers if that provider only has
/// line timing, then keeps the selected provider's result if no richer match
/// is available.
pub fn search_with_timing_preference(
    client: &mut LrclibSearchClient,
    track: &Track,
    profile: &str,
    prefer_word_timing: bool,
) -> Result<Option<LyricsMatch>, String> {
    let lrclib = |client: &mut LrclibSearchClient| {
        client.search_best_match(
            &track.title,
            &track.artist,
            track.duration_ms as f64 / 1000.0,
        )
    };
    if profile == "LRCLIB" {
        let primary = lrclib(client).ok().flatten();
        return prefer_match_fallback(client, track, &["LRCLIB"], primary, prefer_word_timing);
    }
    if profile == "lyrics.ovh" {
        let primary = ovh::search(&track.title, &track.artist).ok().flatten();
        return prefer_match_fallback(client, track, &["lyrics.ovh"], primary, prefer_word_timing);
    }
    if profile == "LRCLIB + lyrics.ovh" {
        let primary = lrclib(client).ok().flatten();
        if primary.as_ref().is_some_and(|matched| {
            !is_censored_lyrics(&matched.raw)
                && (!prefer_word_timing || has_word_timing(&matched.raw))
        }) {
            return Ok(primary);
        }
        let secondary = ovh::search(&track.title, &track.artist).ok().flatten();
        let combined = match (primary, secondary) {
            (Some(primary), Some(secondary)) => {
                if is_better_match(&secondary, &primary, prefer_word_timing) {
                    Some(secondary)
                } else {
                    Some(primary)
                }
            }
            (primary, secondary) => primary.or(secondary),
        };
        return prefer_match_fallback(
            client,
            track,
            &["LRCLIB", "lyrics.ovh"],
            combined,
            prefer_word_timing,
        );
    }
    let (title, artist) = normalize_query(&track.title, &track.artist);
    if title.is_empty() || artist.is_empty() {
        return Ok(None);
    }
    let isrc =
        crate::metadata::read_track_isrc(std::path::Path::new(&track.path)).unwrap_or_default();
    let q = Query {
        title,
        artist,
        album: track.album.clone(),
        duration: (track.duration_ms + 500) / 1000,
        isrc,
    };
    if profile != "Lokal providers" {
        if let Some(result) = lookup(profile, &q) {
            return prefer_match_fallback(
                client,
                track,
                &[profile],
                Some(result),
                prefer_word_timing,
            );
        }
        return search_lokal_fallback(client, track, &[profile], prefer_word_timing);
    }
    search_lokal_fallback(client, track, &[], prefer_word_timing)
}
