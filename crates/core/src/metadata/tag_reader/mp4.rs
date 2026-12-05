use super::*;

// ======================================================================
// MP4 / M4A
// ======================================================================

pub(super) fn read_mp4_file(path: &Path, sink: ArtSink<'_>) -> Option<ExtractedTags> {
    let data = std::fs::read(path).ok()?;
    let (tags, quality) = parse_mp4_file(&data, sink)?;
    Some(ExtractedTags {
        duration_ms: quality.duration_ms,
        ..tags
    })
}

pub(super) fn parse_mp4_file(data: &[u8], sink: ArtSink<'_>) -> Option<(ExtractedTags, Quality)> {
    let moov = find_atom_payload(data, b"moov", 0)?;
    let mut tags = ExtractedTags::default();
    let mut quality = Quality {
        container: "taglib/mp4",
        ..Default::default()
    };

    // mvhd → duration (payload includes the version byte).
    if let Some(mvhd) = find_atom_payload(moov, b"mvhd", 0) {
        if mvhd.len() >= 24 {
            let version = mvhd[0];
            let (timescale, duration): (u64, u64) = if version == 1 {
                if mvhd.len() >= 32 {
                    (
                        u32::from_be_bytes([mvhd[20], mvhd[21], mvhd[22], mvhd[23]]) as u64,
                        u64::from_be_bytes([
                            mvhd[24], mvhd[25], mvhd[26], mvhd[27], mvhd[28], mvhd[29], mvhd[30],
                            mvhd[31],
                        ]),
                    )
                } else {
                    (0, 0)
                }
            } else if mvhd.len() >= 20 {
                (
                    u32::from_be_bytes([mvhd[12], mvhd[13], mvhd[14], mvhd[15]]) as u64,
                    u32::from_be_bytes([mvhd[16], mvhd[17], mvhd[18], mvhd[19]]) as u64,
                )
            } else {
                (0, 0)
            };
            if timescale > 0 {
                quality.duration_ms = duration * 1000 / timescale;
            }
        }
    }

    // stsd/mp4a → sample rate & bits
    if let Some((sample_rate, bits)) = mp4_audio_format(moov) {
        quality.sample_rate_hz = sample_rate;
        quality.bits_per_sample = bits;
    }

    // udta/meta/ilst → tags
    if let Some(udta) = find_atom_payload(moov, b"udta", 0) {
        if let Some(meta) = find_atom_payload(udta, b"meta", 4) {
            if let Some(ilst) = find_atom_payload(meta, b"ilst", 0) {
                apply_mp4_ilst(ilst, sink, &mut tags);
            }
        }
    }
    let size = data.len() as u64;
    quality.bitrate_kbps = bitrate_from_size(size, quality.duration_ms);
    Some((tags, quality))
}

pub(super) fn apply_mp4_ilst(ilst: &[u8], sink: ArtSink<'_>, tags: &mut ExtractedTags) {
    let mut text_values: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut cover: Option<Vec<u8>> = None;
    let mut track_pair: (u32, u32) = (0, 0);
    let mut disc_pair: (u32, u32) = (0, 0);
    let mut offset = 0usize;
    while offset + 8 <= ilst.len() {
        let size = u32::from_be_bytes([
            ilst[offset],
            ilst[offset + 1],
            ilst[offset + 2],
            ilst[offset + 3],
        ]) as usize;
        if size < 8 || offset + size > ilst.len() {
            break;
        }
        let name = decode_ilst_name(&ilst[offset + 4..offset + 8]);
        let body = &ilst[offset + 8..offset + size];
        offset += size;

        match name.as_str() {
            "trkn" | "disk" => {
                for payload in mp4_data_payloads(body) {
                    if payload.len() >= 6 {
                        let first = u16::from_be_bytes([payload[2], payload[3]]) as u32;
                        let second = u16::from_be_bytes([payload[4], payload[5]]) as u32;
                        if name == "trkn" {
                            track_pair = (first, second);
                        } else {
                            disc_pair = (first, second);
                        }
                    }
                }
            }
            "covr" => {
                if cover.is_none() {
                    cover = mp4_data_payloads(body).first().cloned();
                }
            }
            "----" => {
                // Freeform: mean + name atoms describe the full key.
                if let Some(key) = mp4_freeform_key(body) {
                    for payload in mp4_data_payloads(body) {
                        if let Ok(text) = String::from_utf8(payload.clone()) {
                            text_values.entry(key.clone()).or_default().push(text);
                        }
                    }
                }
            }
            _ => {
                for payload in mp4_data_payloads(body) {
                    if let Ok(text) = String::from_utf8(payload.clone()) {
                        let text = text.trim().to_string();
                        if !text.is_empty() {
                            text_values.entry(name.clone()).or_default().push(text);
                        }
                    }
                }
            }
        }
    }

    let lookup = |keys: &[&str]| -> Vec<String> {
        keys.iter()
            .filter_map(|k| text_values.get(*k).cloned())
            .flat_map(|v| v.into_iter())
            .collect()
    };
    tags.title = first_value(&lookup(&["\u{a9}nam"]));
    tags.artist = join_values(&lookup(&["\u{a9}ART"]));
    tags.album = first_value(&lookup(&["\u{a9}alb"]));
    tags.album_artist = join_values(&lookup(&["aART"]));
    tags.genre = join_values(&lookup(&["\u{a9}gen", "gnre"])).or_else(|| {
        // gnre is a numeric ID3 genre index.
        lookup(&["gnre"]).first().and_then(|v| {
            v.parse::<u32>().ok().and_then(|index| {
                ID3V1_GENRES
                    .get(index.saturating_sub(1) as usize)
                    .map(|g| g.to_string())
            })
        })
    });
    tags.year = lookup(&["\u{a9}day"])
        .first()
        .and_then(|y| y.chars().take(4).collect::<String>().parse().ok())
        .unwrap_or(0);
    tags.track_number = track_pair.0;
    tags.has_lyrics = lookup(&["\u{a9}lyr"]).join("").trim().is_empty() == false
        && has_usable_lyrics(&lookup(&["\u{a9}lyr"]).join(""));
    if let Some(pic) = cover {
        tags.artwork_path = sink.save(&pic);
    }
    let _ = disc_pair;
}

