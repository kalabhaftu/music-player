use super::*;

// ======================================================================
// WAV (RIFF)
// ======================================================================

pub(super) fn read_wav_file(path: &Path, sink: ArtSink<'_>) -> Option<ExtractedTags> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return None;
    }
    let mut tags = ExtractedTags::default();
    let mut info = wav_quality_from(&data);
    let mut id3: Option<Id3View> = None;
    let mut info_tags: BTreeMap<String, String> = BTreeMap::new();

    let mut offset = 12usize;
    while offset + 8 <= data.len() {
        let chunk_id = &data[offset..offset + 4];
        let size = u32::from_le_bytes([
            data[offset + 4],
            data[offset + 5],
            data[offset + 6],
            data[offset + 7],
        ]) as usize;
        if offset + 8 + size > data.len() {
            break;
        }
        let body = &data[offset + 8..offset + 8 + size];
        match chunk_id {
            b"fmt " => info = wav_quality_from(&data),
            b"ID3 " | b"id3 " => {
                if let Some((view, _)) = scan_id3v2(body) {
                    id3 = Some(view);
                }
            }
            b"LIST" => {
                if body.len() >= 4 && &body[0..4] == b"INFO" {
                    read_riff_info(&body[4..], &mut info_tags);
                }
            }
            _ => {}
        }
        offset += 8 + size + (size & 1); // chunks are word-aligned
    }

    let lookup_info = |keys: &[&str]| -> Option<String> {
        keys.iter()
            .filter_map(|k| info_tags.get(*k).cloned())
            .find(|v| !v.trim().is_empty())
    };
    tags.title = lookup_info(&["INAM"]);
    tags.artist = lookup_info(&["IART"]);
    tags.album = lookup_info(&["IPRD"]);
    tags.genre = lookup_info(&["IGNR"]);
    tags.year = lookup_info(&["ICRD"])
        .and_then(|y| y.chars().take(4).collect::<String>().parse().ok())
        .unwrap_or(0);
    tags.track_number = lookup_info(&["ITRK"])
        .and_then(|t| t.trim().split('/').next().map(|n| n.trim().to_string()))
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);

    if let Some(view) = id3.as_ref() {
        let from_id3 = tags_from_id3(view);
        tags.title = tags.title.or(from_id3.title);
        tags.artist = tags.artist.or(from_id3.artist);
        tags.album = tags.album.or(from_id3.album);
        tags.album_artist = tags.album_artist.or(from_id3.album_artist);
        tags.genre = tags.genre.or(from_id3.genre);
        if tags.year == 0 {
            tags.year = from_id3.year;
        }
        if tags.track_number == 0 {
            tags.track_number = from_id3.track_number;
        }
        tags.has_lyrics = tags.has_lyrics || from_id3.has_lyrics;
        if let Some(pic) = view.pictures.first() {
            tags.artwork_path = sink.save(pic);
        }
    }
    tags.duration_ms = info.duration_ms;
    Some(tags)
}

pub(super) fn read_riff_info(data: &[u8], out: &mut BTreeMap<String, String>) {
    let mut offset = 0usize;
    while offset + 8 <= data.len() {
        let id = String::from_utf8_lossy(&data[offset..offset + 4]).to_string();
        let size = u32::from_le_bytes([
            data[offset + 4],
            data[offset + 5],
            data[offset + 6],
            data[offset + 7],
        ]) as usize;
        if offset + 8 + size > data.len() {
            break;
        }
        let value = String::from_utf8_lossy(&data[offset + 8..offset + 8 + size])
            .trim_end_matches('\0')
            .trim()
            .to_string();
        if !value.is_empty() {
            out.insert(id, value);
        }
        offset += 8 + size + (size & 1);
    }
}

pub(super) fn wav_quality_from(data: &[u8]) -> Quality {
    let mut quality = Quality {
        container: "taglib/wav",
        ..Default::default()
    };
    let mut offset = 12usize;
    while offset + 8 <= data.len() {
        let chunk_id = &data[offset..offset + 4];
        let size = u32::from_le_bytes([
            data[offset + 4],
            data[offset + 5],
            data[offset + 6],
            data[offset + 7],
        ]) as usize;
        if offset + 8 + size > data.len() {
            break;
        }
        if chunk_id == b"fmt " && size >= 16 {
            let body = &data[offset + 8..offset + 8 + size];
            let sample_rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            let byte_rate = u32::from_le_bytes([body[8], body[9], body[10], body[11]]);
            let bits = u16::from_le_bytes([body[14], body[15]]) as u32;
            quality.sample_rate_hz = sample_rate;
            quality.bits_per_sample = bits;
            quality.bitrate_kbps = byte_rate * 8 / 1000;
        }
        if chunk_id == b"data" {
            let byte_rate = quality.bitrate_kbps as u64 * 1000 / 8;
            if byte_rate > 0 {
                quality.duration_ms = size as u64 * 1000 / byte_rate;
            }
        }
        offset += 8 + size + (size & 1);
    }
    quality
}

