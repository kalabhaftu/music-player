use super::*;

// ======================================================================
// ASF writer (.wma)
// ======================================================================

pub(super) const ASF_HEADER_GUID: [u8; 16] = [
    0x30, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C,
];
pub(super) const ASF_CONTENT_DESCRIPTION_GUID: [u8; 16] = [
    0x33, 0x26, 0xB2, 0x75, 0x8E, 0x66, 0xCF, 0x11, 0xA6, 0xD9, 0x00, 0xAA, 0x00, 0x62, 0xCE, 0x6C,
];
pub(super) const ASF_EXTENDED_CONTENT_GUID: [u8; 16] = [
    0x40, 0xA4, 0xD0, 0xD2, 0x07, 0xE3, 0xD2, 0x11, 0x97, 0xF0, 0x00, 0xA0, 0xC9, 0x5E, 0xA8, 0x50,
];

/// Canonical descriptor names for the additional fields (reader-mapped names
/// first; unmapped fields fall back to the verbatim catalog key).
pub(super) const ASF_ADDITIONAL_NAMES: &[(&str, &str)] = &[
    ("TITLE_SORT", "WM/TitleSort"),
    ("SUBTITLE", "WM/SubTitle"),
    ("DESCRIPTION", "WM/Description"),
    ("ARTIST_SORT", "WM/ArtistSort"),
    ("ALBUM_ARTIST_SORT", "WM/AlbumArtistSort"),
    ("COMPOSERS", "WM/Composers"),
    ("COMPOSER_SORT", "WM/ComposerSort"),
    ("ALBUM_SORT", "WM/AlbumSort"),
    ("COMMENT", "WM/Comment"),
    ("TRACK_COUNT", "WM/TrackCount"),
    ("DISC", "WM/PartOfSet"),
    ("GROUPING", "WM/ContentGroupDescription"),
    ("BPM", "WM/BeatsPerMinute"),
    ("CONDUCTOR", "WM/Conductor"),
    ("COPYRIGHT", "WM/Copyright"),
    ("MUSICBRAINZ_ARTIST_ID", "MusicBrainz/Artist Id"),
    ("MUSICBRAINZ_RELEASE_GROUP_ID", "MusicBrainz/Release Group Id"),
    ("MUSICBRAINZ_RELEASE_ID", "MusicBrainz/Album Id"),
    ("MUSICBRAINZ_RELEASE_ARTIST_ID", "MusicBrainz/Album Artist Id"),
    ("MUSICBRAINZ_TRACK_ID", "MusicBrainz/Track Id"),
    ("MUSICBRAINZ_DISC_ID", "MusicBrainz/Disc Id"),
    ("MUSICBRAINZ_RELEASE_STATUS", "MusicBrainz/Album Status"),
    ("MUSICBRAINZ_RELEASE_TYPE", "MusicBrainz/Album Type"),
    ("MUSICBRAINZ_RELEASE_COUNTRY", "MusicBrainz/Album Release Country"),
    ("INITIAL_KEY", "WM/InitialKey"),
    ("REMIXED_BY", "WM/ModifiedBy"),
    ("PUBLISHER", "WM/Publisher"),
    ("ISRC", "WM/ISRC"),
];

/// Encodes a UTF-16LE string without BOM, NUL-terminated.
pub(super) fn asf_wide_string(value: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(value.len() * 2 + 2);
    for unit in value.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes
}

/// The five Content Description strings (title/author/copyright/desc/rating).
pub(super) fn parse_asf_content_description(body: &[u8]) -> [String; 5] {
    let mut texts: [String; 5] = Default::default();
    if body.len() < 10 {
        return texts;
    }
    let lens: Vec<usize> = (0..5)
        .map(|i| u16::from_le_bytes([body[i * 2], body[i * 2 + 1]]) as usize)
        .collect();
    let mut cursor = 10usize;
    for (index, len) in lens.iter().enumerate() {
        if cursor + len <= body.len() {
            texts[index] = decode_utf16le(&body[cursor..cursor + len]);
        }
        cursor += len;
    }
    texts
}

