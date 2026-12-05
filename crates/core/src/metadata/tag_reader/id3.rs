use super::*;

// ======================================================================
// ID3 (MP3, WAV, AIFF, AAC, TTA, DSF, DFF embedded tags)
// ======================================================================

/// All text frames of one ID3 tag (frame id → values), plus specials.
#[derive(Debug, Default)]
pub(super) struct Id3View {
    pub(super) text: HashMap<String, Vec<String>>, // upper-case frame id → values
    pub(super) user_text: Vec<(String, Vec<String>)>, // TXXX (description, values)
    pub(super) uslt: Vec<(String, Vec<String>)>,   // (descriptor, text) — first with text used
    pub(super) sylt: Option<String>,               // formatted LRC when the format is absolute ms
    pub(super) pictures: Vec<Vec<u8>>,
}

impl Id3View {
    pub(super) fn frame(&self, id: &str) -> Vec<String> {
        self.text.get(id).cloned().unwrap_or_default()
    }
}

pub(super) fn id3_value_split(payload: &[u8], encoding: u8) -> Vec<String> {
    decode_id3_strings(payload, encoding)
        .into_iter()
        .filter(|v| !v.trim().is_empty())
        .collect()
}

/// Decodes an ID3 string payload, splitting on NUL terminators.
pub(crate) fn decode_id3_strings(payload: &[u8], encoding: u8) -> Vec<String> {
    match encoding {
        0 | 3 => payload
            .split(|&b| b == 0)
            .map(|part| decode_id3_text_raw(part, encoding))
            .collect(),
        1 | 2 => {
            // UTF-16: split on U+0000 pairs (respect alignment), decode each part.
            let mut out = Vec::new();
            let mut start = 0usize;
            let mut i = 0usize;
            let wide =
                encoding == 1 && payload.len() >= 2 && payload[0] == 0xFE && payload[1] == 0xFF;
            while i + 1 < payload.len() {
                if payload[i] == 0 && payload[i + 1] == 0 {
                    // A lone U+0000 terminator. For UTF-16LE text the preceding
                    // byte is part of the previous char only when it is 0x00
                    // itself, which the decoder below ignores anyway.
                    let end = i;
                    // The terminator is the u16 pair; the code unit at `i`
                    // belongs to the terminator.
                    let unit_len = if i + 1 < payload.len() { 2 } else { 1 };
                    let slice = &payload[start..end];
                    out.push(decode_utf16(slice, wide));
                    i += unit_len;
                    start = i;
                } else {
                    i += 2;
                }
            }
            if start < payload.len() {
                out.push(decode_utf16(&payload[start..], wide));
            }
            out.into_iter()
                .flat_map(|s| s.split('\u{0}').map(|p| p.to_string()).collect::<Vec<_>>())
                .collect()
        }
        _ => Vec::new(),
    }
}

pub(super) fn decode_id3_text_raw(bytes: &[u8], encoding: u8) -> String {
    match encoding {
        3 => String::from_utf8_lossy(bytes).replace('\u{0}', ""),
        _ => bytes
            .iter()
            .filter(|&&b| b != 0)
            .map(|&b| b as char)
            .collect::<String>(),
    }
}

pub(super) fn decode_utf16(bytes: &[u8], big_endian: bool) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0usize;
    while i + 1 < bytes.len() {
        let unit = if big_endian {
            u16::from_be_bytes([bytes[i], bytes[i + 1]])
        } else {
            u16::from_le_bytes([bytes[i], bytes[i + 1]])
        };
        units.push(unit);
        i += 2;
    }
    String::from_utf16_lossy(&units)
        .trim_matches('\u{0}')
        .to_string()
}

