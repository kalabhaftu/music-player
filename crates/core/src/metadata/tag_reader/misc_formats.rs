use super::*;

// ======================================================================
// AIFF
// ======================================================================

pub(super) fn read_aiff_file(path: &Path, sink: ArtSink<'_>) -> Option<ExtractedTags> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 12
        || &data[0..4] != b"FORM"
        || (&data[8..12] != b"AIFF" && &data[8..12] != b"AIFC")
    {
        return None;
    }
    let mut tags = ExtractedTags::default();
    let mut offset = 12usize;
    while offset + 8 <= data.len() {
        let chunk = &data[offset..offset + 4];
        let size = u32::from_be_bytes([
            data[offset + 4],
            data[offset + 5],
            data[offset + 6],
            data[offset + 7],
        ]) as usize;
        if offset + 8 + size > data.len() {
            break;
        }
        let body = &data[offset + 8..offset + 8 + size];
        if chunk == b"ID3 " || chunk == b"id3 " {
            if let Some((view, _)) = scan_id3v2(body) {
                tags = tags_from_id3(&view);
                if let Some(pic) = view.pictures.first() {
                    tags.artwork_path = sink.save(pic);
                }
            }
        }
        offset += 8 + size + (size & 1);
    }
    let quality = aiff_quality(path);
    tags.duration_ms = quality.duration_ms;
    Some(tags)
}

pub(super) fn read_ieee_754_80_be(bytes: &[u8]) -> Option<f64> {
    if bytes.len() < 10 {
        return None;
    }
    let sign = if bytes[0] & 0x80 != 0 { -1.0 } else { 1.0 };
    let exponent = ((bytes[0] & 0x7F) as i32) << 8 | bytes[1] as i32;
    let mut mantissa: u128 = 0;
    for &b in &bytes[2..10] {
        mantissa = (mantissa << 8) | b as u128;
    }
    if mantissa == 0 && exponent == 0 {
        return Some(0.0);
    }
    Some(sign * (mantissa as f64) * 2f64.powi(exponent - 16383 - 63))
}

pub(super) fn aiff_quality(path: &Path) -> Quality {
    let data = std::fs::read(path).unwrap_or_default();
    if data.len() < 12
        || &data[0..4] != b"FORM"
        || (&data[8..12] != b"AIFF" && &data[8..12] != b"AIFC")
    {
        return Quality::default();
    }
    let mut quality = Quality {
        container: "taglib/aiff",
        ..Default::default()
    };
    let mut offset = 12usize;
    while offset + 8 <= data.len() {
        let chunk = &data[offset..offset + 4];
        let size = u32::from_be_bytes([
            data[offset + 4],
            data[offset + 5],
            data[offset + 6],
            data[offset + 7],
        ]) as usize;
        if offset + 8 + size > data.len() {
            break;
        }
        if chunk == b"COMM" && size >= 18 {
            let body = &data[offset + 8..offset + 8 + size];
            let channels = u16::from_be_bytes([body[0], body[1]]) as u32;
            let frames = u32::from_be_bytes([body[2], body[3], body[4], body[5]]) as u64;
            let bits = u16::from_be_bytes([body[6], body[7]]) as u32;
            let rate = read_ieee_754_80_be(&body[8..18]).unwrap_or(0.0) as u64;
            quality.sample_rate_hz = rate as u32;
            quality.bits_per_sample = bits;
            if rate > 0 {
                quality.duration_ms = frames * 1000 / rate;
            }
            let _ = channels;
        }
        offset += 8 + size + (size & 1);
    }
    quality
}

// ======================================================================
// DSF
// ======================================================================

pub(super) fn read_dsf_file(path: &Path, sink: ArtSink<'_>) -> Option<ExtractedTags> {
    let data = std::fs::read(path).ok()?;
    if data.len() < 12 || &data[0..4] != b"DSD " {
        return None;
    }
    let metadata_ptr = u64::from_le_bytes([
        data[20], data[21], data[22], data[23], data[24], data[25], data[26], data[27],
    ]) as usize;
    if metadata_ptr > 0 && metadata_ptr + 10 <= data.len() {
        if let Some((view, _)) = scan_id3v2(&data[metadata_ptr..]) {
            let mut tags = tags_from_id3(&view);
            if let Some(pic) = view.pictures.first() {
                tags.artwork_path = sink.save(pic);
            }
            let quality = dsf_quality(path);
            tags.duration_ms = quality.duration_ms;
            return Some(tags);
        }
    }
    let quality = dsf_quality(path);
    Some(ExtractedTags {
        duration_ms: quality.duration_ms,
        ..Default::default()
    })
}

pub(super) fn dsf_quality(path: &Path) -> Quality {
    let data = std::fs::read(path).unwrap_or_default();
    if data.len() < 28 || &data[0..4] != b"DSD " {
        return Quality::default();
    }
    // The fmt chunk always directly follows the 28-byte DSD chunk (the DSD
    // chunk's 64-bit field at offset 20 points to the metadata/ID3 tail, not
    // to the fmt chunk).
    let offset = 28usize;
    if offset + 64 > data.len() || &data[offset..offset + 4] != b"fmt " {
        return Quality::default();
    }
    let freq = u32::from_le_bytes([
        data[offset + 28],
        data[offset + 29],
        data[offset + 30],
        data[offset + 31],
    ]);
    let bits = u32::from_le_bytes([
        data[offset + 32],
        data[offset + 33],
        data[offset + 34],
        data[offset + 35],
    ]);
    let samples = u64::from_le_bytes([
        data[offset + 36],
        data[offset + 37],
        data[offset + 38],
        data[offset + 39],
        data[offset + 40],
        data[offset + 41],
        data[offset + 42],
        data[offset + 43],
    ]);
    let duration = if freq > 0 {
        samples * 1000 / freq as u64
    } else {
        0
    };
    Quality {
        container: "taglib/dsf",
        duration_ms: duration,
        bitrate_kbps: bitrate_from_size(data.len() as u64, duration),
        sample_rate_hz: freq,
        bits_per_sample: bits,
    }
}

