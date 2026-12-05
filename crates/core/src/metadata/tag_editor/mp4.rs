use super::*;

// ======================================================================
// MP4 writer (m4a / m4b / mp4)
// ======================================================================

pub(super) const MP4_TEXT_DATA: u32 = 1; // UTF-8 text payload
pub(super) const MP4_JPEG_DATA: u32 = 13;
pub(super) const MP4_PNG_DATA: u32 = 14;

/// (catalog key, canonical atom name, every atom name the reader maps to the
/// field — the removal list always includes the canonical name). Freeform
/// names are spelled `----:com.apple.iTunes:<KEY>`.
pub(super) const MP4_FIELD_ALIASES: &[(&str, &str, &[&str])] = &[
    ("TITLE_SORT", "----:com.apple.iTunes:TITLE_SORT", &["----:com.apple.iTunes:TITLE_SORT"]),
    ("SUBTITLE", "----:com.apple.iTunes:SUBTITLE", &["----:com.apple.iTunes:SUBTITLE"]),
    ("DESCRIPTION", "----:com.apple.iTunes:DESCRIPTION", &["----:com.apple.iTunes:DESCRIPTION"]),
    ("ARTIST_SORT", "----:com.apple.iTunes:ARTIST_SORT", &["----:com.apple.iTunes:ARTIST_SORT"]),
    ("ARTIST_ROLE", "----:com.apple.iTunes:ARTIST_ROLE", &["----:com.apple.iTunes:ARTIST_ROLE"]),
    ("ALBUM_ARTIST_SORT", "----:com.apple.iTunes:ALBUM_ARTIST_SORT", &["----:com.apple.iTunes:ALBUM_ARTIST_SORT"]),
    ("COMPOSERS", "\u{a9}wrt", &["\u{a9}wrt", "----:com.apple.iTunes:COMPOSERS"]),
    ("COMPOSER_SORT", "----:com.apple.iTunes:COMPOSER_SORT", &["----:com.apple.iTunes:COMPOSER_SORT"]),
    ("ALBUM_SORT", "----:com.apple.iTunes:ALBUM_SORT", &["----:com.apple.iTunes:ALBUM_SORT"]),
    ("COMMENT", "\u{a9}cmt", &["\u{a9}cmt", "----:com.apple.iTunes:COMMENT"]),
    (
        "TRACK_COUNT",
        "----:com.apple.iTunes:TRACK_COUNT",
        &["----:com.apple.iTunes:TRACK_COUNT", "----:com.apple.iTunes:TRACKTOTAL"],
    ),
    (
        "DISC",
        "----:com.apple.iTunes:DISC",
        &["----:com.apple.iTunes:DISC", "----:com.apple.iTunes:DISCNUMBER"],
    ),
    (
        "DISC_COUNT",
        "----:com.apple.iTunes:DISC_COUNT",
        &["----:com.apple.iTunes:DISC_COUNT", "----:com.apple.iTunes:DISCTOTAL"],
    ),
    ("GROUPING", "\u{a9}grp", &["\u{a9}grp", "----:com.apple.iTunes:GROUPING"]),
    ("BPM", "tmpo", &["tmpo", "----:com.apple.iTunes:BPM"]),
    ("CONDUCTOR", "----:com.apple.iTunes:CONDUCTOR", &["----:com.apple.iTunes:CONDUCTOR"]),
    ("COPYRIGHT", "cprt", &["cprt", "----:com.apple.iTunes:COPYRIGHT"]),
    ("MUSICBRAINZ_ARTIST_ID", "----:com.apple.iTunes:MUSICBRAINZ_ARTIST_ID", &["----:com.apple.iTunes:MUSICBRAINZ_ARTIST_ID"]),
    ("MUSICBRAINZ_RELEASE_GROUP_ID", "----:com.apple.iTunes:MUSICBRAINZ_RELEASE_GROUP_ID", &["----:com.apple.iTunes:MUSICBRAINZ_RELEASE_GROUP_ID"]),
    ("MUSICBRAINZ_RELEASE_ID", "----:com.apple.iTunes:MUSICBRAINZ_RELEASE_ID", &["----:com.apple.iTunes:MUSICBRAINZ_RELEASE_ID"]),
    ("MUSICBRAINZ_RELEASE_ARTIST_ID", "----:com.apple.iTunes:MUSICBRAINZ_RELEASE_ARTIST_ID", &["----:com.apple.iTunes:MUSICBRAINZ_RELEASE_ARTIST_ID"]),
    ("MUSICBRAINZ_TRACK_ID", "----:com.apple.iTunes:MUSICBRAINZ_TRACK_ID", &["----:com.apple.iTunes:MUSICBRAINZ_TRACK_ID"]),
    ("MUSICBRAINZ_DISC_ID", "----:com.apple.iTunes:MUSICBRAINZ_DISC_ID", &["----:com.apple.iTunes:MUSICBRAINZ_DISC_ID"]),
    ("MUSICIP_ID", "----:com.apple.iTunes:MUSICIP_ID", &["----:com.apple.iTunes:MUSICIP_ID"]),
    ("AMAZON_ID", "----:com.apple.iTunes:AMAZON_ID", &["----:com.apple.iTunes:AMAZON_ID"]),
    ("MUSICBRAINZ_RELEASE_STATUS", "----:com.apple.iTunes:MUSICBRAINZ_RELEASE_STATUS", &["----:com.apple.iTunes:MUSICBRAINZ_RELEASE_STATUS"]),
    ("MUSICBRAINZ_RELEASE_TYPE", "----:com.apple.iTunes:MUSICBRAINZ_RELEASE_TYPE", &["----:com.apple.iTunes:MUSICBRAINZ_RELEASE_TYPE"]),
    ("MUSICBRAINZ_RELEASE_COUNTRY", "----:com.apple.iTunes:MUSICBRAINZ_RELEASE_COUNTRY", &["----:com.apple.iTunes:MUSICBRAINZ_RELEASE_COUNTRY"]),
    ("DATE_TAGGED", "----:com.apple.iTunes:DATE_TAGGED", &["----:com.apple.iTunes:DATE_TAGGED"]),
    ("REPLAYGAIN_TRACK_GAIN", "----:com.apple.iTunes:REPLAYGAIN_TRACK_GAIN", &["----:com.apple.iTunes:REPLAYGAIN_TRACK_GAIN"]),
    ("REPLAYGAIN_TRACK_PEAK", "----:com.apple.iTunes:REPLAYGAIN_TRACK_PEAK", &["----:com.apple.iTunes:REPLAYGAIN_TRACK_PEAK"]),
    ("REPLAYGAIN_ALBUM_GAIN", "----:com.apple.iTunes:REPLAYGAIN_ALBUM_GAIN", &["----:com.apple.iTunes:REPLAYGAIN_ALBUM_GAIN"]),
    ("REPLAYGAIN_ALBUM_PEAK", "----:com.apple.iTunes:REPLAYGAIN_ALBUM_PEAK", &["----:com.apple.iTunes:REPLAYGAIN_ALBUM_PEAK"]),
    ("INITIAL_KEY", "----:com.apple.iTunes:INITIAL_KEY", &["----:com.apple.iTunes:INITIAL_KEY"]),
    ("REMIXED_BY", "----:com.apple.iTunes:REMIXED_BY", &["----:com.apple.iTunes:REMIXED_BY"]),
    ("PUBLISHER", "----:com.apple.iTunes:PUBLISHER", &["----:com.apple.iTunes:PUBLISHER"]),
    ("ISRC", "----:com.apple.iTunes:ISRC", &["----:com.apple.iTunes:ISRC"]),
];