/// Parses one ID3v2 tag payload (bytes after the 10-byte header).
pub(super) fn parse_id3v2_payload(data: &[u8], version: u8) -> Id3View {
    let mut view = Id3View::default();
    let mut cursor = 0usize;

    // Extended header (flag bit 6).
    if cursor + 6 <= data.len() && data[0] == 0 {
        // No cheap way to know without flags; handled by caller.
    }

    let v22 = version == 2;
    let frame_header_len = if v22 { 6 } else { 10 };

    while cursor + frame_header_len <= data.len() {
        if data[cursor] == 0 {
            break; // padding
        }
        let id_raw = if v22 {
            std::str::from_utf8(&data[cursor..cursor + 3])
                .unwrap_or("")
                .to_string()
        } else {
            std::str::from_utf8(&data[cursor..cursor + 4])
                .unwrap_or("")
                .to_string()
        };
        let (frame_size, flags_raw): (usize, [u8; 2]) = if v22 {
            let s = (data[cursor + 3] as usize) << 16
                | (data[cursor + 4] as usize) << 8
                | data[cursor + 5] as usize;
            (s, [0, 0])
        } else {
            let size_bytes = &data[cursor + 4..cursor + 8];
            let s = if version == 4 {
                ((size_bytes[0] as usize & 0x7F) << 21)
                    | ((size_bytes[1] as usize & 0x7F) << 14)
                    | ((size_bytes[2] as usize & 0x7F) << 7)
                    | (size_bytes[3] as usize & 0x7F)
            } else {
                u32::from_be_bytes([size_bytes[0], size_bytes[1], size_bytes[2], size_bytes[3]])
                    as usize
            };
            (s, [data[cursor + 8], data[cursor + 9]])
        };
        cursor += frame_header_len;
        if frame_size == 0 || cursor + frame_size > data.len() {
            break;
        }
        let content = &data[cursor..cursor + frame_size];
        cursor += frame_size;

        // Some v2.3 writers store non-synchsafe sizes inside v2.4-style tags;
        // skip implausible frames instead of aborting.
        let id = normalize_v22_frame_id(&id_raw);
        match id.as_str() {
            "APIC" | "PIC" => {
                if let Some(pic) = extract_apic_image(content) {
                    view.pictures.push(pic);
                }
            }
            "TXXX" | "TXX" => {
                if let Some((desc, values)) = extract_user_text(content) {
                    view.user_text.push((desc, values));
                }
            }
            "USLT" | "ULT" => {
                if let Some((desc, text)) = extract_uslt(content) {
                    view.uslt.push((desc, vec![text]));
                }
            }
            "SYLT" | "SLT" => {
                if let Some(lrc) = extract_sylt(content) {
                    view.sylt = Some(lrc);
                }
            }
            _ => {
                if content.is_empty() {
                    continue;
                }
                let encoding = content[0];
                let values = id3_value_split(&content[1..], encoding);
                if !values.is_empty() {
                    *view.text.entry(id).or_default() = values;
                }
            }
        }
        let _ = flags_raw;
    }
    view
}

pub(crate) fn normalize_v22_frame_id(id: &str) -> String {
    // Map a few common v2.2 ids to their v2.3 equivalents.
    match id {
        "TT2" => "TIT2".to_string(),
        "TP1" => "TPE1".to_string(),
        "TP2" => "TPE2".to_string(),
        "TAL" => "TALB".to_string(),
        "TCO" => "TCON".to_string(),
        "TYE" => "TYER".to_string(),
        "TRK" => "TRCK".to_string(),
        "TPA" => "TPOS".to_string(),
        "TCM" => "TCOM".to_string(),
        "TPB" => "TPUB".to_string(),
        "TCR" => "TCOP".to_string(),
        "TKE" => "TKEY".to_string(),
        "TOT" => "TOAL".to_string(),
        "TSO" => "TSOC".to_string(),
        _ => id.to_string(),
    }
}

pub(super) fn extract_user_text(content: &[u8]) -> Option<(String, Vec<String>)> {
    if content.is_empty() {
        return None;
    }
    let encoding = content[0];
    let (description, rest) = split_id3_string(&content[1..], encoding)?;
    let values = id3_value_split(rest, encoding);
    if values.is_empty() {
        return None;
    }
    Some((description, values))
}

