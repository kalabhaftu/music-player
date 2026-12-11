use crate::models::{LyricsDocument, LyricsLine, LyricsWord};
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

static TIMESTAMP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[(\d+):(\d{1,2})(?:[.:](\d+))?\]").unwrap());

static WORD_TIMESTAMP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<(\d+):(\d{1,2})(?:[.:](\d+))?>").unwrap());

static METADATA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\[([a-z][a-z0-9_-]*):([^\]]*)\]$").unwrap());

static SECTION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\[\s*(?:verse|chorus|bridge|intro|outro|hook|pre-chorus|post-chorus|interlude|solo|breakdown|drop|refrain|tag|part)\b[^\]]*\]\s*").unwrap()
});

/// Shifts all timestamps after the one edited line start by its signed delta.
pub fn calibrate_lrc(original: &str, edited: &str) -> Result<String, &'static str> {
    static START: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\s*(\[[0-9]+:[0-9]{1,2}(?:[.:][0-9]+)?\])").unwrap());
    static TIMING: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\[([0-9]+:[0-9]{1,2}(?:[.:][0-9]+)?)\]|<([0-9]+:[0-9]{1,2}(?:[.:][0-9]+)?)>")
            .unwrap()
    });
    fn millis(tag: &str) -> Option<i64> {
        let (minutes, rest) = tag.split_once(':')?;
        let (seconds, fraction) = rest.split_once(['.', ':']).unwrap_or((rest, ""));
        let seconds = seconds.parse::<i64>().ok().filter(|s| *s < 60)?;
        let fraction = &fraction[..fraction.len().min(3)];
        let fraction_ms = if fraction.is_empty() {
            0
        } else {
            fraction.parse::<i64>().ok()? * 10_i64.pow((3 - fraction.len()) as u32)
        };
        minutes
            .parse::<i64>()
            .ok()?
            .checked_mul(60_000)?
            .checked_add(seconds * 1_000 + fraction_ms)
    }

    let starts = |raw: &str| -> Result<Vec<_>, &'static str> {
        raw.lines()
            .enumerate()
            .filter_map(|(row, line)| {
                let start = START.captures(line)?;
                Some(
                    millis(&start[1][1..start[1].len() - 1])
                        .map(|time| (row, time))
                        .ok_or("A line has an invalid timestamp."),
                )
            })
            .collect()
    };
    let before = starts(original)?;
    let after = starts(edited)?;
    if before.is_empty() || before.len() != after.len() {
        return Err("Calibration needs the same timestamped lines as the original LRC.");
    }
    let mut changed = before.iter().zip(&after).filter(|(a, b)| a.1 != b.1);
    let Some(((_, old), (anchor, new))) = changed.next() else {
        return Ok(edited.to_owned());
    };
    if changed.next().is_some() {
        return Err("Edit one starting timestamp at a time to calibrate the following lines.");
    }
    let delta = new - old;
    let mut result = String::with_capacity(edited.len());
    for (row, line) in edited.split_inclusive('\n').enumerate() {
        let Some(start) = START.captures(line).filter(|_| row >= *anchor) else {
            result.push_str(line);
            continue;
        };
        // The edited anchor is already at its new time. Its word markers
        // and any repeated timestamps on that row still need the shift.
        let mut cursor = if row == *anchor {
            start.get(1).unwrap().end()
        } else {
            0
        };
        result.push_str(&line[..cursor]);
        let start = cursor;
        for token in TIMING.captures_iter(&line[start..]) {
            let whole = token.get(0).unwrap();
            result.push_str(&line[cursor..start + whole.start()]);
            cursor = start + whole.end();
            let time = token.get(1).or_else(|| token.get(2)).unwrap();
            let shifted = millis(time.as_str())
                .and_then(|ms| ms.checked_add(delta))
                .filter(|ms| *ms >= 0)
                .ok_or("Calibration would move a timestamp outside the valid range.")?;
            let minutes = shifted / 60_000;
            let seconds = shifted / 1_000 % 60;
            let fraction = shifted % 1_000;
            let (open, close) = if token.get(1).is_some() {
                ('[', ']')
            } else {
                ('<', '>')
            };
            result.push_str(&format!(
                "{open}{minutes:02}:{seconds:02}.{fraction:03}{close}"
            ));
        }
        result.push_str(&line[cursor..]);
    }
    Ok(result)
}

