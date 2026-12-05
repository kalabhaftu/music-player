use super::*;

// ======================================================================
// FLAC writer
// ======================================================================

pub(super) const FLAC_COMMENT_BLOCK: u8 = 4;
pub(super) const FLAC_PICTURE_BLOCK: u8 = 6;

/// Rebuilds the FLAC metadata blocks: the VORBIS_COMMENT and PICTURE blocks
/// are replaced, everything else is copied verbatim.
pub(super) fn rewrite_flac(data: &[u8], plan: &EditPlan) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if data.len() < 8 || &data[0..4] != b"fLaC" {
        return Err("Invalid FLAC file.".into());
    }

    struct Block {
        kind: u8,
        body: Vec<u8>,
    }
    let mut blocks: Vec<Block> = Vec::new();
    let mut comment_body: Option<Vec<u8>> = None;
    let mut has_picture = false;
    let mut offset = 4usize;
    loop {
        if offset + 4 > data.len() {
            break;
        }
        let is_last = data[offset] & 0x80 != 0;
        let kind = data[offset] & 0x7F;
        let len = ((data[offset + 1] as usize) << 16)
            | ((data[offset + 2] as usize) << 8)
            | (data[offset + 3] as usize);
        offset += 4;
        if offset + len > data.len() {
            break;
        }
        match kind {
            FLAC_COMMENT_BLOCK => comment_body = Some(data[offset..offset + len].to_vec()),
            FLAC_PICTURE_BLOCK => has_picture = true,
            _ => blocks.push(Block {
                kind,
                body: data[offset..offset + len].to_vec(),
            }),
        }
        offset += len;
        if is_last {
            break;
        }
    }
    if blocks.is_empty() || blocks[0].kind != 0 {
        return Err("Invalid FLAC metadata.".into());
    }

    // Existing comments plus their vendor string.
    let (vendor, existing) = match comment_body.as_deref() {
        Some(body) if body.len() >= 4 => {
            let vendor_len = u32::from_le_bytes([body[0], body[1], body[2], body[3]]) as usize;
            let vendor = body[4..(4 + vendor_len).min(body.len())].to_vec();
            (vendor, parse_vorbis_comments(body))
        }
        _ => (Vec::new(), Vec::new()),
    };

    let entries = apply_flac_comments(existing, plan);
    let comment_block = render_vorbis_comment_block(&vendor, &entries);
    let picture_block = plan.artwork.as_ref().map(|(image, mime)| build_flac_picture_body(image, mime));

    if entries.is_empty() && picture_block.is_none() && comment_body.is_none() && !has_picture {
        // No comment block existed and nothing to write.
        return Ok(data.to_vec());
    }

    let mut out = Vec::with_capacity(data.len() + comment_block.len());
    out.extend_from_slice(b"fLaC");
    let total = blocks.len() + 1 + usize::from(picture_block.is_some());
    let mut index = 0usize;
    for block in &blocks {
        index += 1;
        push_flac_block(&mut out, block.kind, &block.body, index == total);
    }
    index += 1;
    push_flac_block(&mut out, FLAC_COMMENT_BLOCK, &comment_block, index == total);
    if let Some(picture) = picture_block.as_ref() {
        push_flac_block(&mut out, FLAC_PICTURE_BLOCK, picture, index == total);
    }
    Ok(out)
}

/// Writes one FLAC metadata block header + body (`is_last` sets the header flag).
pub(super) fn push_flac_block(out: &mut Vec<u8>, kind: u8, body: &[u8], is_last: bool) {
    out.push(if is_last { kind | 0x80 } else { kind });
    out.extend_from_slice(&(body.len() as u32).to_be_bytes()[1..4]);
    out.extend_from_slice(body);
}

/// Removes every comment whose key matches any of the listed keys.
pub(super) fn vorbis_remove(entries: &mut Vec<(String, Vec<String>)>, keys: &[&str]) {
    entries.retain(|(key, _)| !keys.iter().any(|k| key.eq_ignore_ascii_case(k)));
}

pub(super) fn vorbis_push(entries: &mut Vec<(String, Vec<String>)>, key: &str, values: &[String]) {
    if values.is_empty() {
        return;
    }
    entries.push((key.to_string(), values.to_vec()));
}