pub(super) fn wav_quality(path: &Path) -> Quality {
    let data = std::fs::read(path).unwrap_or_default();
    if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WAVE" {
        wav_quality_from(&data)
    } else {
        Quality::default()
    }
}

// ======================================================================
// ASF / WMA
// ======================================================================

pub(super) const ASF_HEADER_GUID: [u8; 16] = [
    0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C,
];
pub(super) const ASF_FILE_PROPERTIES_GUID: [u8; 16] = [
    0xA1, 0xDC, 0xAB, 0x8C, 0x47, 0xA9, 0xCF, 0x11, 0x8E, 0xE4, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65,
];
pub(super) const ASF_CONTENT_DESCRIPTION_GUID: [u8; 16] = [
    0x33, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C,
];
pub(super) const ASF_EXTENDED_CONTENT_GUID: [u8; 16] = [
    0x40, 0xA4, 0xD0, 0xD2, 0x07, 0xE3, 0xD2, 0x11, 0x97, 0xF0, 0x00, 0xA0, 0xC9, 0x5E, 0xA8, 0x50,
];
pub(super) const ASF_STREAM_PROPERTIES_GUID: [u8; 16] = [
    0x91, 0x07, 0xDC, 0xB7, 0xB7, 0xA9, 0xCF, 0x11, 0x8E, 0xE6, 0x00, 0xC0, 0x0C, 0x20, 0x53, 0x65,
];

#[derive(Debug, Default)]
pub(super) struct AsfView {
    pub(super) title: Option<String>,
    pub(super) author: Option<String>,
    pub(super) copyright: Option<String>,
    pub(super) description: Option<String>,
    pub(super) rating: Option<String>,
    pub(super) extended: Vec<(String, String)>, // unicode descriptors
}

pub(super) fn read_asf_file(path: &Path, _sink: ArtSink<'_>) -> Option<ExtractedTags> {
    let data = std::fs::read(path).ok()?;
    let (view, quality) = parse_asf(&data)?;
    let lyrics = asf_lookup(&view, "WM/Lyrics").filter(|l| has_usable_lyrics(l));
    let tags = ExtractedTags {
        title: view.title.clone(),
        artist: view.author.clone(),
        album: asf_lookup(&view, "WM/AlbumTitle"),
        album_artist: asf_lookup(&view, "WM/AlbumArtist")
            .or_else(|| asf_lookup(&view, "WM/AlbumArtistSort")),
        genre: asf_lookup(&view, "WM/Genre").or_else(|| asf_lookup(&view, "WM/GenreID")),
        year: asf_lookup(&view, "WM/Year")
            .and_then(|y| y.chars().take(4).collect::<String>().parse().ok())
            .unwrap_or(0),
        track_number: asf_lookup(&view, "WM/TrackNumber")
            .and_then(|t| t.trim().split('/').next().map(|n| n.trim().to_string()))
            .and_then(|n| n.parse().ok())
            .unwrap_or(0),
        duration_ms: quality.duration_ms,
        artwork_path: None,
        has_lyrics: lyrics.is_some(),
        lyrics,
    };
    Some(tags)
}

pub(super) fn asf_lookup(view: &AsfView, name: &str) -> Option<String> {
    view.extended
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
        .filter(|value| !value.trim().is_empty())
}