/// Splits a leading encoding-aware NUL-terminated string off the payload.
pub(crate) fn split_id3_string(payload: &[u8], encoding: u8) -> Option<(String, &[u8])> {
    match encoding {
        0 | 3 => {
            let end = payload.iter().position(|&b| b == 0)?;
            let text = decode_id3_text_raw(&payload[..end], encoding);
            Some((text, &payload[end + 1..]))
        }
        1 | 2 => {
            // Find the 00 00 terminator on 2-byte alignment.
            let mut i = 0usize;
            while i + 1 < payload.len() {
                if payload[i] == 0 && payload[i + 1] == 0 {
                    let wide = encoding == 1
                        && payload.len() >= 2
                        && payload[0] == 0xFE
                        && payload[1] == 0xFF;
                    let text = decode_utf16(&payload[..i], wide);
                    return Some((text, &payload[i + 2..]));
                }
                i += 2;
            }
            None
        }
        _ => None,
    }
}

pub(super) fn extract_uslt(content: &[u8]) -> Option<(String, String)> {
    if content.is_empty() {
        return None;
    }
    let encoding = content[0];
    if content.len() < 5 {
        return None;
    }
    let rest = &content[4..]; // skip language
    let (descriptor, tail) = split_id3_string(rest, encoding)?;
    let text = decode_id3_strings(tail, encoding).join("");
    if text.trim().is_empty() {
        return None;
    }
    Some((descriptor, text))
}

/// SYLT (format byte 2 == absolute milliseconds) → formatted LRC text.
pub(super) fn extract_sylt(content: &[u8]) -> Option<String> {
    if content.len() < 7 {
        return None;
    }
    let encoding = content[0];
    let format = content[4]; // 1 = MPEG frames, 2 = absolute ms
    if format != 2 {
        return None;
    }
    let rest = &content[5..];
    let (_descriptor, tail) = split_id3_string(rest, encoding)?;
    let mut lines: Vec<(u64, String)> = Vec::new();
    let mut cursor = 0usize;
    while cursor + 4 <= tail.len() {
        let time = u32::from_be_bytes([
            tail[cursor],
            tail[cursor + 1],
            tail[cursor + 2],
            tail[cursor + 3],
        ]) as u64;
        cursor += 4;
        let (text, next) = split_id3_string(&tail[cursor..], encoding)?;
        cursor = tail.len() - next.len();
        if !text.trim().is_empty() {
            lines.push((time, text));
        }
    }
    if lines.is_empty() {
        return None;
    }
    lines.sort_by_key(|(t, _)| *t);
    let doc = crate::models::LyricsDocument {
        lines: lines
            .into_iter()
            .map(|(t, text)| crate::models::LyricsLine {
                time_ms: t,
                text,
                ..Default::default()
            })
            .collect(),
        offset_ms: 0,
        metadata: Default::default(),
    };
    Some(crate::lyrics::format_lrc(&doc))
}

pub(super) fn extract_apic_image(content: &[u8]) -> Option<Vec<u8>> {
    if content.is_empty() {
        return None;
    }
    let encoding = content[0];
    let mime_end = content[1..].iter().position(|&b| b == 0)? + 1;
    let mut offset = 1 + mime_end;
    if offset >= content.len() {
        return None;
    }
    offset += 1; // picture type
    if encoding == 1 || encoding == 2 {
        while offset + 1 < content.len() {
            if content[offset] == 0 && content[offset + 1] == 0 {
                offset += 2;
                break;
            }
            offset += 2;
        }
    } else {
        let desc_end = content[offset..].iter().position(|&b| b == 0)?;
        offset += desc_end + 1;
    }
    if offset < content.len() {
        Some(content[offset..].to_vec())
    } else {
        None
    }
}