pub(super) fn decode_utf16le(bytes: &[u8]) -> String {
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

/// One Extended Content Description descriptor (raw value bytes preserved).
pub(super) struct AsfDescriptor {
    name: String,
    value_type: u16,
    value: Vec<u8>,
}

pub(super) fn parse_asf_extended_content(body: &[u8]) -> Vec<AsfDescriptor> {
    let mut descriptors = Vec::new();
    if body.len() < 2 {
        return descriptors;
    }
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
        let name = decode_utf16le(&body[cursor..cursor + name_len]);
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
        descriptors.push(AsfDescriptor {
            name,
            value_type,
            value: body[cursor..cursor + value_len].to_vec(),
        });
        cursor += value_len;
    }
    descriptors
}

/// Rebuilds the ASF header objects: Content Description (title/author) and
/// Extended Content Description (everything else). Stream data stays raw.
/// Descriptor names that are standard tags rather than custom fields (the
/// C# CommonFields entries that exist as ASF descriptors): the basic WM/*
/// names plus every additional-field alias.
pub(super) fn is_asf_common_descriptor_name(name: &str) -> bool {
    const STANDARD: &[&str] = &[
        "WM/Title",
        "WM/Author",
        "WM/AlbumTitle",
        "WM/AlbumArtist",
        "WM/Genre",
        "WM/Year",
        "WM/TrackNumber",
        "WM/Lyrics",
        "WM/Picture",
    ];
    STANDARD.iter().any(|item| item.eq_ignore_ascii_case(name))
        || ASF_ADDITIONAL_NAMES
            .iter()
            .any(|(_, alias)| alias.eq_ignore_ascii_case(name))
}