/// Decodes a 4-byte ilst child atom name: ASCII plus the 0xA9 copyright
/// prefix byte (Latin-1 `©`), as QuickTime stores them.
pub(crate) fn decode_ilst_name(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| {
            if b < 0x80 {
                b as char
            } else {
                char::from_u32(b as u32).unwrap_or('\u{FFFD}')
            }
        })
        .collect()
}

/// Returns the payloads of every `data` sub-atom in an ilst child body.
pub(crate) fn mp4_data_payloads(body: &[u8]) -> Vec<Vec<u8>> {
    let mut payloads = Vec::new();
    let mut offset = 0usize;
    while offset + 8 <= body.len() {
        let size = u32::from_be_bytes([
            body[offset],
            body[offset + 1],
            body[offset + 2],
            body[offset + 3],
        ]) as usize;
        if size < 8 || offset + size > body.len() {
            break;
        }
        if &body[offset + 4..offset + 8] == b"data" && size >= 16 {
            payloads.push(body[offset + 16..offset + size].to_vec());
        }
        offset += size;
    }
    payloads
}

/// `----` freeform key: "----:mean:name".
pub(crate) fn mp4_freeform_key(body: &[u8]) -> Option<String> {
    let mean = find_atom_payload(body, b"mean", 4)?;
    let name = find_atom_payload(body, b"name", 4)?;
    let mean_text = String::from_utf8_lossy(mean);
    let name_text = String::from_utf8_lossy(name);
    Some(format!(
        "----:{}:{}",
        mean_text.trim_end_matches('\0'),
        name_text.trim_end_matches('\0')
    ))
}

/// Finds a top-level atom's payload by scanning sibling atoms (skips mdat).
pub(super) fn find_atom_payload<'a>(data: &'a [u8], name: &[u8; 4], skip: usize) -> Option<&'a [u8]> {
    let mut offset = 0usize;
    while offset + 8 <= data.len() {
        let mut size = u32::from_be_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]) as u64;
        let atom_name = &data[offset + 4..offset + 8];
        if size == 1 {
            // 64-bit extended size.
            if offset + 16 > data.len() {
                return None;
            }
            size = u64::from_be_bytes([
                data[offset + 8],
                data[offset + 9],
                data[offset + 10],
                data[offset + 11],
                data[offset + 12],
                data[offset + 13],
                data[offset + 14],
                data[offset + 15],
            ]);
        }
        if size < 8 {
            return None;
        }
        let end = (offset as u64 + size).min(data.len() as u64) as usize;
        if atom_name == name {
            let start = offset + 8 + skip;
            if start <= end {
                return Some(&data[start..end]);
            }
            return None;
        }
        offset += size as usize;
    }
    None
}

pub(super) fn mp4_audio_format(moov: &[u8]) -> Option<(u32, u32)> {
    let mut trak = moov;
    loop {
        let (payload, consumed) = first_atom(trak)?;
        if consumed == 0 {
            break;
        }
        if let Some(found) = mp4_audio_format_in_trak(payload) {
            return Some(found);
        }
        trak = &trak[consumed..];
    }
    None
}

/// Walks the immediate children of a container atom yielding payloads.
pub(super) fn first_atom(data: &[u8]) -> Option<(&[u8], usize)> {
    if data.len() < 8 {
        return None;
    }
    let mut size = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as u64;
    if size == 1 {
        if data.len() < 16 {
            return None;
        }
        size = u64::from_be_bytes([
            data[8], data[9], data[10], data[11], data[12], data[13], data[14], data[15],
        ]);
    }
    if size < 8 {
        return None;
    }
    let end = (size as usize).min(data.len());
    Some((&data[8..end], end))
}

pub(super) fn mp4_audio_format_in_trak(trak: &[u8]) -> Option<(u32, u32)> {
    let mdia = find_atom_payload(trak, b"mdia", 0)?;
    let minf = find_atom_payload(mdia, b"minf", 0)?;
    let stbl = find_atom_payload(minf, b"stbl", 0)?;
    // stsd body: 4-byte version/flags + 4-byte entry count, then sample entries.
    let stsd = find_atom_payload(stbl, b"stsd", 8)?;
    // First sample entry atom (typically mp4a); payload = reserved(6) + ref(2)
    // + version(2) + revision(2) + vendor(4) + channels(2) + sample size(2)
    // + compression(2) + packet size(2) + sample rate (16.16 fixed).
    let (entry, _) = first_atom(stsd)?;
    if entry.len() >= 28 {
        let sample_rate = u16::from_be_bytes([entry[24], entry[25]]) as u32;
        let bits = u16::from_be_bytes([entry[18], entry[19]]) as u32;
        return Some((sample_rate, bits));
    }
    None
}

pub(super) fn mp4_quality(path: &Path, _size: u64) -> Quality {
    let data = std::fs::read(path).unwrap_or_default();
    parse_mp4_file(&data, ArtSink::Global)
        .map(|(_, quality)| quality)
        .unwrap_or_default()
}

