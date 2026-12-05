use super::*;

// ======================================================================
// APEv2 writer (ape / wv / mpc)
// ======================================================================

pub(super) const APE_TAG_VERSION: u32 = 2000;
pub(super) const APE_TAG_HEADER_FLAGS: u32 = 0xA000_0000; // has footer + this is the header
pub(super) const APE_TAG_FOOTER_FLAGS: u32 = 0x8000_0000; // has a header

/// One raw APEv2 item: key + flags + raw value bytes. Untouched items
/// (including binary artwork items) are preserved verbatim.
pub(super) struct ApeItem {
    key: String,
    flags: u32,
    value: Vec<u8>,
}

/// Parses the existing APEv2 tag: (items, region start, region end) where the
/// region spans header (when present) + items + footer.
pub(super) fn parse_ape_tag(data: &[u8]) -> Option<(Vec<ApeItem>, usize, usize)> {
    let footer_pos = find_last_subslice(data, b"APETAGEX")?;
    if footer_pos + 32 > data.len() || footer_pos < 32 {
        return None;
    }
    let footer = &data[footer_pos..footer_pos + 32];
    let tag_size = u32::from_le_bytes([footer[12], footer[13], footer[14], footer[15]]) as usize;
    let item_count = u32::from_le_bytes([footer[16], footer[17], footer[18], footer[19]]) as usize;
    let has_header = footer[23] & 0x80 != 0;
    if tag_size < 32 || footer_pos + 32 < tag_size || tag_size > data.len() {
        return None;
    }
    let region_start = footer_pos + 32 - tag_size;
    // TagLib's tagSize field always counts the items plus the footer (or the
    // header on a headerless tag), so the items end at the footer and begin
    // right there — the header never sits inside the counted region.
    let items_start = region_start;
    // The replaced region spans the header (when present) + items + footer.
    let region_start = if has_header && region_start >= 32 {
        region_start - 32
    } else {
        region_start
    };
    let items_end = footer_pos;
    let mut items = Vec::new();
    let mut offset = items_start;
    for _ in 0..item_count {
        if offset + 8 > items_end {
            break;
        }
        let size = u32::from_le_bytes([
            data[offset], data[offset + 1], data[offset + 2], data[offset + 3],
        ]) as usize;
        let flags = u32::from_le_bytes([
            data[offset + 4], data[offset + 5], data[offset + 6], data[offset + 7],
        ]);
        offset += 8;
        if size > items_end.saturating_sub(offset) {
            break;
        }
        // Item size covers the key, its NUL terminator and the value.
        let key_end = data[offset..offset + size]
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(size);
        let value_start = offset + key_end + 1;
        if key_end == 0 || value_start > offset + size {
            offset += size;
            continue;
        }
        items.push(ApeItem {
            key: String::from_utf8_lossy(&data[offset..offset + key_end]).to_string(),
            flags,
            value: data[value_start..offset + size].to_vec(),
        });
        offset += size;
    }
    Some((items, region_start, footer_pos + 32))
}

pub(super) fn find_last_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).rposition(|window| window == needle)
}

