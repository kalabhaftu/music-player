use super::*;

// ======================================================================
// ID3v2 writer (MP3 / AAC / WAV / AIFF / DSF)
// ======================================================================

/// A raw ID3v2 frame: normalized 4-character id + untouched content bytes.
#[derive(Debug, Clone)]
pub(super) struct Id3Frame {
    id: String,
    flags: [u8; 2],
    content: Vec<u8>,
}

/// Parses an ID3v2 tag into raw frames, preserving every frame byte (the
/// writer re-renders unknown and binary frames verbatim).
pub(super) fn parse_id3_tag(data: &[u8]) -> Option<(Vec<Id3Frame>, u8, usize)> {
    if data.len() < 10 || &data[0..3] != b"ID3" {
        return None;
    }
    let version = data[3];
    let tag_size = synchsafe_u32(&data[6..10]) as usize;
    let total = 10 + tag_size;
    if total > data.len() {
        return None;
    }
    let mut payload = &data[10..total];
    // Extended header (flag bit 6): v4 stores a synchsafe length, v3 a plain u32.
    if data[5] & 0x40 != 0 && payload.len() >= 4 {
        let ext_len = if version == 4 {
            synchsafe_u32(&payload[0..4]) as usize
        } else {
            u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize
        };
        payload = &payload[ext_len.min(payload.len())..];
    }

    let v22 = version == 2;
    let header_len = if v22 { 6 } else { 10 };
    let mut frames = Vec::new();
    let mut cursor = 0usize;
    while cursor + header_len <= payload.len() {
        if payload[cursor] == 0 {
            break; // padding
        }
        let id_raw = String::from_utf8_lossy(
            &payload[cursor..cursor + if v22 { 3 } else { 4 }],
        )
        .to_string();
        let (size, flags): (usize, [u8; 2]) = if v22 {
            let s = ((payload[cursor + 3] as usize) << 16)
                | ((payload[cursor + 4] as usize) << 8)
                | (payload[cursor + 5] as usize);
            (s, [0, 0])
        } else if version == 4 {
            (
                synchsafe_u32(&payload[cursor + 4..cursor + 8]) as usize,
                [payload[cursor + 8], payload[cursor + 9]],
            )
        } else {
            (
                u32::from_be_bytes([
                    payload[cursor + 4],
                    payload[cursor + 5],
                    payload[cursor + 6],
                    payload[cursor + 7],
                ]) as usize,
                [payload[cursor + 8], payload[cursor + 9]],
            )
        };
        cursor += header_len;
        if size == 0 || cursor + size > payload.len() {
            break;
        }
        let id = normalize_v22_frame_id(&id_raw);
        if !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            break; // implausible frame id: treat the rest as audio
        }
        frames.push(Id3Frame {
            id,
            flags,
            content: payload[cursor..cursor + size].to_vec(),
        });
        cursor += size;
    }
    Some((frames, version, total))
}

pub(super) fn synchsafe_u32(bytes: &[u8]) -> u32 {
    ((bytes[0] as u32 & 0x7F) << 21)
        | ((bytes[1] as u32 & 0x7F) << 14)
        | ((bytes[2] as u32 & 0x7F) << 7)
        | (bytes[3] as u32 & 0x7F)
}

pub(super) fn synchsafe_bytes(value: usize) -> [u8; 4] {
    let v = value as u32;
    [
        ((v >> 21) & 0x7F) as u8,
        ((v >> 14) & 0x7F) as u8,
        ((v >> 7) & 0x7F) as u8,
        (v & 0x7F) as u8,
    ]
}

/// UTF-8 text-frame content: encoding byte 3 + NUL-separated values.
pub(super) fn id3_text_content(values: &[String]) -> Vec<u8> {
    let mut content = vec![3u8];
    for value in values {
        content.extend_from_slice(value.as_bytes());
        content.push(0);
    }
    content
}

/// Splits a text frame's content into its values (drops empties).
pub(super) fn id3_text_values(content: &[u8]) -> Vec<String> {
    if content.is_empty() {
        return Vec::new();
    }
    let encoding = content[0];
    decode_id3_strings(&content[1..], encoding)
        .into_iter()
        .filter(|v| !v.trim().is_empty())
        .collect()
}