/// Locates and parses the first ID3v2 tag inside a file (returns view + bytes consumed).
pub(super) fn scan_id3v2(data: &[u8]) -> Option<(Id3View, usize)> {
    if data.len() < 10 || &data[0..3] != b"ID3" {
        return None;
    }
    let version = data[3];
    let tag_size = ((data[6] as usize & 0x7F) << 21)
        | ((data[7] as usize & 0x7F) << 14)
        | ((data[8] as usize & 0x7F) << 7)
        | (data[9] as usize & 0x7F);
    let total = 10 + tag_size;
    if total > data.len() {
        return None;
    }
    let mut payload = &data[10..total];
    // Extended header: flag bit 6 → length (synchsafe in v4, plain u32 in v3).
    if data[5] & 0x40 != 0 && payload.len() >= 4 {
        let ext_len = if version == 4 {
            ((payload[0] as usize & 0x7F) << 21)
                | ((payload[1] as usize & 0x7F) << 14)
                | ((payload[2] as usize & 0x7F) << 7)
                | (payload[3] as usize & 0x7F)
        } else {
            u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize
        };
        payload = &payload[ext_len.min(payload.len())..];
    }
    let view = parse_id3v2_payload(payload, version);
    Some((view, total))
}

/// Tag-level mapping shared by every ID3-carrying container.
pub(super) fn tags_from_id3(view: &Id3View) -> ExtractedTags {
    let year_source = view
        .frame("TDRC")
        .first()
        .cloned()
        .or_else(|| view.frame("TDAT").first().cloned())
        .or_else(|| view.frame("TYER").first().cloned());
    let track_number = view
        .frame("TRCK")
        .first()
        .and_then(|t| t.split('/').next().map(|n| n.trim().to_string()))
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    let lyrics = view
        .sylt
        .clone()
        .or_else(|| view.uslt.iter().find_map(|(_, text)| text.first().cloned()));
    let has_lyrics = lyrics.as_deref().map(has_usable_lyrics).unwrap_or(false);

    ExtractedTags {
        title: first_value(&view.frame("TIT2")),
        artist: join_values(&view.frame("TPE1")),
        album: first_value(&view.frame("TALB")),
        album_artist: join_values(&view.frame("TPE2")),
        genre: join_values(&view.frame("TCON")),
        year: year_source
            .and_then(|y| y.chars().take(4).collect::<String>().parse().ok())
            .unwrap_or(0),
        track_number,
        duration_ms: 0,
        artwork_path: None,
        has_lyrics,
        lyrics,
    }
}

/// Reads an MP3 file (ID3v2 + ID3v1 fallback + duration/bitrate).
pub(super) fn read_id3_container(path: &Path, sink: ArtSink<'_>) -> Option<ExtractedTags> {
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
    if tags.title.is_none() || tags.artist.is_none() {
        if let Some(id3v1) = read_id3v1(&data) {
            if tags.title.is_none() {
                tags.title = id3v1.title;
            }
            if tags.artist.is_none() {
                tags.artist = id3v1.artist.clone();
            }
            if tags.album.is_none() {
                tags.album = id3v1.album.clone();
            }
            if tags.genre.is_none() {
                tags.genre = id3v1.genre.clone();
            }
            if tags.year == 0 {
                tags.year = id3v1.year;
            }
            if tags.track_number == 0 {
                tags.track_number = id3v1.track_number;
            }
        }
    }
    let (duration, bitrate) = mp3_duration_and_bitrate_from(&data[consumed.min(data.len())..]);
    tags.duration_ms = if duration > 0 {
        duration
    } else {
        tags.duration_ms
    };
    if bitrate > 0 {
        // Kept for details; ExtractedTags has no bitrate field.
    }
    let _ = bitrate;
    Some(tags)
}

pub(super) struct Id3v1Tags {
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    year: u32,
    track_number: u32,
    genre: Option<String>,
}