/// (catalog key, canonical item key, every item key the reader maps to the
/// field — the removal list always includes the canonical key). Canonical
/// keys follow the reader's first-lookup order.
pub(super) const APE_ADDITIONAL_ALIASES: &[(&str, &str, &[&str])] = &[
    ("TITLE_SORT", "TITLE_SORT", &["TITLE_SORT", "TITLESORT", "SORTNAME", "Sort Title"]),
    ("SUBTITLE", "SUBTITLE", &["SUBTITLE", "Subtitle"]),
    ("DESCRIPTION", "DESCRIPTION", &["DESCRIPTION", "Description"]),
    ("ARTIST_SORT", "ARTIST_SORT", &["ARTIST_SORT", "ARTISTSORT", "SORTARTIST", "Sort Artist"]),
    ("ARTIST_ROLE", "ARTIST_ROLE", &["ARTIST_ROLE", "PERFORMER_ROLE"]),
    ("ALBUM_ARTIST_SORT", "ALBUM_ARTIST_SORT", &["ALBUM_ARTIST_SORT", "ALBUMARTISTSORT", "Sort Album Artist"]),
    ("COMPOSERS", "COMPOSER", &["COMPOSER", "COMPOSERS"]),
    ("COMPOSER_SORT", "COMPOSER_SORT", &["COMPOSER_SORT", "COMPOSERSORT", "Sort Composer"]),
    ("ALBUM_SORT", "ALBUM_SORT", &["ALBUM_SORT", "ALBUMSORT", "SORTALBUM", "Sort Album"]),
    ("COMMENT", "COMMENT", &["COMMENT"]),
    ("TRACK_COUNT", "TRACK_COUNT", &["TRACK_COUNT", "TRACKTOTAL", "TRACKCOUNT"]),
    ("DISC", "DISC", &["DISC", "DISCNUMBER"]),
    ("DISC_COUNT", "DISC_COUNT", &["DISC_COUNT", "DISCTOTAL", "DISCCOUNT"]),
    ("GROUPING", "GROUPING", &["GROUPING", "CONTENTGROUP"]),
    ("BPM", "BPM", &["BPM", "BEATSPERMINUTE"]),
    ("CONDUCTOR", "CONDUCTOR", &["CONDUCTOR"]),
    ("COPYRIGHT", "COPYRIGHT", &["COPYRIGHT"]),
    ("MUSICBRAINZ_ARTIST_ID", "MUSICBRAINZ_ARTIST_ID", &["MUSICBRAINZ_ARTIST_ID", "MusicBrainz Artist Id"]),
    ("MUSICBRAINZ_RELEASE_GROUP_ID", "MUSICBRAINZ_RELEASE_GROUP_ID", &["MUSICBRAINZ_RELEASE_GROUP_ID", "MusicBrainz Release Group Id"]),
    ("MUSICBRAINZ_RELEASE_ID", "MUSICBRAINZ_RELEASE_ID", &["MUSICBRAINZ_RELEASE_ID", "MusicBrainz Album Id"]),
    ("MUSICBRAINZ_RELEASE_ARTIST_ID", "MUSICBRAINZ_RELEASE_ARTIST_ID", &["MUSICBRAINZ_RELEASE_ARTIST_ID", "MusicBrainz Album Artist Id"]),
    ("MUSICBRAINZ_TRACK_ID", "MUSICBRAINZ_TRACK_ID", &["MUSICBRAINZ_TRACK_ID", "MusicBrainz Track Id"]),
    ("MUSICBRAINZ_DISC_ID", "MUSICBRAINZ_DISC_ID", &["MUSICBRAINZ_DISC_ID", "MusicBrainz Disc Id"]),
    ("MUSICIP_ID", "MUSICIP_ID", &["MUSICIP_ID", "MusicIP Id"]),
    ("AMAZON_ID", "AMAZON_ID", &["AMAZON_ID", "Amazon Id"]),
    ("MUSICBRAINZ_RELEASE_STATUS", "MUSICBRAINZ_RELEASE_STATUS", &["MUSICBRAINZ_RELEASE_STATUS", "MusicBrainz Album Status"]),
    ("MUSICBRAINZ_RELEASE_TYPE", "MUSICBRAINZ_RELEASE_TYPE", &["MUSICBRAINZ_RELEASE_TYPE", "MusicBrainz Album Type"]),
    ("MUSICBRAINZ_RELEASE_COUNTRY", "MUSICBRAINZ_RELEASE_COUNTRY", &["MUSICBRAINZ_RELEASE_COUNTRY", "MusicBrainz Album Release Country"]),
    ("DATE_TAGGED", "DATE_TAGGED", &["DATE_TAGGED"]),
    ("REPLAYGAIN_TRACK_GAIN", "REPLAYGAIN_TRACK_GAIN", &["REPLAYGAIN_TRACK_GAIN"]),
    ("REPLAYGAIN_TRACK_PEAK", "REPLAYGAIN_TRACK_PEAK", &["REPLAYGAIN_TRACK_PEAK"]),
    ("REPLAYGAIN_ALBUM_GAIN", "REPLAYGAIN_ALBUM_GAIN", &["REPLAYGAIN_ALBUM_GAIN"]),
    ("REPLAYGAIN_ALBUM_PEAK", "REPLAYGAIN_ALBUM_PEAK", &["REPLAYGAIN_ALBUM_PEAK"]),
    ("INITIAL_KEY", "INITIAL_KEY", &["INITIAL_KEY"]),
    ("REMIXED_BY", "REMIXED_BY", &["REMIXED_BY"]),
    ("PUBLISHER", "PUBLISHER", &["PUBLISHER"]),
    ("ISRC", "ISRC", &["ISRC"]),
];