/// Rebuilds a COMM frame: encoding + original language + empty description +
/// the comment text (mirrors the reader's [lang, desc, text] split).
pub(super) fn rebuild_comm_frame(existing: Option<&Id3Frame>, text: &str) -> Option<Id3Frame> {
    let language: &[u8] = match existing {
        Some(frame) if frame.content.len() >= 4 => &frame.content[1..4],
        _ => b"XXX",
    };
    let mut content = vec![3u8];
    content.extend_from_slice(language);
    content.push(0); // empty description
    content.extend_from_slice(text.as_bytes());
    content.push(0);
    Some(Id3Frame {
        id: "COMM".to_string(),
        flags: [0, 0],
        content,
    })
}

/// Rebuilds a USLT frame: encoding + language + empty description + text.
pub(super) fn rebuild_uslt_frame(existing: Option<&Id3Frame>, text: &str) -> Option<Id3Frame> {
    let language: &[u8] = match existing {
        Some(frame) if frame.content.len() >= 4 => &frame.content[1..4],
        _ => b"eng",
    };
    let mut content = vec![3u8];
    content.extend_from_slice(language);
    content.push(0);
    content.extend_from_slice(text.as_bytes());
    content.push(0);
    Some(Id3Frame {
        id: "USLT".to_string(),
        flags: [0, 0],
        content,
    })
}

/// Rebuilds an APIC frame with the new artwork: encoding + mime + picture
/// type (3 = front cover) + empty description + image bytes.
pub(super) fn build_apic_frame(image: &[u8], mime: &str) -> Id3Frame {
    let mut content = vec![3u8];
    content.extend_from_slice(mime.as_bytes());
    content.push(0);
    content.push(0x03);
    content.push(0); // empty description
    content.extend_from_slice(image);
    Id3Frame {
        id: "APIC".to_string(),
        flags: [0, 0],
        content,
    }
}

/// Builds a TXXX frame: encoding + description + text values.
pub(super) fn build_txxx_frame(description: &str, values: &[String]) -> Id3Frame {
    let mut content = vec![3u8];
    content.extend_from_slice(description.as_bytes());
    content.push(0);
    for value in values {
        content.extend_from_slice(value.as_bytes());
        content.push(0);
    }
    Id3Frame {
        id: "TXXX".to_string(),
        flags: [0, 0],
        content,
    }
}

/// TXXX frame description (None when the frame is not parseable user text).
pub(super) fn txxx_description(frame: &Id3Frame) -> Option<String> {
    let encoding = *frame.content.first()?;
    let (description, _) = split_id3_string(&frame.content[1..], encoding)?;
    Some(description)
}

pub(super) fn remove_frames<F: Fn(&Id3Frame) -> bool>(frames: &mut Vec<Id3Frame>, predicate: F) {
    frames.retain(|frame| !predicate(frame));
}

pub(super) fn set_text_frame(frames: &mut Vec<Id3Frame>, id: &str, values: &[String]) {
    let upper = id.to_ascii_uppercase();
    remove_frames(frames, |frame| frame.id.eq_ignore_ascii_case(&upper));
    if !values.is_empty() {
        frames.push(Id3Frame {
            id: upper,
            flags: [0, 0],
            content: id3_text_content(values),
        });
    }
}

pub(super) fn set_txxx_frame(frames: &mut Vec<Id3Frame>, description: &str, values: &[String]) {
    remove_frames(frames, |frame| {
        frame.id.eq_ignore_ascii_case("TXXX")
            && txxx_description(frame)
                .map(|d| d.eq_ignore_ascii_case(description))
                .unwrap_or(false)
    });
    if !values.is_empty() {
        frames.push(build_txxx_frame(description, values));
    }
}

/// The TRCK/TPOS composite read from the current frames ("n" or "n/total").
pub(super) fn composite_parts(frames: &[Id3Frame], id: &str) -> (Option<u32>, Option<u32>) {
    let value = frames
        .iter()
        .find(|frame| frame.id.eq_ignore_ascii_case(id))
        .and_then(|frame| id3_text_values(&frame.content).first().cloned());
    let Some(value) = value else {
        return (None, None);
    };
    let mut parts = value.split('/');
    let number = parts
        .next()
        .and_then(|p| p.trim().parse::<u32>().ok())
        .filter(|n| *n > 0);
    let total = parts
        .next()
        .and_then(|p| p.trim().parse::<u32>().ok())
        .filter(|n| *n > 0);
    (number, total)
}