pub(super) const ID3V1_GENRES: &[&str] = &[
    "Blues",
    "Classic Rock",
    "Country",
    "Dance",
    "Disco",
    "Funk",
    "Grunge",
    "Hip-Hop",
    "Jazz",
    "Metal",
    "New Age",
    "Oldies",
    "Other",
    "Pop",
    "R&B",
    "Rap",
    "Reggae",
    "Rock",
    "Techno",
    "Industrial",
    "Alternative",
    "Ska",
    "Death Metal",
    "Pranks",
    "Soundtrack",
    "Euro-Techno",
    "Ambient",
    "Trip-Hop",
    "Vocal",
    "Jazz+Funk",
    "Fusion",
    "Trance",
    "Classical",
    "Instrumental",
    "Acid",
    "House",
    "Game",
    "Sound Clip",
    "Gospel",
    "Noise",
    "Alt. Rock",
    "Bass",
    "Soul",
    "Punk",
    "Space",
    "Meditative",
    "Instrumental Pop",
    "Instrumental Rock",
    "Ethnic",
    "Gothic",
    "Darkwave",
    "Techno-Industrial",
    "Electronic",
    "Pop-Folk",
    "Eurodance",
    "Dream",
    "Southern Rock",
    "Comedy",
    "Cult",
    "Gangsta",
    "Top 40",
    "Christian Rap",
    "Pop/Funk",
    "Jungle",
    "Native American",
    "Cabaret",
    "New Wave",
    "Psychedelic",
    "Rave",
    "Showtunes",
    "Trailer",
    "Lo-Fi",
    "Tribal",
    "Acid Punk",
    "Acid Jazz",
    "Polka",
    "Retro",
    "Musical",
    "Rock & Roll",
    "Hard Rock",
    "Folk",
    "Folk-Rock",
    "National Folk",
    "Swing",
    "Fast-Fusion",
    "Bebob",
    "Latin",
    "Revival",
    "Celtic",
    "Bluegrass",
    "Avantgarde",
    "Gothic Rock",
    "Progressive Rock",
    "Psychedelic Rock",
    "Symphonic Rock",
    "Slow Rock",
    "Big Band",
    "Chorus",
    "Easy Listening",
    "Acoustic",
    "Humour",
    "Speech",
    "Chanson",
    "Opera",
    "Chamber Music",
    "Sonata",
    "Symphony",
    "Booty Bass",
    "Primus",
    "Porn Groove",
    "Satire",
    "Slow Jam",
    "Club",
    "Tango",
    "Samba",
    "Folklore",
    "Ballad",
    "Power Ballad",
    "Rhythmic Soul",
    "Freestyle",
    "Duet",
    "Punk Rock",
    "Drum Solo",
    "A Cappella",
    "Euro-House",
    "Dance Hall",
    "Goa",
    "Drum & Bass",
    "Club-House",
    "Hardcore",
    "Terror",
    "Indie",
    "BritPop",
    "Negerpunk",
    "Polsk Punk",
    "Beat",
    "Christian Gangsta Rap",
    "Heavy Metal",
    "Black Metal",
    "Crossover",
    "Contemporary Christian",
    "Christian Rock",
    "Merengue",
    "Salsa",
    "Thrash Metal",
    "Anime",
    "JPop",
    "Synthpop",
];

pub(super) fn read_id3v1(data: &[u8]) -> Option<Id3v1Tags> {
    if data.len() < 128 {
        return None;
    }
    let tail = &data[data.len() - 128..];
    if &tail[0..3] != b"TAG" {
        return None;
    }
    let latin = |bytes: &[u8]| -> Option<String> {
        let text: String = bytes
            .iter()
            .take_while(|&&b| b != 0)
            .map(|&b| b as char)
            .collect();
        let trimmed = text.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    };
    let year = latin(&tail[93..97])
        .and_then(|y| y.parse().ok())
        .unwrap_or(0);
    let track_number = if tail[125] == 0 && tail[126] != 0 {
        tail[126] as u32
    } else {
        0
    };
    let genre = ID3V1_GENRES.get(tail[127] as usize).map(|g| g.to_string());
    Some(Id3v1Tags {
        title: latin(&tail[3..33]),
        artist: latin(&tail[33..63]),
        album: latin(&tail[63..93]),
        year,
        track_number,
        genre,
    })
}

// ---------------------------------------------------------------- MP3 audio