pub(super) fn rewrite_asf(data: &[u8], plan: &EditPlan) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if data.len() < 30 || data[0..16] != ASF_HEADER_GUID {
        return Err("Invalid ASF file.".into());
    }
    let header_size = u64::from_le_bytes([
        data[16], data[17], data[18], data[19], data[20], data[21], data[22], data[23],
    ]);
    let end = (header_size as usize).min(data.len());
    if end < 30 {
        return Err("Invalid ASF file.".into());
    }

    let mut objects: Vec<([u8; 16], Vec<u8>)> = Vec::new();
    let mut offset = 30usize;
    while offset + 24 <= end {
        let guid: [u8; 16] = data[offset..offset + 16]
            .try_into()
            .map_err(|_| "Invalid ASF file.")?;
        let size = u64::from_le_bytes([
            data[offset + 16], data[offset + 17], data[offset + 18], data[offset + 19],
            data[offset + 20], data[offset + 21], data[offset + 22], data[offset + 23],
        ]) as usize;
        if size < 24 || offset + size > end {
            break;
        }
        objects.push((guid, data[offset + 24..offset + size].to_vec()));
        offset += size;
    }
    let trailing = data[end.min(data.len())..].to_vec();

    // Content Description: replace title/author, keep the rest.
    let cd_edited = plan.title.is_some() || plan.artists.is_some();
    let mut cd_text: [String; 5] = Default::default();

    // Extended Content Description: rebuild the unicode descriptors.
    let mut ecd: Vec<AsfDescriptor> = Vec::new();
    let mut has_cd = false;
    let mut has_ecd = false;
    for (guid, body) in &objects {
        if *guid == ASF_CONTENT_DESCRIPTION_GUID {
            has_cd = true;
            cd_text = parse_asf_content_description(body);
        } else if *guid == ASF_EXTENDED_CONTENT_GUID {
            has_ecd = true;
            ecd = parse_asf_extended_content(body);
        }
    }

    // Names whose unicode descriptors get replaced by this edit.
    let standard_edited_names: Vec<&str> = {
        let mut names: Vec<&str> = Vec::new();
        if plan.album.is_some() {
            names.push("WM/AlbumTitle");
        }
        if plan.album_artists.is_some() {
            names.push("WM/AlbumArtist");
        }
        if plan.genres.is_some() {
            names.push("WM/Genre");
        }
        if plan.year.is_some() {
            names.push("WM/Year");
        }
        if plan.track.is_some() {
            names.push("WM/TrackNumber");
        }
        if plan.lyrics.is_some() {
            names.push("WM/Lyrics");
        }
        names
    };
    let additional_edited: Vec<(String, Vec<String>)> = additional_name_values(plan);
    let custom_edited: Vec<(String, Vec<String>)> = plan
        .custom
        .as_ref()
        .map(|custom| {
            custom
                .iter()
                .map(|(key, value)| (key.clone(), split_values(value)))
                .collect()
        })
        .unwrap_or_default();
    // C# ApplyCustomFields reuses the existing descriptor's name casing when
    // the desired key matches one already in the file.
    let custom_edited: Vec<(String, Vec<String>)> = custom_edited
        .into_iter()
        .map(|(key, values)| {
            let stored = ecd
                .iter()
                .find(|descriptor| {
                    descriptor.value_type == 0 && descriptor.name.eq_ignore_ascii_case(&key)
                })
                .map(|descriptor| descriptor.name.clone())
                .unwrap_or(key);
            (stored, values)
        })
        .collect();
    // Custom reconcile: when custom fields are part of this edit, every
    // existing non-common unicode descriptor whose name is not in the
    // desired set is removed (C# ApplyCustomFields' removal loop).
    let custom_removed: Vec<String> = plan
        .custom
        .as_ref()
        .map(|desired| {
            ecd.iter()
                .filter(|descriptor| {
                    descriptor.value_type == 0
                        && !is_asf_common_descriptor_name(&descriptor.name)
                        && !desired
                            .keys()
                            .any(|key| key.eq_ignore_ascii_case(&descriptor.name))
                })
                .map(|descriptor| descriptor.name.clone())
                .collect()
        })
        .unwrap_or_default();

    let mut edited_names: Vec<String> = standard_edited_names
        .iter()
        .map(|name| name.to_string())
        .collect();
    for (name, _) in additional_edited.iter().chain(custom_edited.iter()) {
        edited_names.push(name.clone());
    }

    // Keep non-unicode descriptors verbatim (WM/Picture etc.), plus unicode
    // descriptors this edit does not touch.
    let mut kept: Vec<AsfDescriptor> = Vec::new();
    for descriptor in ecd {
        if descriptor.value_type == 0
            && (edited_names
                .iter()
                .chain(custom_removed.iter())
                .any(|name| name.eq_ignore_ascii_case(&descriptor.name)))
        {
            continue;
        }
        kept.push(descriptor);
    }

    let write_descriptor = |values: &[String], name: &str| -> Option<AsfDescriptor> {
        let joined = values.join("; ");
        if joined.is_empty() {
            return None;
        }
        Some(AsfDescriptor {
            name: name.to_string(),
            value_type: 0,
            value: asf_wide_string(&joined),
        })
    };

    for name in standard_edited_names {
        let values: Vec<String> = match name {
            "WM/AlbumTitle" => plan.album.as_ref().map(|v| vec![v.clone()]).unwrap_or_default(),
            "WM/AlbumArtist" => plan.album_artists.clone().unwrap_or_default(),
            "WM/Genre" => plan.genres.clone().unwrap_or_default(),
            "WM/Year" => plan.year.map(|y| y.to_string()).map(|y| vec![y]).unwrap_or_default(),
            "WM/TrackNumber" => plan.track.map(|t| t.to_string()).map(|t| vec![t]).unwrap_or_default(),
            "WM/Lyrics" => plan.lyrics.as_ref().map(|l| vec![l.trim().to_string()]).unwrap_or_default(),
            _ => Vec::new(),
        };
        if let Some(descriptor) = write_descriptor(&values, name) {
            kept.push(descriptor);
        }
    }
    for (name, values) in additional_edited.iter().chain(custom_edited.iter()) {
        if let Some(descriptor) = write_descriptor(values, name) {
            kept.push(descriptor);
        }
    }

    if cd_edited {
        if let Some(title) = plan.title.as_ref() {
            cd_text[0] = title.clone();
        }
        if let Some(artists) = plan.artists.as_ref() {
            cd_text[1] = artists.join("; ");
        }
    }
    let cd_body = if has_cd || cd_edited {
        render_asf_content_description(&cd_text)
    } else {
        Vec::new()
    };
    let ecd_body = if has_ecd || !kept.is_empty() || has_cd {
        render_asf_extended_content(&kept)
    } else {
        Vec::new()
    };

    // Reassemble the header objects. Bytes 24..30 of the header preamble are
    // reserved and preserved; the header size excludes the trailing data.
    let mut out = Vec::with_capacity(data.len());
    out.extend_from_slice(&ASF_HEADER_GUID);
    out.extend_from_slice(&0u64.to_le_bytes()); // size patched below
    out.extend_from_slice(&data[24..30]);
    let mut wrote_cd = false;
    let mut wrote_ecd = false;
    for (guid, body) in &objects {
        if *guid == ASF_CONTENT_DESCRIPTION_GUID {
            push_asf_object(&mut out, guid, &cd_body);
            wrote_cd = true;
            continue;
        }
        if *guid == ASF_EXTENDED_CONTENT_GUID {
            push_asf_object(&mut out, guid, &ecd_body);
            wrote_ecd = true;
            continue;
        }
        push_asf_object(&mut out, guid, body);
    }
    // Insert objects the file lacked (readers accept any object order).
    if !wrote_cd && cd_edited {
        push_asf_object(&mut out, &ASF_CONTENT_DESCRIPTION_GUID, &cd_body);
    }
    if !wrote_ecd && !kept.is_empty() {
        push_asf_object(&mut out, &ASF_EXTENDED_CONTENT_GUID, &ecd_body);
    }
    let header_size = out.len() as u64;
    out.extend_from_slice(&trailing);
    out[16..24].copy_from_slice(&header_size.to_le_bytes());
    Ok(out)
}