/// Renders a "n/total" composite; None removes the frame.
pub(super) fn render_composite(number: Option<u32>, total: Option<u32>) -> Option<Vec<String>> {
    match (number, total) {
        (Some(n), Some(t)) => Some(vec![format!("{}/{}", n, t)]),
        (Some(n), None) => Some(vec![n.to_string()]),
        (None, Some(t)) => Some(vec![format!("/{}", t)]),
        (None, None) => None,
    }
}

/// Replaces an ID3v2 tag at the head of `data` (MP3/AAC). The rest of the
/// file is preserved verbatim; a trailing ID3v1 tag is never touched.
pub(super) fn rewrite_id3_head(data: &[u8], plan: &EditPlan, is_aac: bool) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let _ = is_aac;
    if data.len() >= 3 && &data[0..3] == b"ID3" {
        if parse_id3_tag(data).is_none() {
            return Err("Could not parse the existing ID3v2 tag.".into());
        }
    }
    let (existing_frames, _, tag_len) = parse_id3_tag(data).unwrap_or_default();
    let audio = if tag_len > 0 { &data[tag_len..] } else { data };
    let frames = apply_id3_edits(existing_frames, plan);
    if frames.is_empty() {
        return Ok(audio.to_vec());
    }
    let tag = render_id3v2_tag(&frames)?;
    let mut out = Vec::with_capacity(tag.len() + audio.len());
    out.extend_from_slice(&tag);
    out.extend_from_slice(audio);
    Ok(out)
}

/// Builds the new frame list from the existing raw frames plus the edit plan.
pub(super) fn apply_id3_edits(mut frames: Vec<Id3Frame>, plan: &EditPlan) -> Vec<Id3Frame> {
    // Standard fields: only assigned values are written; untouched frames stay raw.
    if let Some(title) = plan.title.as_ref() {
        set_text_frame(&mut frames, "TIT2", std::slice::from_ref(title));
    }
    if let Some(artists) = plan.artists.as_ref() {
        set_text_frame(&mut frames, "TPE1", artists);
    }
    if let Some(album) = plan.album.as_ref() {
        set_text_frame(&mut frames, "TALB", std::slice::from_ref(album));
    }
    if let Some(album_artists) = plan.album_artists.as_ref() {
        set_text_frame(&mut frames, "TPE2", album_artists);
    }
    if let Some(genres) = plan.genres.as_ref() {
        set_text_frame(&mut frames, "TCON", genres);
    }

    // Year / Date tagged: TDRC wins, TYER stays alongside for v2.3 readers.
    if plan.year.is_some() {
        remove_frames(&mut frames, |frame| {
            matches!(frame.id.to_ascii_uppercase().as_str(), "TYER" | "TDAT" | "TDRC")
        });
        if let Some(year) = plan.year.filter(|y| *y > 0) {
            set_text_frame(&mut frames, "TDRC", &[year.to_string()]);
            set_text_frame(&mut frames, "TYER", &[year.to_string()]);
        }
    }
    if let Some(date_tagged) = plan.date_tagged.as_ref() {
        set_text_frame(&mut frames, "TDRC", &[]);
        if !date_tagged.trim().is_empty() {
            set_text_frame(&mut frames, "TDRC", std::slice::from_ref(date_tagged));
        }
    }

    // Track / disc composites ("n/total").
    if plan.track.is_some() || plan.track_count.is_some() {
        let (number, total) = composite_parts(&frames, "TRCK");
        let number = plan.track.filter(|t| *t > 0).or(number);
        let total = plan
            .track_count
            .filter(|t| *t > 0)
            .or(total.filter(|_| plan.track_count.is_none() || plan.track_count.unwrap() > 0));
        set_text_frame(&mut frames, "TRCK", &render_composite(number, total).unwrap_or_default());
    }
    if plan.disc.is_some() || plan.disc_count.is_some() {
        let (number, total) = composite_parts(&frames, "TPOS");
        let number = plan.disc.filter(|d| *d > 0).or(number);
        let total = plan
            .disc_count
            .filter(|d| *d > 0)
            .or(total.filter(|_| plan.disc_count.is_none() || plan.disc_count.unwrap() > 0));
        set_text_frame(&mut frames, "TPOS", &render_composite(number, total).unwrap_or_default());
    }

    // Lyrics: USLT carries the text; SYLT is removed so the plain edit wins.
    if let Some(lyrics) = plan.lyrics.as_ref() {
        remove_frames(&mut frames, |frame| {
            matches!(frame.id.to_ascii_uppercase().as_str(), "USLT" | "SYLT")
        });
        if !lyrics.trim().is_empty() {
            let existing = frames.iter().find(|frame| frame.id.eq_ignore_ascii_case("USLT"));
            let _ = existing; // language falls back to "eng" once removed
            frames.push(rebuild_uslt_frame(None, lyrics).unwrap());
        }
    }

    // Artwork: replace every picture frame with the new one.
    if let Some((image, mime)) = plan.artwork.as_ref() {
        remove_frames(&mut frames, |frame| {
            matches!(frame.id.to_ascii_uppercase().as_str(), "APIC" | "PIC")
        });
        frames.push(build_apic_frame(image, mime));
    }

    // Additional standard fields: text frames, TXXX descriptors, composites.
    for (key, frame_id) in ID3_FIELD_FRAMES {
        if let Some(values) = id3_field_values(plan, key) {
            set_text_frame(&mut frames, frame_id, &values);
        }
    }
    for (key, description) in ID3_FIELD_TXXX {
        if let Some(values) = id3_field_values(plan, key) {
            set_txxx_frame(&mut frames, description, &values);
        }
    }
    if let Some(values) = id3_field_values(plan, "COMMENT") {
        let existing = frames
            .iter()
            .find(|frame| frame.id.eq_ignore_ascii_case("COMM"));
        let rebuilt = rebuild_comm_frame(existing, &values.join("; "));
        if let Some(rebuilt) = rebuilt {
            remove_frames(&mut frames, |frame| frame.id.eq_ignore_ascii_case("COMM"));
            frames.push(rebuilt);
        }
    }

    apply_id3_custom_fields(&mut frames, plan);
    frames
}