// ======================================================================
// TTA
// ======================================================================

pub(super) fn read_tta_file(path: &Path, sink: ArtSink<'_>) -> Option<ExtractedTags> {
    let data = std::fs::read(path).ok()?;
    let header = find_tta_header(&data)?;
    let quality = tta_quality(path);
    let mut tags = if let Some((view, _)) = scan_id3v2(&data[..header]) {
        let mut tags = tags_from_id3(&view);
        if let Some(pic) = view.pictures.first() {
            tags.artwork_path = sink.save(pic);
        }
        tags
    } else {
        ExtractedTags::default()
    };
    tags.duration_ms = quality.duration_ms;
    let _ = sink;
    Some(tags)
}

pub(super) fn find_tta_header(data: &[u8]) -> Option<usize> {
    if data.len() < 20 {
        return None;
    }
    if &data[0..4] == b"TTA1" || &data[0..4] == b"TTA2" {
        return Some(0);
    }
    // ID3v2 tag precedes the header.
    if &data[0..3] == b"ID3" {
        let tag_size = ((data[6] as usize & 0x7F) << 21)
            | ((data[7] as usize & 0x7F) << 14)
            | ((data[8] as usize & 0x7F) << 7)
            | (data[9] as usize & 0x7F);
        let offset = 10 + tag_size;
        if offset + 4 <= data.len()
            && (&data[offset..offset + 4] == b"TTA1" || &data[offset..offset + 4] == b"TTA2")
        {
            return Some(offset);
        }
    }
    None
}

pub(super) fn tta_quality(path: &Path) -> Quality {
    let data = std::fs::read(path).unwrap_or_default();
    if let Some(header) = find_tta_header(&data) {
        if header + 20 <= data.len() {
            let rate = u32::from_le_bytes([
                data[header + 10],
                data[header + 11],
                data[header + 12],
                data[header + 13],
            ]);
            let samples = u32::from_le_bytes([
                data[header + 14],
                data[header + 15],
                data[header + 16],
                data[header + 17],
            ]) as u64;
            let bits = u16::from_le_bytes([data[header + 8], data[header + 9]]) as u32;
            let channels = u16::from_le_bytes([data[header + 6], data[header + 7]]) as u32;
            let duration = if rate > 0 {
                samples * 1000 / rate as u64
            } else {
                0
            };
            let _ = channels;
            return Quality {
                container: "taglib/tta",
                duration_ms: duration,
                bitrate_kbps: bitrate_from_size(data.len() as u64, duration),
                sample_rate_hz: rate,
                bits_per_sample: bits,
            };
        }
    }
    Quality {
        container: "taglib/tta",
        ..Default::default()
    }
}

// ======================================================================
// AAC (ADTS)
// ======================================================================

pub(super) const AAC_RATES: &[u32] = &[
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350, 0, 0,
    0,
];

pub(super) fn read_aac_file(path: &Path, sink: ArtSink<'_>) -> Option<ExtractedTags> {
    let data = std::fs::read(path).ok()?;
    let mut tags = ExtractedTags::default();
    let mut consumed = 0usize;
    if let Some((view, used)) = scan_id3v2(&data) {
        consumed = used;
        tags = tags_from_id3(&view);
        if let Some(pic) = view.pictures.first() {
            tags.artwork_path = sink.save(pic);
        }
    }
    let (duration, _bitrate, rate) = aac_adts_quality(&data[consumed.min(data.len())..]);
    tags.duration_ms = duration;
    let _ = rate;
    let _ = sink;
    Some(tags)
}

/// Scans ADTS frames returning (duration_ms, bitrate_kbps, sample_rate).
pub(super) fn aac_adts_quality(data: &[u8]) -> (u64, u32, u32) {
    let mut offset = 0usize;
    let mut frames = 0u64;
    let mut sample_rate = 0u32;
    while offset + 7 <= data.len() {
        if data[offset] == 0xFF && (data[offset + 1] & 0xF0) == 0xF0 {
            let rate_index = ((data[offset + 2] >> 2) & 0x0F) as usize;
            if rate_index < 13 {
                let rate = AAC_RATES[rate_index];
                if rate == 0 {
                    break;
                }
                let length = (((data[offset + 3] & 0x03) as usize) << 11)
                    | ((data[offset + 4] as usize) << 3)
                    | ((data[offset + 5] >> 5) as usize);
                if length < 7 {
                    break;
                }
                sample_rate = rate;
                frames += 1;
                offset += length;
            } else {
                break;
            }
        } else {
            offset += 1;
        }
    }
    if frames == 0 || sample_rate == 0 {
        return (0, 0, sample_rate);
    }
    let duration = frames * 1024 * 1000 / sample_rate as u64;
    let bitrate = bitrate_from_size(data.len() as u64, duration);
    (duration, bitrate, sample_rate)
}