/// Replaces the APEv2 tag region, keeping audio and any trailing ID3v1 tag.
pub(super) fn rewrite_ape_tag(data: &[u8], plan: &EditPlan) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let (items, region_start, region_end) =
        parse_ape_tag(data).unwrap_or((Vec::new(), data.len(), data.len()));

    // Desired items: (key, values); an empty value list removes the key.
    let mut desired: Vec<(String, Vec<String>)> = Vec::new();
    if let Some(title) = plan.title.as_ref() {
        desired.push(("Title".to_string(), vec![title.clone()]));
    }
    if let Some(artists) = plan.artists.as_ref() {
        desired.push(("Artist".to_string(), artists.clone()));
    }
    if let Some(album) = plan.album.as_ref() {
        desired.push(("Album".to_string(), vec![album.clone()]));
    }
    if let Some(album_artists) = plan.album_artists.as_ref() {
        desired.push(("Album Artist".to_string(), album_artists.clone()));
    }
    if let Some(genres) = plan.genres.as_ref() {
        desired.push(("Genre".to_string(), genres.clone()));
    }
    if plan.year.is_some() {
        let year = plan.year.filter(|y| *y > 0).map(|y| y.to_string()).unwrap_or_default();
        desired.push(("Year".to_string(), vec![year]));
    }
    if plan.track.is_some() {
        let track = plan.track.filter(|t| *t > 0).map(|t| t.to_string()).unwrap_or_default();
        desired.push(("Track".to_string(), vec![track]));
    }
    if let Some(lyrics) = plan.lyrics.as_ref() {
        desired.push(("Lyrics".to_string(), vec![lyrics.trim().to_string()]));
    }
    for (key, canonical, names) in APE_ADDITIONAL_ALIASES {
        let Some(values) = additional_values(plan, key) else {
            continue;
        };
        desired.push((canonical.to_string(), values));
        // Alias keys are cleared whenever their field is edited.
        for name in names.iter() {
            if !name.eq_ignore_ascii_case(canonical) {
                desired.push((name.to_string(), Vec::new()));
            }
        }
    }
    if let Some(custom) = plan.custom.as_ref() {
        for (key, value) in custom {
            desired.push((key.clone(), split_values(value)));
        }
    }

    // Existing items survive unless their key is rewritten or cleared.
    let edited: Vec<&String> = desired.iter().map(|(key, _)| key).collect();
    let kept: Vec<&ApeItem> = items
        .iter()
        .filter(|item| !edited.iter().any(|key| key.eq_ignore_ascii_case(&item.key)))
        .collect();
    let written: Vec<(String, Vec<String>)> = desired
        .into_iter()
        .filter(|(_, values)| values.iter().any(|v| !v.is_empty()))
        .collect();

    if kept.is_empty() && written.is_empty() {
        if region_start >= data.len() {
            // Nothing existed and nothing to write: leave the file unchanged.
            return Ok(data.to_vec());
        }
        // Every item was cleared: drop the tag region entirely.
        let mut out = data[..region_start].to_vec();
        out.extend_from_slice(&data[region_end..]);
        return Ok(out);
    }

    // A fresh tag goes before a trailing ID3v1 block (TagLib keeps it last).
    let (audio_end, tail): (usize, &[u8]) = if region_start >= data.len() {
        let insert_at = if data.len() >= 128 && &data[data.len() - 128..data.len() - 125] == b"TAG" {
            data.len() - 128
        } else {
            data.len()
        };
        (insert_at, &data[insert_at..])
    } else {
        (region_start, &data[region_end..])
    };

    let mut out = Vec::with_capacity(data.len() + 128);
    out.extend_from_slice(&data[..audio_end]);
    out.extend_from_slice(&render_ape_tag(&kept, &written));
    out.extend_from_slice(tail);
    Ok(out)
}

/// Renders header + items + footer; `tag_size` covers items + footer.
pub(super) fn render_ape_tag(kept: &[&ApeItem], written: &[(String, Vec<String>)]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut count = 0u32;
    for item in kept {
        render_ape_item(&mut body, &item.key, item.flags, &item.value);
        count += 1;
    }
    for (key, values) in written {
        let joined = values.join("\u{0}");
        render_ape_item(&mut body, key, 0, joined.as_bytes());
        count += 1;
    }
    let tag_size = (body.len() + 32) as u32;
    let mut out = Vec::with_capacity(body.len() + 64);
    // Header: has footer + this is the header.
    out.extend_from_slice(b"APETAGEX");
    out.extend_from_slice(&APE_TAG_VERSION.to_le_bytes());
    out.extend_from_slice(&tag_size.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&APE_TAG_HEADER_FLAGS.to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    out.extend_from_slice(&body);
    // Footer: has a header.
    out.extend_from_slice(b"APETAGEX");
    out.extend_from_slice(&APE_TAG_VERSION.to_le_bytes());
    out.extend_from_slice(&tag_size.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&APE_TAG_FOOTER_FLAGS.to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    out
}

pub(super) fn render_ape_item(out: &mut Vec<u8>, key: &str, flags: u32, value: &[u8]) {
    // Size covers the key, its NUL terminator and the value.
    out.extend_from_slice(&((key.len() + 1 + value.len()) as u32).to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(key.as_bytes());
    out.push(0);
    out.extend_from_slice(value);
}

