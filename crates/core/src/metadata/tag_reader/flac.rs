use super::*;

// ======================================================================
// FLAC
// ======================================================================

pub(super) fn read_flac_file(path: &Path, sink: ArtSink<'_>) -> Option<ExtractedTags> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 8 || &data[0..4] != b"fLaC" {
        return None;
    }
    let mut tags = ExtractedTags::default();
    let mut offset = 4usize;
    let mut sample_rate = 0u32;
    let mut total_samples = 0u64;
    loop {
        if offset + 4 > data.len() {
            break;
        }
        let is_last = data[offset] & 0x80 != 0;
        let block_type = data[offset] & 0x7F;
        let block_len = ((data[offset + 1] as usize) << 16)
            | ((data[offset + 2] as usize) << 8)
            | (data[offset + 3] as usize);
        offset += 4;
        if offset + block_len > data.len() {
            break;
        }
        let block = &data[offset..offset + block_len];
        offset += block_len;
        match block_type {
            0 => {
                // STREAMINFO
                if block.len() >= 18 {
                    let b = &block[10..18];
                    sample_rate =
                        ((b[0] as u32) << 12) | ((b[1] as u32) << 4) | ((b[2] as u32) >> 4);
                    total_samples = (((b[3] & 0xF) as u64) << 32)
                        | ((b[4] as u64) << 24)
                        | ((b[5] as u64) << 16)
                        | ((b[6] as u64) << 8)
                        | (b[7] as u64);
                }
            }
            4 => {
                let comments = parse_vorbis_comments(block);
                apply_vorbis(&comments, &mut tags);
            }
            6 => {
                if tags.artwork_path.is_none() {
                    if let Some(pic) = extract_flac_picture(block) {
                        tags.artwork_path = sink.save(&pic);
                    }
                }
            }
            _ => {}
        }
        if is_last {
            break;
        }
    }
    if sample_rate > 0 && total_samples > 0 {
        tags.duration_ms = total_samples * 1000 / sample_rate as u64;
    }
    Some(tags)
}

/// Parses a Xiph/Vorbis comment block: (key, values) preserving case.
pub fn parse_vorbis_comments(data: &[u8]) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    if data.len() < 8 {
        return out;
    }
    let vendor_len = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    let mut offset = 4 + vendor_len;
    if offset + 4 > data.len() {
        return out;
    }
    let count = u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]) as usize;
    offset += 4;
    for _ in 0..count {
        if offset + 4 > data.len() {
            break;
        }
        let len = u32::from_le_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]) as usize;
        offset += 4;
        if offset + len > data.len() {
            break;
        }
        if let Ok(comment) = std::str::from_utf8(&data[offset..offset + len]) {
            if let Some((key, value)) = comment.split_once('=') {
                if !key.is_empty() {
                    push_comment(&mut out, key, value);
                }
            }
        }
        offset += len;
    }
    out
}

pub(super) fn push_comment(out: &mut Vec<(String, Vec<String>)>, key: &str, value: &str) {
    let key = key.to_string();
    let value = value.trim().to_string();
    if let Some(entry) = out.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&key)) {
        entry.1.push(value);
    } else {
        out.push((key, vec![value]));
    }
}

/// Looks up a case-insensitive comment list and joins the values.
pub(super) fn vorbis_lookup(comments: &[(String, Vec<String>)], key: &str) -> Vec<String> {
    comments
        .iter()
        .filter(|(k, _)| k.eq_ignore_ascii_case(key))
        .flat_map(|(_, v)| v.iter().cloned())
        .filter(|v| !v.trim().is_empty())
        .collect()
}

pub(super) fn apply_vorbis(comments: &[(String, Vec<String>)], tags: &mut ExtractedTags) {
    let year_value = vorbis_lookup(comments, "DATE")
        .first()
        .cloned()
        .or_else(|| vorbis_lookup(comments, "YEAR").first().cloned());
    let track_value = vorbis_lookup(comments, "TRACKNUMBER")
        .first()
        .cloned()
        .or_else(|| vorbis_lookup(comments, "TRACK").first().cloned());
    tags.title = first_value(&vorbis_lookup(comments, "TITLE"));
    tags.artist = join_values(&vorbis_lookup(comments, "ARTIST"));
    tags.album = first_value(&vorbis_lookup(comments, "ALBUM"));
    tags.album_artist = join_values(&vorbis_lookup(comments, "ALBUMARTIST"))
        .or_else(|| join_values(&vorbis_lookup(comments, "ALBUM ARTIST")));
    tags.genre = join_values(&vorbis_lookup(comments, "GENRE"));
    tags.year = year_value
        .and_then(|y| y.chars().take(4).collect::<String>().parse().ok())
        .unwrap_or(0);
    tags.track_number = track_value
        .and_then(|t| t.split('/').next().map(|n| n.trim().to_string()))
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let lyrics = vorbis_lookup(comments, "LYRICS").join("; ");
    tags.has_lyrics = has_usable_lyrics(&lyrics);
}

pub(super) fn extract_flac_picture(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 32 {
        return None;
    }
    let mut offset = 4;
    let mime_len = u32::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]) as usize;
    offset += 4 + mime_len;
    if offset + 4 > data.len() {
        return None;
    }
    let desc_len = u32::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]) as usize;
    offset += 4 + desc_len + 16;
    if offset + 4 > data.len() {
        return None;
    }
    let data_len = u32::from_be_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ]) as usize;
    offset += 4;
    if offset + data_len <= data.len() {
        Some(data[offset..offset + data_len].to_vec())
    } else {
        None
    }
}

pub(super) fn flac_quality(path: &Path, size: u64) -> Quality {
    let data = std::fs::read(path).unwrap_or_default();
    if data.len() < 8 || &data[0..4] != b"fLaC" {
        return Quality::default();
    }
    let mut offset = 4usize;
    let mut metadata_bytes = 4usize;
    let mut sample_rate = 0u32;
    let mut total_samples = 0u64;
    let mut bits = 0u32;
    loop {
        if offset + 4 > data.len() {
            break;
        }
        let is_last = data[offset] & 0x80 != 0;
        let block_len = ((data[offset + 1] as usize) << 16)
            | ((data[offset + 2] as usize) << 8)
            | (data[offset + 3] as usize);
        let block_type = data[offset] & 0x7F;
        offset += 4;
        metadata_bytes += 4 + block_len;
        if block_type == 0 && offset + 18 <= data.len() {
            let b = &data[offset + 10..offset + 18];
            sample_rate = ((b[0] as u32) << 12) | ((b[1] as u32) << 4) | ((b[2] as u32) >> 4);
            bits = (((b[2] & 0x1) << 4) | (b[3] >> 4)) as u32 + 1;
            total_samples = (((b[3] & 0xF) as u64) << 32)
                | ((b[4] as u64) << 24)
                | ((b[5] as u64) << 16)
                | ((b[6] as u64) << 8)
                | (b[7] as u64);
        }
        offset += block_len;
        if is_last || offset + 4 > data.len() {
            break;
        }
    }
    let duration = if sample_rate > 0 && total_samples > 0 {
        total_samples * 1000 / sample_rate as u64
    } else {
        0
    };
    let audio_size = size.saturating_sub(metadata_bytes as u64);
    Quality {
        container: "taglib/x-flac",
        duration_ms: duration,
        bitrate_kbps: bitrate_from_size(audio_size, duration),
        sample_rate_hz: sample_rate,
        bits_per_sample: bits,
    }
}