/// One atom queued for writing into the rebuilt ilst.
pub(super) enum Mp4Write {
    Text { name: String, values: Vec<String> },
    Track { number: u32, total: u32 },
    Cover { image: Vec<u8>, mime: String },
}

/// Rebuilds the `moov/udta/meta/ilst` chain with size awareness: the new moov
/// is padded with a `free` atom when smaller and chunk offsets are patched
/// when the file grows. Audio atoms are copied verbatim.
pub(super) fn rewrite_mp4(data: &[u8], plan: &EditPlan) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    // The first top-level moov atom is the movie box.
    let mut moov_span: Option<(usize, usize)> = None;
    let mut top_offset = 0usize;
    while top_offset + 8 <= data.len() {
        let Some((end, name)) = mp4_atom_at(data, top_offset) else {
            break;
        };
        if &name == b"moov" {
            moov_span = Some((top_offset, end));
            break;
        }
        if end <= top_offset {
            break;
        }
        top_offset = end;
    }
    let Some((moov_start, moov_end)) = moov_span else {
        return Err("No moov atom found.".into());
    };
    let moov_children = mp4_children(&data[moov_start + 8..moov_end]);

    // udta/meta/ilst: the only atoms this edit rewrites.
    let udta_child = moov_children.iter().find(|(name, _)| name == b"udta");
    let udta_children = udta_child
        .map(|(_, payload)| mp4_children(payload))
        .unwrap_or_default();
    let meta_child = udta_children.iter().find(|(name, _)| name == b"meta");
    let meta_payload = meta_child.map(|(_, payload)| payload.as_slice()).unwrap_or(&[]);
    let (meta_prefix, meta_children): ([u8; 4], Vec<([u8; 4], Vec<u8>)>) = if meta_payload.len() >= 4 {
        (
            [meta_payload[0], meta_payload[1], meta_payload[2], meta_payload[3]],
            mp4_children(&meta_payload[4..]),
        )
    } else {
        ([0; 4], Vec::new())
    };
    let old_ilst = meta_children
        .iter()
        .find(|(name, _)| name == b"ilst")
        .map(|(_, payload)| ilst_children(payload))
        .unwrap_or_default();

    // ------------------------------------------------------------------
    // Compute the new ilst children.
    // ------------------------------------------------------------------
    let mut removal: BTreeSet<String> = BTreeSet::new();
    let mut written: Vec<Mp4Write> = Vec::new();

    if let Some(title) = plan.title.as_ref() {
        removal.insert("\u{a9}nam".to_string());
        mp4_push_text(&mut written, "\u{a9}nam", &[title.clone()]);
    }
    if let Some(artists) = plan.artists.as_ref() {
        removal.insert("\u{a9}ART".to_string());
        mp4_push_text(&mut written, "\u{a9}ART", artists);
    }
    if let Some(album) = plan.album.as_ref() {
        removal.insert("\u{a9}alb".to_string());
        mp4_push_text(&mut written, "\u{a9}alb", &[album.clone()]);
    }
    if let Some(album_artists) = plan.album_artists.as_ref() {
        removal.insert("aART".to_string());
        mp4_push_text(&mut written, "aART", album_artists);
    }
    if let Some(genres) = plan.genres.as_ref() {
        removal.insert("\u{a9}gen".to_string());
        removal.insert("gnre".to_string());
        mp4_push_text(&mut written, "\u{a9}gen", genres);
    }
    if plan.year.is_some() {
        removal.insert("\u{a9}day".to_string());
        if let Some(year) = plan.year.filter(|y| *y > 0) {
            mp4_push_text(&mut written, "\u{a9}day", &[year.to_string()]);
        }
    }
    if plan.track.is_some() || plan.track_count.is_some() {
        let (number, total) = mp4_existing_pair(&old_ilst, "trkn");
        let number = plan.track.filter(|t| *t > 0).or(number);
        let total = plan.track_count.filter(|t| *t > 0).or(total);
        removal.insert("trkn".to_string());
        if number.is_some() || total.is_some() {
            written.push(Mp4Write::Track {
                number: number.unwrap_or(0),
                total: total.unwrap_or(0),
            });
        }
    }
    if let Some(lyrics) = plan.lyrics.as_ref() {
        removal.insert("\u{a9}lyr".to_string());
        mp4_push_text(&mut written, "\u{a9}lyr", &[lyrics.trim().to_string()]);
    }
    if let Some((image, mime)) = plan.artwork.as_ref() {
        removal.insert("covr".to_string());
        written.push(Mp4Write::Cover {
            image: image.clone(),
            mime: mime.clone(),
        });
    }
    for (key, canonical, names) in MP4_FIELD_ALIASES {
        let Some(values) = additional_values(plan, key) else {
            continue;
        };
        for name in names.iter() {
            removal.insert(name.to_string());
        }
        mp4_push_text(&mut written, canonical, &values);
    }
    if let Some(custom) = plan.custom.as_ref() {
        for (key, value) in custom {
            let name = format!("----:com.apple.iTunes:{}", key);
            removal.insert(name.clone());
            mp4_push_text(&mut written, &name, &split_values(value));
        }
    }

    // Untouched children are preserved verbatim.
    let mut new_ilst_body = Vec::new();
    for (name, body) in &old_ilst {
        let removed = if name == "----" {
            mp4_freeform_key(body).is_some_and(|key| removal.contains(&key))
        } else {
            removal.contains(name)
        };
        if !removed {
            new_ilst_body.extend_from_slice(&mp4_atom(&mp4_atom_name_bytes(name), body));
        }
    }
    for item in &written {
        new_ilst_body.extend_from_slice(&render_mp4_write(item));
    }

    // ------------------------------------------------------------------
    // Rebuild meta / udta / moov.
    // ------------------------------------------------------------------
    let mut new_meta_body = Vec::new();
    new_meta_body.extend_from_slice(&meta_prefix);
    let mut has_hdlr = false;
    for (name, payload) in &meta_children {
        if name == b"ilst" {
            continue;
        }
        if name == b"hdlr" {
            has_hdlr = true;
        }
        new_meta_body.extend_from_slice(&mp4_atom(name, payload));
    }
    if !has_hdlr {
        new_meta_body.extend_from_slice(&mp4_default_hdlr());
    }
    new_meta_body.extend_from_slice(&mp4_atom(b"ilst", &new_ilst_body));
    let new_meta = mp4_atom(b"meta", &new_meta_body);

    let mut new_udta_body = Vec::new();
    for (name, payload) in &udta_children {
        if name == b"meta" {
            continue;
        }
        new_udta_body.extend_from_slice(&mp4_atom(name, payload));
    }
    new_udta_body.extend_from_slice(&new_meta);
    let new_udta = mp4_atom(b"udta", &new_udta_body);

    let mut new_moov_body = Vec::new();
    let mut wrote_udta = false;
    for (name, payload) in &moov_children {
        if name == b"udta" {
            new_moov_body.extend_from_slice(&new_udta);
            wrote_udta = true;
            continue;
        }
        new_moov_body.extend_from_slice(&mp4_atom(name, payload));
    }
    if !wrote_udta {
        new_moov_body.extend_from_slice(&new_udta);
    }
    let new_moov_atom = mp4_atom(b"moov", &new_moov_body);

    // ------------------------------------------------------------------
    // Splice into the file; pad or patch chunk offsets as needed.
    // ------------------------------------------------------------------
    let old_atom_len = moov_end - moov_start;
    let mut out = Vec::with_capacity(data.len() + new_moov_atom.len());
    out.extend_from_slice(&data[..moov_start]);
    out.extend_from_slice(&new_moov_atom);
    let mut delta: i64 = new_moov_atom.len() as i64 - old_atom_len as i64;
    if delta < 0 {
        // A `free` atom keeps the total length stable so chunk offsets stay
        // valid (minimum atom size is 8 bytes).
        let free_size = (-delta) as usize;
        let free_size = free_size.max(8);
        out.extend_from_slice(&mp4_atom(b"free", &vec![0u8; free_size - 8]));
        delta += free_size as i64;
    }
    out.extend_from_slice(&data[moov_end..]);
    if delta > 0 {
        let payload_len = new_moov_atom.len() - 8;
        let payload_start = moov_start + 8;
        patch_mp4_offsets(
            &mut out[payload_start..payload_start + payload_len],
            delta as u64,
            moov_end,
        );
    }
    Ok(out)
}

