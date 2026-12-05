use super::*;

// ======================================================================
// OGG / OPUS
// ======================================================================

pub(super) fn read_ogg_file(path: &Path, sink: ArtSink<'_>) -> Option<ExtractedTags> {
    let data = std::fs::read(path).ok()?;
    let is_opus = find_subslice(&data[..data.len().min(65536)], b"OpusTags").is_some();
    let (comments, sample_rate) = ogg_comments_and_rate(&data);
    let mut tags = ExtractedTags::default();
    apply_vorbis(&comments, &mut tags);
    let granule = ogg_last_granule(&data);
    let rate = if is_opus { 48000 } else { sample_rate };
    if granule > 0 && rate > 0 {
        // The first granule is normally zero; Opus pre-skip is small enough to ignore.
        tags.duration_ms = granule * 1000 / rate as u64;
    }
    if let Some(pic) = comments.iter().find_map(|(key, values)| {
        if key.eq_ignore_ascii_case("METADATA_BLOCK_PICTURE") {
            values.first().and_then(|b| decode_base64_flac_picture(b))
        } else if key.eq_ignore_ascii_case("COVERART") {
            values.first().and_then(|b| decode_base64_flac_picture(b))
        } else {
            None
        }
    }) {
        tags.artwork_path = sink.save(&pic);
    }
    Some(tags)
}

pub(super) fn ogg_comments_and_rate(data: &[u8]) -> (Vec<(String, Vec<String>)>, u32) {
    let mut sample_rate = 0u32;
    if let Some(pos) = find_subslice(
        &data[..data.len().min(262144)],
        &[0x01, b'v', b'o', b'r', b'b', b'i', b's'],
    ) {
        // vorbis identification header: version(4) channels(1) rate(4) ...
        if pos + 18 <= data.len() {
            sample_rate = u32::from_le_bytes([
                data[pos + 12],
                data[pos + 13],
                data[pos + 14],
                data[pos + 15],
            ]);
        }
    }
    for marker in [
        &[0x03u8, b'v', b'o', b'r', b'b', b'i', b's'][..],
        b"OpusTags".as_slice(),
    ] {
        if let Some(pos) = find_subslice(&data[..data.len().min(262144)], &marker) {
            let comments = parse_vorbis_comments(&data[pos + marker.len()..]);
            if !comments.is_empty() {
                return (comments, sample_rate);
            }
        }
    }
    (Vec::new(), sample_rate)
}

pub(super) fn ogg_last_granule(data: &[u8]) -> u64 {
    if data.len() < 27 {
        return 0;
    }
    // Walk chunks backwards looking for the final OggS page.
    let mut start = data.len().saturating_sub(65536);
    loop {
        if let Some(pos) = data[start..].windows(4).rposition(|w| w == b"OggS") {
            let abs = start + pos;
            if abs + 14 <= data.len() {
                let granule = u64::from_le_bytes([
                    data[abs + 6],
                    data[abs + 7],
                    data[abs + 8],
                    data[abs + 9],
                    data[abs + 10],
                    data[abs + 11],
                    data[abs + 12],
                    data[abs + 13],
                ]);
                return granule;
            }
            return 0;
        }
        if start == 0 {
            return 0;
        }
        start = start.saturating_sub(65536);
    }
}

pub(super) fn decode_base64_flac_picture(text: &str) -> Option<Vec<u8>> {
    let decoded = base64_decode(text.trim())?;
    let mut offset = 4;
    if decoded.len() < 32 {
        return None;
    }
    let mime_len = u32::from_be_bytes([
        decoded[offset],
        decoded[offset + 1],
        decoded[offset + 2],
        decoded[offset + 3],
    ]) as usize;
    offset += 4 + mime_len;
    if offset + 4 > decoded.len() {
        return None;
    }
    let desc_len = u32::from_be_bytes([
        decoded[offset],
        decoded[offset + 1],
        decoded[offset + 2],
        decoded[offset + 3],
    ]) as usize;
    offset += 4 + desc_len + 16;
    if offset + 4 > decoded.len() {
        return None;
    }
    let data_len = u32::from_be_bytes([
        decoded[offset],
        decoded[offset + 1],
        decoded[offset + 2],
        decoded[offset + 3],
    ]) as usize;
    offset += 4;
    if offset + data_len <= decoded.len() {
        Some(decoded[offset..offset + data_len].to_vec())
    } else {
        None
    }
}

pub(super) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = Vec::with_capacity(text.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for &byte in text.as_bytes() {
        if byte == b'\r' || byte == b'\n' || byte == b' ' || byte == b'\t' {
            continue;
        }
        let value = TABLE.iter().position(|&t| t == byte)? as u32;
        acc = (acc << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            output.push((acc >> bits) as u8);
        }
    }
    Some(output)
}

pub(super) fn ogg_quality(path: &Path, size: u64) -> Quality {
    let data = std::fs::read(path).unwrap_or_default();
    let is_opus = find_subslice(&data[..data.len().min(65536)], b"OpusTags").is_some();
    let (_, sample_rate) = ogg_comments_and_rate(&data);
    let rate = if is_opus { 48000 } else { sample_rate };
    let granule = ogg_last_granule(&data);
    let duration = if granule > 0 && rate > 0 {
        granule * 1000 / rate as u64
    } else {
        0
    };
    Quality {
        container: if is_opus { "taglib/opus" } else { "taglib/ogg" },
        duration_ms: duration,
        bitrate_kbps: bitrate_from_size(size, duration),
        sample_rate_hz: rate,
        bits_per_sample: 0,
    }
}