pub(super) fn parse_asf(data: &[u8]) -> Option<(AsfView, Quality)> {
    if data.len() < 30 || data[0..16] != ASF_HEADER_GUID {
        return None;
    }
    let header_size = u64::from_le_bytes([
        data[16], data[17], data[18], data[19], data[20], data[21], data[22], data[23],
    ]);
    let end = (header_size as usize).min(data.len());
    let mut view = AsfView::default();
    let mut quality = Quality {
        container: "taglib/asf",
        ..Default::default()
    };
    let mut offset = 30usize;
    while offset + 24 <= end {
        let guid = &data[offset..offset + 16];
        let size = u64::from_le_bytes([
            data[offset + 16],
            data[offset + 17],
            data[offset + 18],
            data[offset + 19],
            data[offset + 20],
            data[offset + 21],
            data[offset + 22],
            data[offset + 23],
        ]);
        if size < 24 || offset + size as usize > end {
            break;
        }
        let body = &data[offset + 24..offset + size as usize];
        if guid == ASF_FILE_PROPERTIES_GUID && body.len() >= 48 {
            let play_duration = u64::from_le_bytes([
                body[40], body[41], body[42], body[43], body[44], body[45], body[46], body[47],
            ]);
            quality.duration_ms = play_duration / 10_000;
        } else if guid == ASF_CONTENT_DESCRIPTION_GUID && body.len() >= 10 {
            let lens: Vec<usize> = (0..5)
                .map(|i| u16::from_le_bytes([body[i * 2], body[i * 2 + 1]]) as usize)
                .collect();
            let mut cursor = 10usize;
            let mut texts: Vec<String> = Vec::new();
            for len in &lens {
                if cursor + len <= body.len() {
                    texts.push(decode_utf16le_string(&body[cursor..cursor + len]));
                }
                cursor += len;
            }
            view.title = non_empty(&texts.get(0).cloned().unwrap_or_default());
            view.author = non_empty(&texts.get(1).cloned().unwrap_or_default());
            view.copyright = non_empty(&texts.get(2).cloned().unwrap_or_default());
            view.description = non_empty(&texts.get(3).cloned().unwrap_or_default());
            view.rating = non_empty(&texts.get(4).cloned().unwrap_or_default());
        } else if guid == ASF_EXTENDED_CONTENT_GUID && body.len() >= 2 {
            let count = u16::from_le_bytes([body[0], body[1]]) as usize;
            let mut cursor = 2usize;
            for _ in 0..count {
                if cursor + 4 > body.len() {
                    break;
                }
                let name_len = u16::from_le_bytes([body[cursor], body[cursor + 1]]) as usize;
                cursor += 2;
                if cursor + name_len > body.len() {
                    break;
                }
                let name = decode_utf16le_string(&body[cursor..cursor + name_len]);
                cursor += name_len;
                if cursor + 4 > body.len() {
                    break;
                }
                let value_type = u16::from_le_bytes([body[cursor], body[cursor + 1]]);
                let value_len = u16::from_le_bytes([body[cursor + 2], body[cursor + 3]]) as usize;
                cursor += 4;
                if cursor + value_len > body.len() {
                    break;
                }
                let value_bytes = &body[cursor..cursor + value_len];
                cursor += value_len;
                if value_type == 0 {
                    view.extended
                        .push((name, decode_utf16le_string(value_bytes)));
                }
            }
        } else if guid == ASF_STREAM_PROPERTIES_GUID && body.len() >= 68 {
            let stream_type = &body[0..16];
            // Audio stream type GUID: 00000001-0000-0010-8000-00AA00389B71.
            if stream_type
                == [
                    0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00,
                    0x38, 0x9B, 0x71,
                ]
            {
                let channels = u16::from_le_bytes([body[54], body[55]]) as u32;
                let sample_rate = u32::from_le_bytes([body[56], body[57], body[58], body[59]]);
                let avg_bytes = u32::from_le_bytes([body[60], body[61], body[62], body[63]]);
                let bits = u16::from_le_bytes([body[66], body[67]]) as u32;
                quality.sample_rate_hz = sample_rate;
                quality.bits_per_sample = bits;
                quality.bitrate_kbps = avg_bytes * 8 / 1000;
                let _ = channels;
            }
        }
        offset += size as usize;
    }
    Some((view, quality))
}

pub(super) fn decode_utf16le_string(bytes: &[u8]) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        units.push(u16::from_le_bytes([bytes[i], bytes[i + 1]]));
        i += 2;
    }
    String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .trim()
        .to_string()
}

pub(super) fn non_empty(value: &str) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

pub(super) fn asf_quality(path: &Path) -> Quality {
    let data = std::fs::read(path).unwrap_or_default();
    parse_asf(&data)
        .map(|(_, quality)| quality)
        .unwrap_or_default()
}

// ======================================================================
// APE (ape / wv / mpc)
// ======================================================================