/// Returns (atom end, name) for the atom at `offset`, handling 64-bit sizes.
pub(super) fn mp4_atom_at(data: &[u8], offset: usize) -> Option<(usize, [u8; 4])> {
    if offset + 8 > data.len() {
        return None;
    }
    let mut size = u32::from_be_bytes([data[offset], data[offset + 1], data[offset + 2], data[offset + 3]]) as u64;
    let name: [u8; 4] = data[offset + 4..offset + 8].try_into().ok()?;
    let mut header = 8usize;
    if size == 1 {
        if offset + 16 > data.len() {
            return None;
        }
        size = u64::from_be_bytes([
            data[offset + 8], data[offset + 9], data[offset + 10], data[offset + 11],
            data[offset + 12], data[offset + 13], data[offset + 14], data[offset + 15],
        ]);
        header = 16;
    }
    if size < header as u64 {
        return None;
    }
    let end = (offset as u64 + size).min(data.len() as u64) as usize;
    Some((end, name))
}

/// Walks the atoms of a container payload, yielding (name, payload).
pub(super) fn mp4_children(data: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let mut children = Vec::new();
    let mut offset = 0usize;
    while offset + 8 <= data.len() {
        let Some((end, name)) = mp4_atom_at(data, offset) else {
            break;
        };
        let header = if end - offset >= 16 && u32::from_be_bytes([
            data[offset], data[offset + 1], data[offset + 2], data[offset + 3],
        ]) == 1
        {
            16
        } else {
            8
        };
        children.push((name, data[offset + header..end].to_vec()));
        if end <= offset {
            break;
        }
        offset = end;
    }
    children
}