pub fn parse_lrc(text: &str) -> LyricsDocument {
    let mut lines: Vec<LyricsLine> = Vec::new();
    let mut translations = Vec::new();
    let mut previous: Option<std::ops::Range<usize>> = None;
    let mut sung_rows = 0usize;
    let mut metadata = HashMap::new();
    let mut offset_ms: i64 = 0;

    let clean_text = text
        .trim_start_matches('\u{FEFF}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");

    for raw_line in clean_text.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            previous = None;
            continue;
        }

        // Check if line is purely a section tag
        if SECTION_RE.is_match(trimmed) {
            previous = None;
            continue;
        }
        if let Some(translation) = trimmed.strip_prefix("[tr:").and_then(|s| s.strip_suffix(']')) {
            if let Some(rows) = previous.take() {
                for line in &mut lines[rows] {
                    line.translation = translation.trim().to_string();
                }
            }
            continue;
        }

        // Check metadata tag (e.g. [ar:Artist], [offset:150])
        if let Some(caps) = METADATA_RE.captures(trimmed) {
            let key = caps.get(1).map_or("", |m| m.as_str());
            let val = caps.get(2).map_or("", |m| m.as_str()).trim();

            if key.eq_ignore_ascii_case("offset") {
                if let Ok(ms) = val.parse::<i64>() {
                    offset_ms = ms;
                }
            } else {
                metadata.insert(key.to_string(), val.to_string());
            }
            continue;
        }

        // Extract timestamps
        let matches: Vec<_> = TIMESTAMP_RE.find_iter(raw_line).collect();
        if matches.is_empty() {
            if let Some(rows) = previous.take() {
                translations.push((rows, trimmed));
            }
            continue;
        }
        previous = None;

        // Collect lyric text following the last timestamp
        let last_match = matches.last().unwrap();
        let lyric_start = last_match.end();
        let lyric_text = raw_line[lyric_start..].trim();
        let mut words = Vec::new();
        let tags: Vec<_> = WORD_TIMESTAMP_RE.captures_iter(lyric_text).collect();
        for (index, tag) in tags.iter().enumerate() {
            let whole = tag.get(0).expect("timestamp capture");
            let start = whole.end();
            let end = tags
                .get(index + 1)
                .and_then(|next| next.get(0))
                .map_or(lyric_text.len(), |next| next.start());
            let fragment = &lyric_text[start..end];
            if fragment.is_empty() {
                continue;
            }
            let minutes = tag[1].parse::<u64>().unwrap_or(0);
            let seconds = tag[2].parse::<u64>().unwrap_or(0);
            if seconds >= 60 {
                continue;
            }
            let fraction = tag.get(3).map_or("", |m| m.as_str());
            let millis = match fraction.len() {
                0 => 0,
                1 => fraction.parse::<u64>().unwrap_or(0) * 100,
                2 => fraction.parse::<u64>().unwrap_or(0) * 10,
                _ => fraction[..3].parse::<u64>().unwrap_or(0),
            };
            let time_ms = minutes
                .saturating_mul(60_000)
                .saturating_add(seconds * 1000)
                .saturating_add(millis);
            words.push(LyricsWord {
                time_ms,
                end_ms: None,
                text: fragment.to_string(),
            });
        }
        let without_word_tags = WORD_TIMESTAMP_RE.replace_all(lyric_text, "");
        let clean_lyric = SECTION_RE
            .replace_all(&without_word_tags, "")
            .trim()
            .to_string();
        let joined: String = words.iter().map(|word| word.text.as_str()).collect();
        if joined.trim() != clean_lyric
            || words
                .windows(2)
                .any(|pair| pair[0].time_ms > pair[1].time_ms)
        {
            words.clear();
        }

        if clean_lyric.is_empty() {
            continue;
        }

        let first_index = lines.len();
        for m in &matches {
            if let Some(caps) = TIMESTAMP_RE.captures(m.as_str()) {
                let mins: u64 = caps
                    .get(1)
                    .and_then(|c| c.as_str().parse().ok())
                    .unwrap_or(0);
                let secs: u64 = caps
                    .get(2)
                    .and_then(|c| c.as_str().parse().ok())
                    .unwrap_or(0);
                let frac_str = caps.get(3).map_or("", |c| c.as_str());

                let ms: u64 = if frac_str.is_empty() {
                    0
                } else if frac_str.len() == 1 {
                    frac_str.parse::<u64>().unwrap_or(0) * 100
                } else if frac_str.len() == 2 {
                    frac_str.parse::<u64>().unwrap_or(0) * 10
                } else {
                    let clamped = &frac_str[..3.min(frac_str.len())];
                    clamped.parse::<u64>().unwrap_or(0)
                };

                let time_ms = mins
                    .saturating_mul(60_000)
                    .saturating_add(secs * 1_000 + ms);
                lines.push(LyricsLine {
                    time_ms,
                    text: clean_lyric.clone(),
                    words: words.clone(),
                    ..LyricsLine::default()
                });
            }
        }
        if first_index != lines.len() {
            previous = Some(first_index..lines.len());
            sung_rows += 1;
        }
    }
    // Bilingual LRC commonly places an unstamped translation below each
    // timed row. Ignore isolated comments in otherwise monolingual files.
    if translations.len() >= 2 && translations.len() >= sung_rows.div_ceil(2) {
        for (rows, text) in translations {
            for line in &mut lines[rows] {
                line.translation = text.to_string();
            }
        }
    }

    lines.sort_by_key(|l| l.time_ms);
    LyricsDocument {
        lines,
        offset_ms,
        metadata,
    }
}