pub(super) fn read_ape_container(path: &Path, sink: ArtSink<'_>) -> Option<ExtractedTags> {
    let data = std::fs::read(path).ok()?;
    let items = parse_ape_items(&data);
    let mut tags = ExtractedTags::default();
    let get = |key: &str| -> Vec<String> {
        items
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    tags.title = first_value(&get("Title"));
    tags.artist = join_values(&get("Artist"));
    tags.album = first_value(&get("Album"));
    tags.album_artist =
        join_values(&get("Album Artist")).or_else(|| join_values(&get("AlbumArtist")));
    tags.genre = join_values(&get("Genre"));
    let year_value = get("Year").first().cloned();
    let track_value = get("Track")
        .first()
        .cloned()
        .or_else(|| get("TrackNumber").first().cloned());
    tags.year = year_value
        .and_then(|y| y.chars().take(4).collect::<String>().parse().ok())
        .unwrap_or(0);
    tags.track_number = track_value
        .and_then(|t| t.split('/').next().map(|n| n.trim().to_string()))
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let lyrics = get("Lyrics").join("\n");
    tags.has_lyrics = has_usable_lyrics(&lyrics);
    let _ = sink;
    Some(tags)
}

/// Parses an APEv2 tag (footer/version 2000) into (key, values) items.
pub fn parse_ape_items(data: &[u8]) -> Vec<(String, Vec<String>)> {
    let marker = b"APETAGEX";
    let mut items = Vec::new();
    let Some(footer_pos) = find_last_subslice(data, marker) else {
        return items;
    };
    if footer_pos + 32 > data.len() {
        return items;
    }
    let footer = &data[footer_pos..footer_pos + 32];
    let tag_size = u32::from_le_bytes([footer[12], footer[13], footer[14], footer[15]]) as usize;
    let item_count = u32::from_le_bytes([footer[16], footer[17], footer[18], footer[19]]) as usize;
    if tag_size < 32 || footer_pos + 32 < tag_size || tag_size > data.len() {
        return items;
    }
    // TagLib's tagSize field always counts the items plus the footer (or the
    // header on a headerless tag), so the items end at the footer and begin
    // right there — the header never sits inside the counted region.
    let items_start = footer_pos + 32 - tag_size;
    let items_end = footer_pos;
    let mut offset = items_start;
    for _ in 0..item_count {
        if offset + 8 > items_end {
            break;
        }
        let size = u32::from_le_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]) as usize;
        let _flags = u32::from_le_bytes([
            data[offset + 4],
            data[offset + 5],
            data[offset + 6],
            data[offset + 7],
        ]);
        offset += 8;
        if size > items_end.saturating_sub(offset) {
            break;
        }
        let key_end = data[offset..offset + size]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(size);
        let key = String::from_utf8_lossy(&data[offset..offset + key_end]).to_string();
        let value = data[offset + key_end + 1..offset + size].to_vec();
        offset += size;
        if key.is_empty() {
            continue;
        }
        // Item type flags bit 29-30: 0 = text (utf8), 1 = binary, 2 = locator.
        let text = String::from_utf8_lossy(&value);
        let values: Vec<String> = text
            .split('\u{0}')
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .collect();
        items.push((key, values));
    }
    items
}

pub(super) fn find_last_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}

pub(super) const WAVPACK_RATES: &[u32] = &[
    6000, 8000, 9600, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 64000, 88200, 96000,
    176400, 192000,
];

pub(super) fn wavpack_quality(path: &Path) -> Quality {
    let data = std::fs::read(path).unwrap_or_default();
    let Some(pos) = find_last_subslice(&data, b"wvpk") else {
        return Quality::default();
    };
    if pos + 28 > data.len() {
        return Quality::default();
    }
    let total_samples = u32::from_le_bytes([
        data[pos + 16],
        data[pos + 17],
        data[pos + 18],
        data[pos + 19],
    ]);
    let flags = u32::from_le_bytes([
        data[pos + 24],
        data[pos + 25],
        data[pos + 26],
        data[pos + 27],
    ]);
    let rate_index = ((flags >> 23) & 0x0F) as usize;
    let rate = WAVPACK_RATES.get(rate_index).copied().unwrap_or(44100);
    let samples = if total_samples == 0xFFFF_FFFF {
        0
    } else {
        total_samples as u64
    };
    let duration = if samples > 0 {
        samples * 1000 / rate as u64
    } else {
        0
    };
    Quality {
        container: "taglib/wavpack",
        duration_ms: duration,
        bitrate_kbps: bitrate_from_size(data.len() as u64, duration),
        sample_rate_hz: rate,
        bits_per_sample: 0,
    }
}