/// Parses ilst children into (name, payload) with the © byte decoded.
pub(super) fn ilst_children(ilst: &[u8]) -> Vec<(String, Vec<u8>)> {
    mp4_children(ilst)
        .into_iter()
        .map(|(name, payload)| (decode_ilst_name(&name), payload))
        .collect()
}

/// Existing trkn/disk binary pair (number, total).
pub(super) fn mp4_existing_pair(children: &[(String, Vec<u8>)], name: &str) -> (Option<u32>, Option<u32>) {
    for (child, body) in children {
        if child != name {
            continue;
        }
        for payload in mp4_data_payloads(body) {
            if payload.len() >= 6 {
                let first = u16::from_be_bytes([payload[2], payload[3]]) as u32;
                let second = u16::from_be_bytes([payload[4], payload[5]]) as u32;
                return (Some(first), Some(second));
            }
        }
    }
    (None, None)
}

pub(super) fn mp4_push_text(written: &mut Vec<Mp4Write>, name: &str, values: &[String]) {
    if values.iter().any(|v| !v.is_empty()) {
        written.push(Mp4Write::Text {
            name: name.to_string(),
            values: values.to_vec(),
        });
    }
}

/// Renders a queued atom. Freeform names (`----:com.apple.iTunes:KEY`) become
/// mean/name/data chains, everything else a plain text child.
pub(super) fn render_mp4_write(item: &Mp4Write) -> Vec<u8> {
    match item {
        Mp4Write::Text { name, values } => {
            if let Some(key) = name.strip_prefix("----:com.apple.iTunes:") {
                let mut body = Vec::new();
                body.extend_from_slice(&mp4_mean_name_atom(b"mean", "com.apple.iTunes"));
                body.extend_from_slice(&mp4_mean_name_atom(b"name", key));
                for value in values {
                    body.extend_from_slice(&mp4_data_atom(MP4_TEXT_DATA, value.as_bytes()));
                }
                mp4_atom(b"----", &body)
            } else {
                let mut body = Vec::new();
                for value in values {
                    body.extend_from_slice(&mp4_data_atom(MP4_TEXT_DATA, value.as_bytes()));
                }
                mp4_atom(&mp4_atom_name_bytes(name), &body)
            }
        }
        Mp4Write::Track { number, total } => {
            let mut payload = vec![0u8; 8];
            payload[2] = (number >> 8) as u8;
            payload[3] = (number & 0xFF) as u8;
            payload[4] = (total >> 8) as u8;
            payload[5] = (total & 0xFF) as u8;
            mp4_atom(b"trkn", &mp4_data_atom(0, &payload))
        }
        Mp4Write::Cover { image, mime } => {
            let data_type = match mime.as_str() {
                "image/jpeg" => MP4_JPEG_DATA,
                "image/png" => MP4_PNG_DATA,
                _ => 0,
            };
            mp4_atom(b"covr", &mp4_data_atom(data_type, image))
        }
    }
}