pub(super) const MP3_BITRATES_V1_L3: &[u32] = &[
    0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
];
pub(super) const MP3_BITRATES_V2_L3: &[u32] = &[0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
pub(super) const MP3_SAMPLE_RATES: &[u32] = &[44100, 48000, 32000, 22050, 24000, 16000, 11025, 12000, 8000];

/// Parses the first MPEG frame header found in the audio data.
pub(super) fn parse_mpeg_frame(data: &[u8]) -> Option<(u32, u32, u32)> {
    let mut i = 0usize;
    while i + 4 <= data.len() {
        if data[i] == 0xFF && (data[i + 1] & 0xE0) == 0xE0 {
            let version_bits = (data[i + 1] >> 3) & 0x03;
            let layer_bits = (data[i + 1] >> 1) & 0x03;
            let bitrate_index = (data[i + 2] >> 4) & 0x0F;
            let rate_index = (data[i + 2] >> 2) & 0x03;
            if version_bits == 1
                || layer_bits == 0
                || bitrate_index == 0
                || bitrate_index == 15
                || rate_index == 3
            {
                i += 1;
                continue;
            }
            let sample_rate = match rate_index {
                0 => MP3_SAMPLE_RATES[0],
                1 => MP3_SAMPLE_RATES[1],
                2 => MP3_SAMPLE_RATES[2],
                _ => unreachable!(),
            } / match version_bits {
                0 => 2, // MPEG 2.5
                2 => 2, // MPEG 2
                _ => 1, // MPEG 1
            };
            let bitrate = match version_bits {
                3 => MP3_BITRATES_V1_L3[bitrate_index as usize],
                _ => MP3_BITRATES_V2_L3[bitrate_index as usize],
            };
            let samples_per_frame: u32 = match layer_bits {
                3 => 384,  // Layer I
                2 => 1152, // Layer II
                _ => match version_bits {
                    // Layer III
                    3 => 1152,
                    _ => 576,
                },
            };
            return Some((sample_rate, bitrate, samples_per_frame));
        }
        i += 1;
    }
    None
}

/// Finds a Xing/VBRI frame count in the first frame's side data.
pub(super) fn xing_frames(data: &[u8]) -> Option<u32> {
    for marker in [b"Xing".as_slice(), b"Info".as_slice()] {
        let pos = find_subslice(data, marker)?;
        if pos + 8 <= data.len() {
            let flags =
                u32::from_be_bytes([data[pos + 4], data[pos + 5], data[pos + 6], data[pos + 7]]);
            if flags & 0x01 != 0 && pos + 12 <= data.len() {
                let frames = u32::from_be_bytes([
                    data[pos + 8],
                    data[pos + 9],
                    data[pos + 10],
                    data[pos + 11],
                ]);
                return Some(frames);
            }
        }
    }
    // VBRI header (Fraunhofer) sits 32 bytes after the frame header.
    if let Some(pos) = find_subslice(data, b"VBRI") {
        if pos + 14 <= data.len() {
            let frames = u32::from_be_bytes([
                data[pos + 10],
                data[pos + 11],
                data[pos + 12],
                data[pos + 13],
            ]);
            if frames > 0 {
                return Some(frames);
            }
        }
    }
    None
}

pub(super) fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

pub(super) fn mp3_duration_and_bitrate_from(audio: &[u8]) -> (u64, u32) {
    let Some((sample_rate, bitrate, samples_per_frame)) = parse_mpeg_frame(audio) else {
        return (0, 0);
    };
    if let Some(frames) = xing_frames(&audio[..audio.len().min(4096)]) {
        let duration = (frames as u64 * samples_per_frame as u64 * 1000) / sample_rate as u64;
        return (duration, bitrate);
    }
    // CBR estimate over the audio payload.
    let duration = (audio.len() as u64 * 8) / (bitrate as u64 * 1000) * 1000;
    (duration, bitrate)
}

pub(super) fn mp3_duration_and_bitrate(path: &Path) -> (u64, u32) {
    let data = std::fs::read(path).unwrap_or_default();
    let consumed = scan_id3v2(&data).map(|(_, used)| used).unwrap_or(0);
    mp3_duration_and_bitrate_from(&data[consumed..])
}

pub(super) fn mp3_sample_rate(path: &Path) -> Option<u32> {
    let data = std::fs::read(path).ok()?;
    let consumed = scan_id3v2(&data).map(|(_, used)| used).unwrap_or(0);
    parse_mpeg_frame(&data[consumed..]).map(|(rate, _, _)| rate)
}