pub(super) fn push_asf_object(out: &mut Vec<u8>, guid: &[u8; 16], body: &[u8]) {
    out.extend_from_slice(guid);
    out.extend_from_slice(&((body.len() + 24) as u64).to_le_bytes());
    out.extend_from_slice(body);
}

pub(super) fn render_asf_content_description(texts: &[String; 5]) -> Vec<u8> {
    let encoded: Vec<Vec<u8>> = texts.iter().map(|text| asf_wide_string(text)).collect();
    let mut body = Vec::new();
    for part in &encoded {
        body.extend_from_slice(&((part.len()) as u16).to_le_bytes());
    }
    for part in &encoded {
        body.extend_from_slice(part);
    }
    body
}

pub(super) fn render_asf_extended_content(descriptors: &[AsfDescriptor]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&(descriptors.len() as u16).to_le_bytes());
    for descriptor in descriptors {
        let name = asf_wide_string(&descriptor.name);
        body.extend_from_slice(&((name.len()) as u16).to_le_bytes());
        body.extend_from_slice(&name);
        body.extend_from_slice(&descriptor.value_type.to_le_bytes());
        body.extend_from_slice(&((descriptor.value.len()) as u16).to_le_bytes());
        body.extend_from_slice(&descriptor.value);
    }
    body
}

/// Resolves an additional field's desired values (None = untouched).
pub(super) fn additional_values(plan: &EditPlan, key: &str) -> Option<Vec<String>> {
    if key == "DATE_TAGGED" {
        return plan.date_tagged.as_ref().map(|v| vec![v.clone()]);
    }
    if let Some(value) = plan.strings.get(key) {
        return Some(vec![value.clone()]);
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

/// Resolves every edited additional field to its canonical ASF descriptor
/// name and values (unmapped keys use the verbatim catalog key).
pub(super) fn additional_name_values(plan: &EditPlan) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();
    for (key, _) in ADDITIONAL_STANDARD_FIELDS {
        let Some(values) = additional_values(plan, key) else {
            continue;
        };
        let name = ASF_ADDITIONAL_NAMES
            .iter()
            .find(|(k, _)| *k == *key)
            .map(|(_, name)| *name)
            .unwrap_or(key);
        out.push((name.to_string(), values));
    }
    out
}