/// ilst child atom name: ASCII with an optional leading © stored as 0xA9.
pub(super) fn mp4_atom_name_bytes(name: &str) -> Vec<u8> {
    if let Some(rest) = name.strip_prefix('\u{a9}') {
        let mut bytes = vec![0xA9u8];
        bytes.extend_from_slice(rest.as_bytes());
        bytes
    } else {
        name.as_bytes().to_vec()
    }
}

pub(super) fn mp4_atom(name: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut atom = Vec::with_capacity(payload.len() + 8);
    atom.extend_from_slice(&((payload.len() + 8) as u32).to_be_bytes());
    atom.extend_from_slice(name);
    atom.extend_from_slice(payload);
    atom
}

/// `data` sub-atom: size + 'data' + data type + locale + payload.
pub(super) fn mp4_data_atom(data_type: u32, payload: &[u8]) -> Vec<u8> {
    let mut atom = Vec::with_capacity(payload.len() + 16);
    atom.extend_from_slice(&((payload.len() + 16) as u32).to_be_bytes());
    atom.extend_from_slice(b"data");
    atom.extend_from_slice(&data_type.to_be_bytes());
    atom.extend_from_slice(&0u32.to_be_bytes()); // locale
    atom.extend_from_slice(payload);
    atom
}

/// mean/name sub-atom: size + type + 4-byte version/flags + text.
pub(super) fn mp4_mean_name_atom(kind: &[u8], text: &str) -> Vec<u8> {
    let mut payload = Vec::with_capacity(4 + text.len());
    payload.extend_from_slice(&0u32.to_be_bytes());
    payload.extend_from_slice(text.as_bytes());
    mp4_atom(kind, &payload)
}