/// Applies the edit plan to a merged comment list: canonical keys are written,
/// alias keys cleared, untouched comments preserved.
pub(super) fn apply_flac_comments(
    mut entries: Vec<(String, Vec<String>)>,
    plan: &EditPlan,
) -> Vec<(String, Vec<String>)> {
    if let Some(title) = plan.title.as_ref() {
        vorbis_remove(&mut entries, &["TITLE"]);
        vorbis_push(&mut entries, "TITLE", std::slice::from_ref(title));
    }
    if let Some(artists) = plan.artists.as_ref() {
        vorbis_remove(&mut entries, &["ARTIST"]);
        vorbis_push(&mut entries, "ARTIST", artists);
    }
    if let Some(album) = plan.album.as_ref() {
        vorbis_remove(&mut entries, &["ALBUM"]);
        vorbis_push(&mut entries, "ALBUM", std::slice::from_ref(album));
    }
    if let Some(album_artists) = plan.album_artists.as_ref() {
        vorbis_remove(&mut entries, &["ALBUMARTIST", "ALBUM ARTIST"]);
        vorbis_push(&mut entries, "ALBUMARTIST", album_artists);
    }
    if let Some(genres) = plan.genres.as_ref() {
        vorbis_remove(&mut entries, &["GENRE"]);
        vorbis_push(&mut entries, "GENRE", genres);
    }
    if plan.year.is_some() {
        vorbis_remove(&mut entries, &["DATE", "YEAR"]);
        if let Some(year) = plan.year.filter(|y| *y > 0) {
            vorbis_push(&mut entries, "DATE", &[year.to_string()]);
        }
    }
    if plan.track.is_some() {
        vorbis_remove(&mut entries, &["TRACKNUMBER", "TRACK"]);
        if let Some(track) = plan.track.filter(|t| *t > 0) {
            vorbis_push(&mut entries, "TRACKNUMBER", &[track.to_string()]);
        }
    }
    if let Some(lyrics) = plan.lyrics.as_ref() {
        vorbis_remove(&mut entries, &["LYRICS"]);
        let trimmed = lyrics.trim().to_string();
        if !trimmed.is_empty() {
            vorbis_push(&mut entries, "LYRICS", &[trimmed]);
        }
    }

    // Additional fields: clear aliases, write the canonical key.
    for (key, canonical, names) in XIPH_ADDITIONAL_ALIASES {
        if let Some(values) = xiph_field_values(plan, key) {
            vorbis_remove(&mut entries, names);
            vorbis_push(&mut entries, canonical, &values);
        }
    }

    // Custom fields: reconcile against the existing non-common keys; a None
    // plan leaves them untouched.
    let Some(desired) = plan.custom.as_ref() else {
        return entries;
    };
    let existing_keys: Vec<String> = entries
        .iter()
        .map(|(key, _)| key.clone())
        .filter(|key| !is_common_field(key))
        .collect();
    for key in &existing_keys {
        if desired.keys().any(|d| d.eq_ignore_ascii_case(key)) {
            continue;
        }
        vorbis_remove(&mut entries, &[key.as_str()]);
    }
    for (key, value) in desired {
        let values = split_values(value);
        vorbis_remove(&mut entries, &[key]);
        vorbis_push(&mut entries, key, &values);
    }
    entries
}