/// Resolves an additional field's rendered value list (None = leave untouched;
/// empty list = clear the field).
pub(super) fn id3_field_values(plan: &EditPlan, key: &str) -> Option<Vec<String>> {
    let Some(key) = ADDITIONAL_STANDARD_FIELDS.iter().find(|(k, _)| *k == key) else {
        return None;
    };
    let key = key.0;
    if let Some(value) = plan.strings.get(key) {
        return Some(if value.is_empty() {
            Vec::new()
        } else {
            vec![value.clone()]
        });
    }
    if let Some(values) = plan.arrays.get(key) {
        return Some(values.clone());
    }
    if let Some(number) = plan_uint(plan, key) {
        return Some(if number == 0 {
            Vec::new()
        } else {
            vec![number.to_string()]
        });
    }
    if let Some(value) = plan.doubles.get(key) {
        return Some(if value.is_nan() {
            Vec::new()
        } else {
            vec![format_double(*value)]
        });
    }
    None
}

/// The additional-field storage tables (canonical first, aliases follow).
pub(super) const ID3_FIELD_FRAMES: &[(&str, &str)] = &[
    ("TITLE_SORT", "TSOT"),
    ("SUBTITLE", "TIT3"),
    ("DESCRIPTION", "TIT3"),
    ("ARTIST_SORT", "TSOP"),
    ("ARTIST_ROLE", "TMCL"),
    ("ALBUM_ARTIST_SORT", "TSO2"),
    ("COMPOSERS", "TCOM"),
    ("COMPOSER_SORT", "TSOC"),
    ("ALBUM_SORT", "TSOA"),
    ("GROUPING", "TIT1"),
    ("BPM", "TBPM"),
    ("CONDUCTOR", "TPE3"),
    ("COPYRIGHT", "TCOP"),
    ("INITIAL_KEY", "TKEY"),
    ("REMIXED_BY", "TPE4"),
    ("PUBLISHER", "TPUB"),
    ("ISRC", "TSRC"),
];