/// iTunes metadata handler atom ('mdir'/'appl').
pub(super) fn mp4_default_hdlr() -> Vec<u8> {
    let mut payload = Vec::with_capacity(25);
    payload.extend_from_slice(&0u32.to_be_bytes()); // version/flags
    payload.extend_from_slice(&0u32.to_be_bytes()); // pre_defined
    payload.extend_from_slice(b"mdir");
    payload.extend_from_slice(b"appl");
    payload.extend_from_slice(&[0u8; 8]); // reserved
    payload.push(0); // empty name
    mp4_atom(b"hdlr", &payload)
}

/// Adds `delta` to every chunk offset (stco/co64) at or beyond `threshold`,
/// walking the container atoms of a moov payload in place.
pub(super) fn patch_mp4_offsets(payload: &mut [u8], delta: u64, threshold: usize) {
    let mut offset = 0usize;
    while offset + 8 <= payload.len() {
        let Some((end, name)) = mp4_atom_at(payload, offset) else {
            break;
        };
        if end <= offset + 8 {
            break;
        }
        let (body_start, body_end) = (offset + 8, end);
        match &name {
            b"trak" | b"mdia" | b"minf" | b"stbl" => {
                patch_mp4_offsets(&mut payload[body_start..body_end], delta, threshold);
            }
            b"stco" | b"co64" => {
                let count_start = body_start + 4;
                if count_start + 4 <= body_end {
                    let count = u32::from_be_bytes([
                        payload[count_start], payload[count_start + 1],
                        payload[count_start + 2], payload[count_start + 3],
                    ]) as usize;
                    let width = if name == *b"stco" { 4 } else { 8 };
                    let table = body_start + 8;
                    for index in 0..count {
                        let at = table + index * width;
                        if at + width > body_end {
                            break;
                        }
                        if width == 4 {
                            let value = u32::from_be_bytes([
                                payload[at], payload[at + 1], payload[at + 2], payload[at + 3],
                            ]);
                            if value as usize >= threshold {
                                let shifted = (value as u64 + delta).min(u32::MAX as u64) as u32;
                                payload[at..at + 4].copy_from_slice(&shifted.to_be_bytes());
                            }
                        } else {
                            let value = u64::from_be_bytes([
                                payload[at], payload[at + 1], payload[at + 2], payload[at + 3],
                                payload[at + 4], payload[at + 5], payload[at + 6], payload[at + 7],
                            ]);
                            if value as usize >= threshold {
                                let shifted = value + delta;
                                payload[at..at + 8].copy_from_slice(&shifted.to_be_bytes());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        offset = end;
    }
}




