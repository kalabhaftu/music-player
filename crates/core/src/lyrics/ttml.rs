use crate::models::{LyricsDocument, LyricsLine, LyricsWord};
use roxmltree::{Document, Node};

fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|item| item.name() == name)
        .map(|item| item.value())
}

fn clock(value: &str) -> Option<u64> {
    let value = value.trim();
    let seconds = if let Some(ms) = value.strip_suffix("ms") {
        ms.parse::<f64>().ok()? / 1000.0
    } else if let Some(seconds) = value.strip_suffix('s') {
        seconds.parse().ok()?
    } else {
        let mut fields = value.rsplit(':');
        let seconds = fields.next()?.parse::<f64>().ok()?;
        let minutes = fields
            .next()
            .map_or(Some(0.0), |part| part.parse::<f64>().ok())?;
        let hours = fields
            .next()
            .map_or(Some(0.0), |part| part.parse::<f64>().ok())?;
        if fields.next().is_some() {
            return None;
        }
        hours * 3600.0 + minutes * 60.0 + seconds
    };
    (seconds.is_finite() && (0.0..=86400.0).contains(&seconds))
        .then_some((seconds * 1000.0).round() as u64)
}

fn compact(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn gather(
    node: Node<'_, '_>,
    text: &mut String,
    words: &mut Vec<LyricsWord>,
    backing: &mut String,
) {
    for child in node.children() {
        if child.is_text() {
            let fragment = child.text().unwrap_or_default();
            text.push_str(fragment);
            if let Some(word) = words.last_mut() {
                word.text.push_str(fragment);
            }
            continue;
        }
        if !child.is_element() {
            continue;
        }
        match attribute(child, "role") {
            Some("x-bg") => {
                let mut voice = String::new();
                gather(child, &mut voice, &mut Vec::new(), &mut String::new());
                backing.push_str(&voice);
                continue;
            }
            Some("x-translation" | "x-roman") => continue,
            _ => {}
        }
        if child.has_tag_name("br") {
            text.push(' ');
            if let Some(word) = words.last_mut() {
                word.text.push(' ');
            }
            continue;
        }
        let begin = attribute(child, "begin").and_then(clock);
        if let Some(time_ms) = begin.filter(|_| {
            !child
                .descendants()
                .skip(1)
                .any(|nested| attribute(nested, "begin").is_some())
        }) {
            let mut fragment = String::new();
            gather(child, &mut fragment, &mut Vec::new(), backing);
            if !fragment.trim().is_empty() {
                words.push(LyricsWord {
                    time_ms,
                    end_ms: attribute(child, "end")
                        .and_then(clock)
                        .filter(|end| *end >= time_ms),
                    text: fragment.clone(),
                });
            }
            text.push_str(&fragment);
        } else {
            gather(child, text, words, backing);
        }
    }
}

fn linked_text(xml: &Document<'_>, kind: &str, key: &str) -> String {
    xml.descendants()
        .filter(|node| node.has_tag_name(kind))
        .flat_map(|node| node.descendants())
        .find(|node| node.has_tag_name("text") && attribute(*node, "for") == Some(key))
        .map(|node| {
            let mut text = String::new();
            gather(node, &mut text, &mut Vec::new(), &mut String::new());
            compact(&text)
        })
        .unwrap_or_default()
}

/// Reads lyric paragraphs and timed spans from a TTML document.
/// Untimed documents return their readable text separately.
pub fn parse_ttml(raw: &str) -> Option<(LyricsDocument, String)> {
    let options = roxmltree::ParsingOptions {
        nodes_limit: 100_000,
        ..Default::default()
    };
    let xml =
        Document::parse_with_options(raw.trim_start_matches('\u{feff}').trim(), options).ok()?;
    let root = xml.root_element();
    if !root.has_tag_name("tt") {
        return None;
    }
    let body = root.children().find(|node| node.has_tag_name("body"))?;
    let mut result = LyricsDocument::default();
    let mut plain = Vec::new();
    for paragraph in body.descendants().filter(|node| node.has_tag_name("p")) {
        let mut text = String::new();
        let mut words = Vec::new();
        let mut backing = String::new();
        gather(paragraph, &mut text, &mut words, &mut backing);
        let text = compact(&text);
        let backing = compact(&backing);
        if text.is_empty() && backing.is_empty() {
            continue;
        }
        plain.push(if text.is_empty() {
            backing.clone()
        } else {
            text.clone()
        });
        let Some(time_ms) = attribute(paragraph, "begin")
            .and_then(clock)
            .or_else(|| words.first().map(|word| word.time_ms))
        else {
            continue;
        };
        // Normalise whitespace in fragments while preserving syllable boundaries.
        for word in &mut words {
            let leading = word.text.starts_with(char::is_whitespace);
            let trailing = word.text.ends_with(char::is_whitespace);
            let core = compact(&word.text);
            word.text = format!(
                "{}{core}{}",
                if leading { " " } else { "" },
                if trailing { " " } else { "" }
            );
        }
        let key = attribute(paragraph, "key");
        let word_text: String = words.iter().map(|word| word.text.as_str()).collect();
        if word_text.trim() != text
            || words
                .windows(2)
                .any(|pair| pair[0].time_ms > pair[1].time_ms)
        {
            words.clear();
        }
        result.lines.push(LyricsLine {
            time_ms,
            text,
            words,
            end_ms: attribute(paragraph, "end")
                .and_then(clock)
                .filter(|end| *end >= time_ms),
            backing,
            agent: attribute(paragraph, "agent")
                .unwrap_or_default()
                .to_string(),
            translation: key.map_or_else(String::new, |key| linked_text(&xml, "translation", key)),
            romanization: key
                .map_or_else(String::new, |key| linked_text(&xml, "transliteration", key)),
        });
    }
    result.lines.sort_by_key(|line| line.time_ms);
    if let Some(lang) = attribute(root, "lang") {
        result
            .metadata
            .insert("language".to_string(), lang.to_string());
    }
    (!plain.is_empty()).then(|| (result, plain.join("\n")))
}