/// Resolves an additional field's rendered value list (None = untouched;
/// empty list = clear).
pub(super) fn xiph_field_values(plan: &EditPlan, key: &str) -> Option<Vec<String>> {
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

pub(super) fn format_double(value: f64) -> String {
    format!("{}", value)
}

pub(super) fn plan_uint(plan: &EditPlan, key: &str) -> Option<u32> {
    match key {
        "TRACK_COUNT" => plan.track_count,
        "DISC" => plan.disc,
        "DISC_COUNT" => plan.disc_count,
        "BPM" => plan.bpm,
        _ => None,
    }
}

/// (catalog key, canonical Xiph name, every name the reader maps to the
/// field — the removal list always includes the canonical name). Canonical
/// names follow the reader's first-lookup order.
pub(super) const XIPH_ADDITIONAL_ALIASES: &[(&str, &str, &[&str])] = &[
    ("TITLE_SORT", "TITLESORT", &["TITLESORT", "TITLE_SORT", "SORTNAME"]),
    ("SUBTITLE", "SUBTITLE", &["SUBTITLE"]),
    ("DESCRIPTION", "DESCRIPTION", &["DESCRIPTION"]),
    ("ARTIST_SORT", "ARTISTSORT", &["ARTISTSORT", "ARTIST_SORT", "SORTARTIST"]),
    ("ARTIST_ROLE", "ARTIST_ROLE", &["ARTIST_ROLE", "PERFORMER_ROLE"]),
    ("ALBUM_ARTIST_SORT", "ALBUMARTISTSORT", &["ALBUMARTISTSORT", "ALBUM_ARTIST_SORT"]),
    ("COMPOSERS", "COMPOSER", &["COMPOSER", "COMPOSERS"]),
    ("COMPOSER_SORT", "COMPOSERSORT", &["COMPOSERSORT", "COMPOSER_SORT"]),
    ("ALBUM_SORT", "ALBUMSORT", &["ALBUMSORT", "ALBUM_SORT", "SORTALBUM"]),
    ("COMMENT", "COMMENT", &["COMMENT"]),
    ("TRACK_COUNT", "TRACKTOTAL", &["TRACKTOTAL", "TRACKCOUNT", "TOTALTRACKS"]),
    ("DISC", "DISCNUMBER", &["DISCNUMBER", "DISC"]),
    ("DISC_COUNT", "DISCTOTAL", &["DISCTOTAL", "DISCCOUNT", "TOTALDISCS"]),
    ("GROUPING", "GROUPING", &["GROUPING", "CONTENTGROUP"]),
    ("BPM", "BPM", &["BPM", "BEATSPERMINUTE"]),
    ("CONDUCTOR", "CONDUCTOR", &["CONDUCTOR"]),
    ("COPYRIGHT", "COPYRIGHT", &["COPYRIGHT"]),
    ("MUSICBRAINZ_ARTIST_ID", "MUSICBRAINZ_ARTIST_ID", &["MUSICBRAINZ_ARTIST_ID"]),
    ("MUSICBRAINZ_RELEASE_GROUP_ID", "MUSICBRAINZ_RELEASE_GROUP_ID", &["MUSICBRAINZ_RELEASE_GROUP_ID"]),
    (
        "MUSICBRAINZ_RELEASE_ID",
        "MUSICBRAINZ_RELEASE_ID",
        &["MUSICBRAINZ_RELEASE_ID", "MUSICBRAINZ_ALBUM_ID"],
    ),
    (
        "MUSICBRAINZ_RELEASE_ARTIST_ID",
        "MUSICBRAINZ_RELEASE_ARTIST_ID",
        &["MUSICBRAINZ_RELEASE_ARTIST_ID", "MUSICBRAINZ_ALBUM_ARTIST_ID"],
    ),
    ("MUSICBRAINZ_TRACK_ID", "MUSICBRAINZ_TRACK_ID", &["MUSICBRAINZ_TRACK_ID"]),
    ("MUSICBRAINZ_DISC_ID", "MUSICBRAINZ_DISC_ID", &["MUSICBRAINZ_DISC_ID"]),
    ("MUSICIP_ID", "MUSICIP_ID", &["MUSICIP_ID"]),
    ("AMAZON_ID", "AMAZON_ID", &["AMAZON_ID"]),
    (
        "MUSICBRAINZ_RELEASE_STATUS",
        "MUSICBRAINZ_RELEASE_STATUS",
        &["MUSICBRAINZ_RELEASE_STATUS", "MUSICBRAINZ_ALBUM_STATUS"],
    ),
    (
        "MUSICBRAINZ_RELEASE_TYPE",
        "MUSICBRAINZ_RELEASE_TYPE",
        &["MUSICBRAINZ_RELEASE_TYPE", "MUSICBRAINZ_ALBUM_TYPE"],
    ),
    (
        "MUSICBRAINZ_RELEASE_COUNTRY",
        "MUSICBRAINZ_RELEASE_COUNTRY",
        &["MUSICBRAINZ_RELEASE_COUNTRY", "MUSICBRAINZ_ALBUM_RELEASE_COUNTRY"],
    ),
    ("DATE_TAGGED", "DATE_TAGGED", &["DATE_TAGGED"]),
    ("REPLAYGAIN_TRACK_GAIN", "REPLAYGAIN_TRACK_GAIN", &["REPLAYGAIN_TRACK_GAIN"]),
    ("REPLAYGAIN_TRACK_PEAK", "REPLAYGAIN_TRACK_PEAK", &["REPLAYGAIN_TRACK_PEAK"]),
    ("REPLAYGAIN_ALBUM_GAIN", "REPLAYGAIN_ALBUM_GAIN", &["REPLAYGAIN_ALBUM_GAIN"]),
    ("REPLAYGAIN_ALBUM_PEAK", "REPLAYGAIN_ALBUM_PEAK", &["REPLAYGAIN_ALBUM_PEAK"]),
    ("INITIAL_KEY", "INITIAL_KEY", &["INITIAL_KEY", "KEY"]),
    ("REMIXED_BY", "REMIXED_BY", &["REMIXED_BY"]),
    ("PUBLISHER", "PUBLISHER", &["PUBLISHER"]),
    ("ISRC", "ISRC", &["ISRC"]),
];

/// Renders a VORBIS_COMMENT block body: one `KEY=value` comment per value.
pub(super) fn render_vorbis_comment_block(vendor: &[u8], entries: &[(String, Vec<String>)]) -> Vec<u8> {
    let count: usize = entries.iter().map(|(_, values)| values.len().max(1)).sum();
    let mut body = Vec::new();
    body.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    body.extend_from_slice(vendor);
    body.extend_from_slice(&(count as u32).to_le_bytes());
    for (key, values) in entries {
        for value in if values.is_empty() { vec![String::new()] } else { values.clone() } {
            let mut line = key.as_bytes().to_vec();
            line.push(b'=');
            line.extend_from_slice(value.as_bytes());
            body.extend_from_slice(&(line.len() as u32).to_le_bytes());
            body.extend_from_slice(&line);
        }
    }
    body
}

/// Builds a FLAC PICTURE block body (raw binary per the metadata spec).
pub(super) fn build_flac_picture_body(image: &[u8], mime: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(image.len() + 64);
    body.extend_from_slice(&3u32.to_be_bytes()); // front cover
    body.extend_from_slice(&(mime.len() as u32).to_be_bytes());
    body.extend_from_slice(mime.as_bytes());
    body.extend_from_slice(&0u32.to_be_bytes()); // empty description
    for _ in 0..4 {
        body.extend_from_slice(&0u32.to_be_bytes()); // width/height/depth/colors
    }
    body.extend_from_slice(&(image.len() as u32).to_be_bytes());
    body.extend_from_slice(image);
    body
}