pub fn plain_text(text: &str) -> String {
    let clean_text = text
        .trim_start_matches('\u{FEFF}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let mut output = Vec::new();

    for raw in clean_text.lines() {
        let trimmed = raw.trim();
        if METADATA_RE.is_match(trimmed) {
            continue;
        }
        let stripped = TIMESTAMP_RE.replace_all(raw, "");
        let stripped_words = WORD_TIMESTAMP_RE.replace_all(&stripped, "");
        let clean = SECTION_RE
            .replace_all(stripped_words.trim(), "")
            .trim()
            .to_string();
        if !clean.is_empty() {
            output.push(clean);
        }
    }

    output.join("\n")
}

pub fn format_lrc(doc: &LyricsDocument) -> String {
    let mut out = String::new();

    for (k, v) in &doc.metadata {
        out.push_str(&format!("[{}:{}]\n", k, v));
    }
    if doc.offset_ms != 0 {
        out.push_str(&format!("[offset:{}]\n", doc.offset_ms));
    }

    for line in &doc.lines {
        let mins = line.time_ms / 60_000;
        let secs = (line.time_ms % 60_000) / 1_000;
        let ms = (line.time_ms % 1_000) / 10;
        out.push_str(&format!("[{:02}:{:02}.{:02}]", mins, secs, ms));
        let joined: String = line.words.iter().map(|word| word.text.as_str()).collect();
        if !line.words.is_empty() && joined.trim() == line.text {
            for word in &line.words {
                let minutes = word.time_ms / 60_000;
                let seconds = (word.time_ms % 60_000) / 1_000;
                let millis = word.time_ms % 1_000;
                out.push_str(&format!(
                    "<{minutes:02}:{seconds:02}.{millis:03}>{}",
                    word.text
                ));
            }
        } else {
            out.push_str(&line.text);
        }
        out.push('\n');
        if !line.translation.trim().is_empty() {
            out.push_str(&format!("[tr:{}]\n", line.translation.split_whitespace().collect::<Vec<_>>().join(" ")));
        }
    }

    out
}

/// QQ-style karaoke lyrics use offsets and durations in milliseconds.
pub(crate) fn parse_karaoke_lrc(text: &str) -> LyricsDocument {
    static LINE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\[(\d{1,8}),(\d{1,8})\](.+)$").unwrap());
    static PREFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\((\d{1,8}),(\d{1,8})(?:,\d{1,8})?\)([^()]*)").unwrap());
    static SUFFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"([^()]*)\((\d{1,8}),(\d{1,8})(?:,\d{1,8})?\)").unwrap());
    let mut document = LyricsDocument::default();
    for source in text.lines() {
        let Some(line) = LINE.captures(source.trim()) else {
            continue;
        };
        let start = line[1].parse::<u64>().unwrap_or_default();
        let duration = line[2].parse::<u64>().unwrap_or_default();
        let units = |pattern: &Regex, text_index, start_index, duration_index| {
            pattern
                .captures_iter(&line[3])
                .filter_map(|unit| {
                    let text = unit.get(text_index)?.as_str();
                    let time_ms = unit.get(start_index)?.as_str().parse::<u64>().ok()?;
                    let duration = unit.get(duration_index)?.as_str().parse::<u64>().ok()?;
                    (!text.is_empty()).then(|| LyricsWord {
                        text: text.to_string(),
                        time_ms,
                        end_ms: Some(time_ms + duration),
                    })
                })
                .collect::<Vec<_>>()
        };
        let prefix = units(&PREFIX, 3, 1, 2);
        let suffix = units(&SUFFIX, 1, 2, 3);
        let characters = |words: &[LyricsWord]| {
            words
                .iter()
                .map(|word| word.text.trim().chars().count())
                .sum::<usize>()
        };
        let words = if characters(&prefix) >= characters(&suffix) {
            prefix
        } else {
            suffix
        };
        let Some(first) = words.first() else {
            continue;
        };
        let time_ms = start.min(first.time_ms);
        let text = words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<String>()
            .trim()
            .to_string();
        if !text.is_empty() {
            document.lines.push(LyricsLine {
                time_ms,
                end_ms: Some(start + duration),
                text,
                words,
                ..Default::default()
            });
        }
    }
    document.lines.sort_by_key(|line| line.time_ms);
    document
}