pub(super) const ID3_FIELD_TXXX: &[(&str, &str)] = &[
    ("MUSICBRAINZ_ARTIST_ID", "MusicBrainz Artist Id"),
    ("MUSICBRAINZ_RELEASE_GROUP_ID", "MusicBrainz Release Group Id"),
    ("MUSICBRAINZ_RELEASE_ID", "MusicBrainz Album Id"),
    ("MUSICBRAINZ_RELEASE_ARTIST_ID", "MusicBrainz Album Artist Id"),
    ("MUSICBRAINZ_TRACK_ID", "MusicBrainz Track Id"),
    ("MUSICBRAINZ_DISC_ID", "MusicBrainz Disc Id"),
    ("MUSICIP_ID", "MusicIp Id"),
    ("AMAZON_ID", "Amazon Id"),
    ("MUSICBRAINZ_RELEASE_STATUS", "MusicBrainz Album Status"),
    ("MUSICBRAINZ_RELEASE_TYPE", "MusicBrainz Album Type"),
    ("MUSICBRAINZ_RELEASE_COUNTRY", "MusicBrainz Album Release Country"),
    ("REPLAYGAIN_TRACK_GAIN", "REPLAYGAIN_TRACK_GAIN"),
    ("REPLAYGAIN_TRACK_PEAK", "REPLAYGAIN_TRACK_PEAK"),
    ("REPLAYGAIN_ALBUM_GAIN", "REPLAYGAIN_ALBUM_GAIN"),
    ("REPLAYGAIN_ALBUM_PEAK", "REPLAYGAIN_ALBUM_PEAK"),
];

/// Clears and rewrites the custom fields (ApplyCustomFields port for ID3v2).
/// `None` leaves every existing custom field untouched.
pub(super) fn apply_id3_custom_fields(frames: &mut Vec<Id3Frame>, plan: &EditPlan) {
    let Some(desired) = plan.custom.as_ref() else {
        return;
    };
    // Existing keys: TXXX descriptions plus non-common text frames (the C#
    // reader enumerates TagLib TextInformationFrames only, so binary frames
    // like PRIV are never treated as custom fields).
    let mut existing: Vec<String> = Vec::new();
    for frame in frames.iter() {
        if frame.id.eq_ignore_ascii_case("TXXX") {
            if let Some(description) = txxx_description(frame) {
                if !description.trim().is_empty() {
                    existing.push(description);
                }
            }
        } else if !is_common_id3_frame(&frame.id) && frame.id.starts_with('T') {
            existing.push(format!("ID3:{}", frame.id));
        }
    }

    for key in &existing {
        if desired.keys().any(|d| d.eq_ignore_ascii_case(key)) {
            continue;
        }
        if let Some(frame_id) = key.strip_prefix("ID3:") {
            set_text_frame(frames, frame_id, &[]);
        } else {
            set_txxx_frame(frames, key, &[]);
        }
    }
    for (key, value) in desired {
        let values = split_values(value);
        if let Some(frame_id) = key.strip_prefix("ID3:").or_else(|| key.strip_prefix("id3:")) {
            set_text_frame(frames, &frame_id.to_ascii_uppercase(), &values);
        } else {
            set_txxx_frame(frames, key, &values);
        }
    }
}

/// Renders a complete ID3v2.3 tag (UTF-8 encoding byte 3, per the existing
/// draft writer's convention).
pub(super) fn render_id3v2_tag(frames: &[Id3Frame]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut payload = Vec::new();
    for frame in frames {
        payload.extend_from_slice(frame.id.as_bytes());
        payload.extend_from_slice(&(frame.content.len() as u32).to_be_bytes());
        payload.extend_from_slice(&frame.flags);
        payload.extend_from_slice(&frame.content);
    }
    if payload.len() > 0x0FFF_FFFF {
        return Err("The edited ID3v2 tag is too large for this file.".into());
    }
    let mut tag = Vec::with_capacity(10 + payload.len());
    tag.extend_from_slice(b"ID3");
    tag.push(3); // v2.3
    tag.push(0);
    tag.push(0);
    tag.extend_from_slice(&synchsafe_bytes(payload.len()));
    tag.extend_from_slice(&payload);
    Ok(tag)
}

/// Applies the edit plan to an existing ID3v2 payload and renders a new tag.
/// `None` means the edit emptied the tag (the caller drops it).
pub(super) fn build_id3_tag(payload: Option<&[u8]>, plan: &EditPlan) -> Result<Option<Vec<u8>>, Box<dyn std::error::Error>> {
    let (frames, _, _) = payload.and_then(parse_id3_tag).unwrap_or_default();
    let frames = apply_id3_edits(frames, plan);
    if frames.is_empty() {
        return Ok(None);
    }
    Ok(Some(render_id3v2_tag(&frames)?))
}

