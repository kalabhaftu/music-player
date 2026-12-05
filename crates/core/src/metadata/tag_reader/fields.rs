use super::*;

// ======================================================================
// Custom + additional standard tag fields (TagEditor.cs read surface)
// ======================================================================

pub const ADDITIONAL_STANDARD_FIELDS: &[(&str, &str)] = &[
    ("TITLE_SORT", "Title sort"),
    ("SUBTITLE", "Subtitle"),
    ("DESCRIPTION", "Description"),
    ("ARTIST_SORT", "Artist sort"),
    ("ARTIST_ROLE", "Artist role / instruments"),
    ("ALBUM_ARTIST_SORT", "Album artist sort"),
    ("COMPOSERS", "Composers"),
    ("COMPOSER_SORT", "Composer sort"),
    ("ALBUM_SORT", "Album sort"),
    ("COMMENT", "Comment"),
    ("TRACK_COUNT", "Track count"),
    ("DISC", "Disc number"),
    ("DISC_COUNT", "Disc count"),
    ("GROUPING", "Grouping"),
    ("BPM", "Beats per minute"),
    ("CONDUCTOR", "Conductor"),
    ("COPYRIGHT", "Copyright"),
    ("MUSICBRAINZ_ARTIST_ID", "MusicBrainz artist ID"),
    (
        "MUSICBRAINZ_RELEASE_GROUP_ID",
        "MusicBrainz release group ID",
    ),
    ("MUSICBRAINZ_RELEASE_ID", "MusicBrainz release ID"),
    (
        "MUSICBRAINZ_RELEASE_ARTIST_ID",
        "MusicBrainz release artist ID",
    ),
    ("MUSICBRAINZ_TRACK_ID", "MusicBrainz track ID"),
    ("MUSICBRAINZ_DISC_ID", "MusicBrainz disc ID"),
    ("MUSICIP_ID", "MusicIP ID"),
    ("AMAZON_ID", "Amazon ID"),
    ("MUSICBRAINZ_RELEASE_STATUS", "Release status"),
    ("MUSICBRAINZ_RELEASE_TYPE", "Release type"),
    ("MUSICBRAINZ_RELEASE_COUNTRY", "Release country"),
    ("DATE_TAGGED", "Date tagged (ISO 8601)"),
    ("REPLAYGAIN_TRACK_GAIN", "ReplayGain track gain (dB)"),
    ("REPLAYGAIN_TRACK_PEAK", "ReplayGain track peak"),
    ("REPLAYGAIN_ALBUM_GAIN", "ReplayGain album gain (dB)"),
    ("REPLAYGAIN_ALBUM_PEAK", "ReplayGain album peak"),
    ("INITIAL_KEY", "Initial key"),
    ("REMIXED_BY", "Remixed by"),
    ("PUBLISHER", "Publisher"),
    ("ISRC", "ISRC"),
];

/// Field names that are edited by the standard tag surface (CommonFields set).
pub const COMMON_FIELDS: &[&str] = &[
    "TITLE",
    "ARTIST",
    "ALBUM",
    "ALBUMARTIST",
    "ALBUM ARTIST",
    "GENRE",
    "DATE",
    "YEAR",
    "TRACK",
    "TRACKNUMBER",
    "LYRICS",
    "COVERART",
    "METADATA_BLOCK_PICTURE",
    "WM/TITLE",
    "WM/AUTHOR",
    "WM/ALBUMTITLE",
    "WM/ALBUMARTIST",
    "WM/GENRE",
    "WM/YEAR",
    "WM/TRACKNUMBER",
    "WM/LYRICS",
    "WM/PICTURE",
    "ALBUM ARTIST",
    "TRACK",
    "TITLE_SORT",
    "TITLESORT",
    "SORTNAME",
    "SUBTITLE",
    "DESCRIPTION",
    "ARTIST_SORT",
    "ARTISTSORT",
    "SORTARTIST",
    "ARTIST_ROLE",
    "PERFORMER_ROLE",
    "ALBUM_ARTIST_SORT",
    "ALBUMARTISTSORT",
    "COMPOSER",
    "COMPOSERS",
    "COMPOSER_SORT",
    "COMPOSERSORT",
    "ALBUM_SORT",
    "SORTALBUM",
    "COMMENT",
    "TRACKCOUNT",
    "TRACKTOTAL",
    "TOTALTRACKS",
    "DISC",
    "DISCNUMBER",
    "DISCCOUNT",
    "DISCTOTAL",
    "TOTALDISCS",
    "GROUPING",
    "CONTENTGROUP",
    "BPM",
    "BEATSPERMINUTE",
    "CONDUCTOR",
    "COPYRIGHT",
    "DATE_TAGGED",
    "MUSICBRAINZ_ARTIST_ID",
    "MUSICBRAINZ_RELEASE_GROUP_ID",
    "MUSICBRAINZ_RELEASE_ID",
    "MUSICBRAINZ_RELEASE_ARTIST_ID",
    "MUSICBRAINZ_TRACK_ID",
    "MUSICBRAINZ_DISC_ID",
    "MUSICIP_ID",
    "AMAZON_ID",
    "MUSICBRAINZ_RELEASE_STATUS",
    "MUSICBRAINZ_RELEASE_TYPE",
    "MUSICBRAINZ_RELEASE_COUNTRY",
    "REPLAYGAIN_TRACK_GAIN",
    "REPLAYGAIN_TRACK_PEAK",
    "REPLAYGAIN_ALBUM_GAIN",
    "REPLAYGAIN_ALBUM_PEAK",
    "INITIAL_KEY",
    "REMIXED_BY",
    "PUBLISHER",
    "ISRC",
    "WM/TITLESORT",
    "WM/SUBTITLE",
    "WM/DESCRIPTION",
    "WM/ARTISTSORT",
    "WM/ALBUMARTISTSORT",
    "WM/COMPOSERS",
    "WM/COMPOSERSORT",
    "WM/ALBUMSORT",
    "WM/COMMENT",
    "WM/TRACKCOUNT",
    "WM/PARTOFSET",
    "WM/BEATSPERMINUTE",
    "WM/CONDUCTOR",
    "WM/COPYRIGHT",
    "WM/PUBLISHER",
    "WM/ISRC",
    "WM/INITIALKEY",
    "WM/MODIFIEDBY",
    "MUSICBRAINZ/ARTIST ID",
    "MUSICBRAINZ/RELEASE GROUP ID",
    "MUSICBRAINZ/ALBUM ID",
    "MUSICBRAINZ/ALBUM ARTIST ID",
    "MUSICBRAINZ/TRACK ID",
    "MUSICBRAINZ/DISC ID",
    "MUSICBRAINZ/ALBUM STATUS",
    "MUSICBRAINZ/ALBUM TYPE",
    "MUSICBRAINZ/ALBUM RELEASE COUNTRY",
    "MUSICBRAINZ ARTIST ID",
    "MUSICBRAINZ RELEASE GROUP ID",
    "MUSICBRAINZ ALBUM ID",
    "MUSICBRAINZ ALBUM ARTIST ID",
    "MUSICBRAINZ TRACK ID",
    "MUSICBRAINZ DISC ID",
    "MUSICBRAINZ ALBUM STATUS",
    "MUSICBRAINZ ALBUM TYPE",
    "MUSICBRAINZ ALBUM RELEASE COUNTRY",
];

pub fn is_common_field(key: &str) -> bool {
    COMMON_FIELDS.iter().any(|f| f.eq_ignore_ascii_case(key))
}

pub(super) const COMMON_ID3_FRAMES: &[&str] = &[
    "TIT2", "TPE1", "TALB", "TPE2", "TCON", "TYER", "TDRC", "TRCK", "TSOT", "TIT3", "TIT1", "TSOP",
    "TMCL", "TIPL", "TCOM", "TSOC", "TSO2", "TSOA", "TPOS", "TBPM", "TPE3", "TCOP", "TKEY", "TPE4",
    "TPUB", "TSRC",
];

pub(super) fn is_common_id3_frame(id: &str) -> bool {
    COMMON_ID3_FRAMES.iter().any(|f| f.eq_ignore_ascii_case(id))
}

/// `TagEditor.CustomFieldFormat` port.
pub fn custom_field_format(path: &Path) -> Option<&'static str> {
    match file_ext(path).as_str() {
        "flac" | "ogg" | "oga" | "opus" => Some("Xiph/Vorbis comments"),
        "wma" => Some("ASF descriptors"),
        "ape" | "wv" | "mpc" => Some("APEv2 items"),
        "mp3" | "wav" | "wave" | "aif" | "aiff" | "aac" | "tta" | "dsf" | "dff" => {
            Some("ID3v2 text frames and user text")
        }
        _ => None,
    }
}

/// The custom (non-standard) tag fields stored in the file.
pub fn read_custom_fields(path: &Path) -> BTreeMap<String, String> {
    let data = std::fs::read(path).unwrap_or_default();
    let mut out = BTreeMap::new();
    match file_ext(path).as_str() {
        "flac" => {
            if let Some((comments, _)) = flac_comments(&data) {
                for (key, values) in comments {
                    if !is_common_field(&key) {
                        out.insert(key, join_values(&values).unwrap_or_default());
                    }
                }
            }
        }
        "ogg" | "oga" | "opus" => {
            let (comments, _) = ogg_comments_and_rate(&data);
            for (key, values) in comments {
                if !is_common_field(&key) {
                    out.insert(key, join_values(&values).unwrap_or_default());
                }
            }
        }
        "wma" => {
            if let Some((view, _)) = parse_asf(&data) {
                for (name, value) in view.extended {
                    if !is_common_field(&name) && !value.trim().is_empty() {
                        out.insert(name, value);
                    }
                }
            }
        }
        "ape" | "wv" | "mpc" => {
            for (key, values) in parse_ape_items(&data) {
                if !is_common_field(&key) {
                    out.insert(key, join_values(&values).unwrap_or_default());
                }
            }
        }
        "mp3" | "wav" | "wave" | "aif" | "aiff" | "aac" | "tta" | "dsf" | "dff" => {
            if let Some((view, _)) = id3_tag_payload(&data, path) {
                for (description, values) in &view.user_text {
                    if !description.trim().is_empty() {
                        out.insert(description.clone(), join_values(values).unwrap_or_default());
                    }
                }
                for (id, values) in &view.text {
                    if !is_common_id3_frame(id) && !values.is_empty() {
                        out.insert(
                            format!("ID3:{}", id),
                            join_values(values).unwrap_or_default(),
                        );
                    }
                }
            }
        }
        _ => {}
    }
    out
}

/// Locates the ID3v2 payload bytes for a container (returns payload view + position).
pub(super) fn id3_tag_payload<'a>(data: &'a [u8], path: &Path) -> Option<(Id3View, usize)> {
    let ext = file_ext(path);
    match ext.as_str() {
        "wav" | "wave" => {
            let mut offset = 12usize;
            while offset + 8 <= data.len() {
                let chunk = &data[offset..offset + 4];
                let size = u32::from_le_bytes([
                    data[offset + 4],
                    data[offset + 5],
                    data[offset + 6],
                    data[offset + 7],
                ]) as usize;
                if offset + 8 + size > data.len() {
                    break;
                }
                if chunk == b"ID3 " || chunk == b"id3 " {
                    return scan_id3v2(&data[offset + 8..offset + 8 + size])
                        .map(|(v, u)| (v, offset + 8 + u));
                }
                offset += 8 + size + (size & 1);
            }
            None
        }
        "aif" | "aiff" => {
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
                if chunk == b"ID3 " || chunk == b"id3 " {
                    return scan_id3v2(&data[offset + 8..offset + 8 + size])
                        .map(|(v, u)| (v, offset + 8 + u));
                }
                offset += 8 + size + (size & 1);
            }
            None
        }
        "dsf" => {
            let metadata_ptr = u64::from_le_bytes([
                data[20], data[21], data[22], data[23], data[24], data[25], data[26], data[27],
            ]) as usize;
            if metadata_ptr > 0 && metadata_ptr < data.len() {
                return scan_id3v2(&data[metadata_ptr..]).map(|(v, u)| (v, metadata_ptr + u));
            }
            None
        }
        "dff" => crate::metadata::dff_id3_payload(data).map(|(start, len)| {
            let (view, used) = scan_id3v2(&data[start..start + len]).unwrap_or_default();
            (view, used)
        }),
        _ => scan_id3v2(data).map(|(v, used)| (v, used)),
    }
}

pub(super) fn flac_comments(data: &[u8]) -> Option<(Vec<(String, Vec<String>)>, u32)> {
    if data.len() < 8 || &data[0..4] != b"fLaC" {
        return None;
    }
    let mut offset = 4usize;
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
        if block_type == 4 {
            return Some((parse_vorbis_comments(&data[offset..offset + block_len]), 0));
        }
        offset += block_len;
        if is_last {
            break;
        }
    }
    None
}

/// `TagEditor.ReadAdditionalStandardFields` port: every catalog key, "" default.
pub fn read_additional_standard_fields(path: &Path) -> BTreeMap<String, String> {
    let data = std::fs::read(path).unwrap_or_default();
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    for (key, _) in ADDITIONAL_STANDARD_FIELDS {
        out.insert(key.to_string(), String::new());
    }
    let ext = file_ext(path);
    match ext.as_str() {
        "flac" => {
            if let Some((comments, _)) = flac_comments(&data) {
                apply_xiph_additional(&comments, &mut out);
            }
        }
        "ogg" | "oga" | "opus" => {
            let (comments, _) = ogg_comments_and_rate(&data);
            apply_xiph_additional(&comments, &mut out);
        }
        "wma" => {
            if let Some((view, _)) = parse_asf(&data) {
                apply_asf_additional(&view, &mut out);
            }
        }
        "ape" | "wv" | "mpc" => {
            let items = parse_ape_items(&data);
            apply_ape_additional(&items, &mut out);
        }
        "m4a" | "mp4" | "m4b" => {
            if let Some((values, _)) = mp4_ilst_values(&data) {
                apply_mp4_additional(&values, &mut out);
            }
        }
        "mp3" | "wav" | "wave" | "aif" | "aiff" | "aac" | "tta" | "dsf" | "dff" => {
            if let Some((view, _)) = id3_tag_payload(&data, path) {
                apply_id3_additional(&view, &mut out);
            }
        }
        _ => {}
    }
    out
}

pub(super) fn lookup_any(comments: &[(String, Vec<String>)], keys: &[&str]) -> Vec<String> {
    keys.iter()
        .find_map(|key| {
            comments
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.clone())
        })
        .unwrap_or_default()
}

/// Inserts a non-empty value under `key` (defaults stay "").
pub(super) fn put(out: &mut BTreeMap<String, String>, key: &str, value: Option<String>) {
    if let Some(value) = value.filter(|v| !v.trim().is_empty()) {
        out.insert(key.to_string(), value);
    }
}

pub(super) fn apply_xiph_additional(comments: &[(String, Vec<String>)], out: &mut BTreeMap<String, String>) {
    put(
        out,
        "TITLE_SORT",
        join_values(&lookup_any(
            comments,
            &["TITLESORT", "TITLE_SORT", "SORTNAME"],
        )),
    );
    put(
        out,
        "SUBTITLE",
        join_values(&lookup_any(comments, &["SUBTITLE"])),
    );
    put(
        out,
        "DESCRIPTION",
        join_values(&lookup_any(comments, &["DESCRIPTION"])),
    );
    put(
        out,
        "ARTIST_SORT",
        join_values(&lookup_any(
            comments,
            &["ARTISTSORT", "ARTIST_SORT", "SORTARTIST"],
        )),
    );
    put(
        out,
        "ARTIST_ROLE",
        join_values(&lookup_any(comments, &["ARTIST_ROLE", "PERFORMER_ROLE"])),
    );
    put(
        out,
        "ALBUM_ARTIST_SORT",
        join_values(&lookup_any(
            comments,
            &["ALBUMARTISTSORT", "ALBUM_ARTIST_SORT"],
        )),
    );
    put(
        out,
        "COMPOSERS",
        join_values(&lookup_any(comments, &["COMPOSER", "COMPOSERS"])),
    );
    put(
        out,
        "COMPOSER_SORT",
        join_values(&lookup_any(comments, &["COMPOSERSORT", "COMPOSER_SORT"])),
    );
    put(
        out,
        "ALBUM_SORT",
        join_values(&lookup_any(
            comments,
            &["ALBUMSORT", "ALBUM_SORT", "SORTALBUM"],
        )),
    );
    put(
        out,
        "COMMENT",
        join_values(&lookup_any(comments, &["COMMENT"])),
    );
    put(
        out,
        "TRACK_COUNT",
        join_values(&lookup_any(
            comments,
            &["TRACKTOTAL", "TRACKCOUNT", "TOTALTRACKS"],
        )),
    );
    put(
        out,
        "DISC",
        join_values(&lookup_any(comments, &["DISCNUMBER", "DISC"])),
    );
    put(
        out,
        "DISC_COUNT",
        join_values(&lookup_any(
            comments,
            &["DISCTOTAL", "DISCCOUNT", "TOTALDISCS"],
        )),
    );
    put(
        out,
        "GROUPING",
        join_values(&lookup_any(comments, &["GROUPING", "CONTENTGROUP"])),
    );
    put(
        out,
        "BPM",
        join_values(&lookup_any(comments, &["BPM", "BEATSPERMINUTE"])),
    );
    put(
        out,
        "CONDUCTOR",
        join_values(&lookup_any(comments, &["CONDUCTOR"])),
    );
    put(
        out,
        "COPYRIGHT",
        join_values(&lookup_any(comments, &["COPYRIGHT"])),
    );
    put(
        out,
        "MUSICBRAINZ_ARTIST_ID",
        join_values(&lookup_any(comments, &["MUSICBRAINZ_ARTIST_ID"])),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_GROUP_ID",
        join_values(&lookup_any(comments, &["MUSICBRAINZ_RELEASE_GROUP_ID"])),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_ID",
        join_values(&lookup_any(
            comments,
            &["MUSICBRAINZ_RELEASE_ID", "MUSICBRAINZ_ALBUM_ID"],
        )),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_ARTIST_ID",
        join_values(&lookup_any(
            comments,
            &[
                "MUSICBRAINZ_RELEASE_ARTIST_ID",
                "MUSICBRAINZ_ALBUM_ARTIST_ID",
            ],
        )),
    );
    put(
        out,
        "MUSICBRAINZ_TRACK_ID",
        join_values(&lookup_any(comments, &["MUSICBRAINZ_TRACK_ID"])),
    );
    put(
        out,
        "MUSICBRAINZ_DISC_ID",
        join_values(&lookup_any(comments, &["MUSICBRAINZ_DISC_ID"])),
    );
    put(
        out,
        "MUSICIP_ID",
        join_values(&lookup_any(comments, &["MUSICIP_ID"])),
    );
    put(
        out,
        "AMAZON_ID",
        join_values(&lookup_any(comments, &["AMAZON_ID"])),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_STATUS",
        join_values(&lookup_any(
            comments,
            &["MUSICBRAINZ_RELEASE_STATUS", "MUSICBRAINZ_ALBUM_STATUS"],
        )),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_TYPE",
        join_values(&lookup_any(
            comments,
            &["MUSICBRAINZ_RELEASE_TYPE", "MUSICBRAINZ_ALBUM_TYPE"],
        )),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_COUNTRY",
        join_values(&lookup_any(
            comments,
            &[
                "MUSICBRAINZ_RELEASE_COUNTRY",
                "MUSICBRAINZ_ALBUM_RELEASE_COUNTRY",
            ],
        )),
    );
    put(
        out,
        "DATE_TAGGED",
        join_values(&lookup_any(comments, &["DATE_TAGGED"])),
    );
    put(
        out,
        "REPLAYGAIN_TRACK_GAIN",
        join_values(&lookup_any(comments, &["REPLAYGAIN_TRACK_GAIN"])),
    );
    put(
        out,
        "REPLAYGAIN_TRACK_PEAK",
        join_values(&lookup_any(comments, &["REPLAYGAIN_TRACK_PEAK"])),
    );
    put(
        out,
        "REPLAYGAIN_ALBUM_GAIN",
        join_values(&lookup_any(comments, &["REPLAYGAIN_ALBUM_GAIN"])),
    );
    put(
        out,
        "REPLAYGAIN_ALBUM_PEAK",
        join_values(&lookup_any(comments, &["REPLAYGAIN_ALBUM_PEAK"])),
    );
    put(
        out,
        "INITIAL_KEY",
        join_values(&lookup_any(comments, &["INITIAL_KEY", "KEY"])),
    );
    put(
        out,
        "REMIXED_BY",
        join_values(&lookup_any(comments, &["REMIXED_BY"])),
    );
    put(
        out,
        "PUBLISHER",
        join_values(&lookup_any(comments, &["PUBLISHER"])),
    );
    put(out, "ISRC", join_values(&lookup_any(comments, &["ISRC"])));
}

pub(super) fn apply_asf_additional(view: &AsfView, out: &mut BTreeMap<String, String>) {
    put(out, "TITLE_SORT", asf_lookup(view, "WM/TitleSort"));
    put(out, "SUBTITLE", asf_lookup(view, "WM/SubTitle"));
    put(out, "DESCRIPTION", asf_lookup(view, "WM/Description"));
    put(out, "ARTIST_SORT", asf_lookup(view, "WM/ArtistSort"));
    put(
        out,
        "ALBUM_ARTIST_SORT",
        asf_lookup(view, "WM/AlbumArtistSort"),
    );
    put(out, "COMPOSERS", asf_lookup(view, "WM/Composers"));
    put(out, "COMPOSER_SORT", asf_lookup(view, "WM/ComposerSort"));
    put(out, "ALBUM_SORT", asf_lookup(view, "WM/AlbumSort"));
    put(out, "COMMENT", asf_lookup(view, "WM/Comment"));
    put(out, "TRACK_COUNT", asf_lookup(view, "WM/TrackCount"));
    put(out, "DISC", asf_lookup(view, "WM/PartOfSet"));
    put(
        out,
        "GROUPING",
        asf_lookup(view, "WM/ContentGroupDescription"),
    );
    put(out, "BPM", asf_lookup(view, "WM/BeatsPerMinute"));
    put(out, "CONDUCTOR", asf_lookup(view, "WM/Conductor"));
    put(out, "COPYRIGHT", asf_lookup(view, "WM/Copyright"));
    put(
        out,
        "MUSICBRAINZ_ARTIST_ID",
        asf_lookup(view, "MusicBrainz/Artist Id"),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_GROUP_ID",
        asf_lookup(view, "MusicBrainz/Release Group Id"),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_ID",
        asf_lookup(view, "MusicBrainz/Album Id"),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_ARTIST_ID",
        asf_lookup(view, "MusicBrainz/Album Artist Id"),
    );
    put(
        out,
        "MUSICBRAINZ_TRACK_ID",
        asf_lookup(view, "MusicBrainz/Track Id"),
    );
    put(
        out,
        "MUSICBRAINZ_DISC_ID",
        asf_lookup(view, "MusicBrainz/Disc Id"),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_STATUS",
        asf_lookup(view, "MusicBrainz/Album Status"),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_TYPE",
        asf_lookup(view, "MusicBrainz/Album Type"),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_COUNTRY",
        asf_lookup(view, "MusicBrainz/Album Release Country"),
    );
    put(out, "INITIAL_KEY", asf_lookup(view, "WM/InitialKey"));
    put(out, "REMIXED_BY", asf_lookup(view, "WM/ModifiedBy"));
    put(out, "PUBLISHER", asf_lookup(view, "WM/Publisher"));
    put(out, "ISRC", asf_lookup(view, "WM/ISRC"));
}

pub(super) fn apply_ape_additional(items: &[(String, Vec<String>)], out: &mut BTreeMap<String, String>) {
    put(
        out,
        "TITLE_SORT",
        join_values(&lookup_any(
            items,
            &["TITLE_SORT", "TITLESORT", "SORTNAME", "Sort Title"],
        )),
    );
    put(
        out,
        "SUBTITLE",
        join_values(&lookup_any(items, &["SUBTITLE", "Subtitle"])),
    );
    put(
        out,
        "DESCRIPTION",
        join_values(&lookup_any(items, &["DESCRIPTION", "Description"])),
    );
    put(
        out,
        "ARTIST_SORT",
        join_values(&lookup_any(
            items,
            &["ARTIST_SORT", "ARTISTSORT", "SORTARTIST", "Sort Artist"],
        )),
    );
    put(
        out,
        "ARTIST_ROLE",
        join_values(&lookup_any(items, &["ARTIST_ROLE", "PERFORMER_ROLE"])),
    );
    put(
        out,
        "ALBUM_ARTIST_SORT",
        join_values(&lookup_any(
            items,
            &["ALBUM_ARTIST_SORT", "ALBUMARTISTSORT", "Sort Album Artist"],
        )),
    );
    put(
        out,
        "COMPOSERS",
        join_values(&lookup_any(items, &["COMPOSER", "COMPOSERS"])),
    );
    put(
        out,
        "COMPOSER_SORT",
        join_values(&lookup_any(
            items,
            &["COMPOSER_SORT", "COMPOSERSORT", "Sort Composer"],
        )),
    );
    put(
        out,
        "ALBUM_SORT",
        join_values(&lookup_any(
            items,
            &["ALBUM_SORT", "ALBUMSORT", "SORTALBUM", "Sort Album"],
        )),
    );
    put(
        out,
        "COMMENT",
        join_values(&lookup_any(items, &["COMMENT"])),
    );
    put(
        out,
        "TRACK_COUNT",
        join_values(&lookup_any(
            items,
            &["TRACK_COUNT", "TRACKTOTAL", "TRACKCOUNT"],
        )),
    );
    put(
        out,
        "DISC",
        join_values(&lookup_any(items, &["DISC", "DISCNUMBER"])),
    );
    put(
        out,
        "DISC_COUNT",
        join_values(&lookup_any(
            items,
            &["DISC_COUNT", "DISCTOTAL", "DISCCOUNT"],
        )),
    );
    put(
        out,
        "GROUPING",
        join_values(&lookup_any(items, &["GROUPING", "CONTENTGROUP"])),
    );
    put(
        out,
        "BPM",
        join_values(&lookup_any(items, &["BPM", "BEATSPERMINUTE"])),
    );
    put(
        out,
        "CONDUCTOR",
        join_values(&lookup_any(items, &["CONDUCTOR"])),
    );
    put(
        out,
        "COPYRIGHT",
        join_values(&lookup_any(items, &["COPYRIGHT"])),
    );
    put(
        out,
        "MUSICBRAINZ_ARTIST_ID",
        join_values(&lookup_any(
            items,
            &["MUSICBRAINZ_ARTIST_ID", "MusicBrainz Artist Id"],
        )),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_GROUP_ID",
        join_values(&lookup_any(
            items,
            &[
                "MUSICBRAINZ_RELEASE_GROUP_ID",
                "MusicBrainz Release Group Id",
            ],
        )),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_ID",
        join_values(&lookup_any(
            items,
            &["MUSICBRAINZ_RELEASE_ID", "MusicBrainz Album Id"],
        )),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_ARTIST_ID",
        join_values(&lookup_any(
            items,
            &[
                "MUSICBRAINZ_RELEASE_ARTIST_ID",
                "MusicBrainz Album Artist Id",
            ],
        )),
    );
    put(
        out,
        "MUSICBRAINZ_TRACK_ID",
        join_values(&lookup_any(
            items,
            &["MUSICBRAINZ_TRACK_ID", "MusicBrainz Track Id"],
        )),
    );
    put(
        out,
        "MUSICBRAINZ_DISC_ID",
        join_values(&lookup_any(
            items,
            &["MUSICBRAINZ_DISC_ID", "MusicBrainz Disc Id"],
        )),
    );
    put(
        out,
        "MUSICIP_ID",
        join_values(&lookup_any(items, &["MUSICIP_ID", "MusicIP Id"])),
    );
    put(
        out,
        "AMAZON_ID",
        join_values(&lookup_any(items, &["AMAZON_ID", "Amazon Id"])),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_STATUS",
        join_values(&lookup_any(
            items,
            &["MUSICBRAINZ_RELEASE_STATUS", "MusicBrainz Album Status"],
        )),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_TYPE",
        join_values(&lookup_any(
            items,
            &["MUSICBRAINZ_RELEASE_TYPE", "MusicBrainz Album Type"],
        )),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_COUNTRY",
        join_values(&lookup_any(
            items,
            &[
                "MUSICBRAINZ_RELEASE_COUNTRY",
                "MusicBrainz Album Release Country",
            ],
        )),
    );
    put(
        out,
        "DATE_TAGGED",
        join_values(&lookup_any(items, &["DATE_TAGGED"])),
    );
    put(
        out,
        "REPLAYGAIN_TRACK_GAIN",
        join_values(&lookup_any(items, &["REPLAYGAIN_TRACK_GAIN"])),
    );
    put(
        out,
        "REPLAYGAIN_TRACK_PEAK",
        join_values(&lookup_any(items, &["REPLAYGAIN_TRACK_PEAK"])),
    );
    put(
        out,
        "REPLAYGAIN_ALBUM_GAIN",
        join_values(&lookup_any(items, &["REPLAYGAIN_ALBUM_GAIN"])),
    );
    put(
        out,
        "REPLAYGAIN_ALBUM_PEAK",
        join_values(&lookup_any(items, &["REPLAYGAIN_ALBUM_PEAK"])),
    );
    put(
        out,
        "INITIAL_KEY",
        join_values(&lookup_any(items, &["INITIAL_KEY"])),
    );
    put(
        out,
        "REMIXED_BY",
        join_values(&lookup_any(items, &["REMIXED_BY"])),
    );
    put(
        out,
        "PUBLISHER",
        join_values(&lookup_any(items, &["PUBLISHER"])),
    );
    put(out, "ISRC", join_values(&lookup_any(items, &["ISRC"])));
}

/// Extracts the raw ilst child values (key → payloads as text) for additional reads.
pub(super) fn mp4_ilst_values(data: &[u8]) -> Option<(BTreeMap<String, Vec<String>>, ())> {
    let moov = find_atom_payload(data, b"moov", 0)?;
    let udta = find_atom_payload(moov, b"udta", 0)?;
    let meta = find_atom_payload(udta, b"meta", 4)?;
    let ilst = find_atom_payload(meta, b"ilst", 0)?;
    let mut values: BTreeMap<String, Vec<String>> = BTreeMap::new();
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
        let key = if name == "----" {
            mp4_freeform_key(body)?
        } else {
            name.clone()
        };
        for payload in mp4_data_payloads(body) {
            if let Ok(text) = String::from_utf8(payload) {
                let text = text.trim().to_string();
                if !text.is_empty() {
                    values.entry(key.clone()).or_default().push(text);
                }
            }
        }
    }
    Some((values, ()))
}

pub(super) fn apply_mp4_additional(
    values: &BTreeMap<String, Vec<String>>,
    out: &mut BTreeMap<String, String>,
) {
    let get = |names: &[&str]| -> Vec<String> {
        names
            .iter()
            .filter_map(|n| values.get(*n).cloned())
            .flat_map(|v| v.into_iter())
            .collect()
    };
    let ff = |key: &str| format!("----:com.apple.iTunes:{}", key);
    put(out, "TITLE_SORT", join_values(&get(&[&ff("TITLE_SORT")])));
    put(out, "SUBTITLE", join_values(&get(&[&ff("SUBTITLE")])));
    put(out, "DESCRIPTION", join_values(&get(&[&ff("DESCRIPTION")])));
    put(out, "ARTIST_SORT", join_values(&get(&[&ff("ARTIST_SORT")])));
    put(out, "ARTIST_ROLE", join_values(&get(&[&ff("ARTIST_ROLE")])));
    put(
        out,
        "ALBUM_ARTIST_SORT",
        join_values(&get(&[&ff("ALBUM_ARTIST_SORT")])),
    );
    put(
        out,
        "COMPOSERS",
        join_values(&get(&["\u{a9}wrt", &ff("COMPOSERS")])),
    );
    put(
        out,
        "COMPOSER_SORT",
        join_values(&get(&[&ff("COMPOSER_SORT")])),
    );
    put(out, "ALBUM_SORT", join_values(&get(&[&ff("ALBUM_SORT")])));
    put(
        out,
        "COMMENT",
        join_values(&get(&["\u{a9}cmt", &ff("COMMENT")])),
    );
    put(
        out,
        "TRACK_COUNT",
        join_values(&get(&[&ff("TRACK_COUNT"), &ff("TRACKTOTAL")])),
    );
    put(
        out,
        "DISC",
        join_values(&get(&[&ff("DISC"), &ff("DISCNUMBER")])),
    );
    put(
        out,
        "DISC_COUNT",
        join_values(&get(&[&ff("DISC_COUNT"), &ff("DISCTOTAL")])),
    );
    put(
        out,
        "GROUPING",
        join_values(&get(&["\u{a9}grp", &ff("GROUPING")])),
    );
    put(out, "BPM", join_values(&get(&["tmpo", &ff("BPM")])));
    put(out, "CONDUCTOR", join_values(&get(&[&ff("CONDUCTOR")])));
    put(
        out,
        "COPYRIGHT",
        join_values(&get(&["cprt", &ff("COPYRIGHT")])),
    );
    for (key, _) in ADDITIONAL_STANDARD_FIELDS {
        if !out.contains_key(*key) {
            let name = ff(key);
            put(out, key, join_values(&get(&[&name])));
        }
    }
}

pub(super) fn apply_id3_additional(view: &Id3View, out: &mut BTreeMap<String, String>) {
    let frame = |id: &str| -> Vec<String> { view.frame(id) };
    let user = |descriptions: &[&str]| -> Vec<String> {
        descriptions
            .iter()
            .find_map(|d| {
                view.user_text
                    .iter()
                    .find(|(desc, _)| desc.eq_ignore_ascii_case(d))
                    .map(|(_, values)| values.clone())
            })
            .unwrap_or_default()
    };
    put(out, "TITLE_SORT", join_values(&frame("TSOT")));
    put(out, "SUBTITLE", join_values(&frame("TIT3")));
    put(out, "DESCRIPTION", join_values(&frame("TIT3")));
    put(out, "ARTIST_SORT", join_values(&frame("TSOP")));
    put(out, "ARTIST_ROLE", join_values(&frame("TMCL")));
    put(out, "ALBUM_ARTIST_SORT", join_values(&frame("TSO2")));
    put(out, "COMPOSERS", join_values(&frame("TCOM")));
    put(out, "COMPOSER_SORT", join_values(&frame("TSOC")));
    put(out, "ALBUM_SORT", join_values(&frame("TSOA")));
    put(out, "COMMENT", join_values(&frame("COMM")));
    // TRCK/TPOS carry "n/total"; split into the numeric parts.
    if let Some(value) = view.frame("TRCK").first() {
        let parts: Vec<&str> = value.split('/').collect();
        if parts.len() > 1 {
            put(out, "TRACK_COUNT", Some(parts[1].trim().to_string()));
        }
    }
    if let Some(value) = view.frame("TPOS").first() {
        let parts: Vec<&str> = value.split('/').collect();
        if let Some(first) = parts.first() {
            put(out, "DISC", Some(first.trim().to_string()));
        }
        if parts.len() > 1 {
            put(out, "DISC_COUNT", Some(parts[1].trim().to_string()));
        }
    }
    put(out, "GROUPING", join_values(&frame("TIT1")));
    put(out, "BPM", join_values(&frame("TBPM")));
    put(out, "CONDUCTOR", join_values(&frame("TPE3")));
    put(out, "COPYRIGHT", join_values(&frame("TCOP")));
    put(
        out,
        "MUSICBRAINZ_ARTIST_ID",
        join_values(&user(&["MusicBrainz Artist Id"])),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_GROUP_ID",
        join_values(&user(&["MusicBrainz Release Group Id"])),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_ID",
        join_values(&user(&["MusicBrainz Album Id"])),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_ARTIST_ID",
        join_values(&user(&["MusicBrainz Album Artist Id"])),
    );
    put(
        out,
        "MUSICBRAINZ_TRACK_ID",
        join_values(&user(&["MusicBrainz Track Id"])),
    );
    put(
        out,
        "MUSICBRAINZ_DISC_ID",
        join_values(&user(&["MusicBrainz Disc Id"])),
    );
    put(out, "MUSICIP_ID", join_values(&user(&["MusicIp Id"])));
    put(out, "AMAZON_ID", join_values(&user(&["Amazon Id"])));
    put(
        out,
        "MUSICBRAINZ_RELEASE_STATUS",
        join_values(&user(&["MusicBrainz Album Status"])),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_TYPE",
        join_values(&user(&["MusicBrainz Album Type"])),
    );
    put(
        out,
        "MUSICBRAINZ_RELEASE_COUNTRY",
        join_values(&user(&["MusicBrainz Album Release Country"])),
    );
    put(out, "DATE_TAGGED", join_values(&frame("TDRC")));
    put(
        out,
        "REPLAYGAIN_TRACK_GAIN",
        join_values(&user(&["REPLAYGAIN_TRACK_GAIN"])),
    );
    put(
        out,
        "REPLAYGAIN_TRACK_PEAK",
        join_values(&user(&["REPLAYGAIN_TRACK_PEAK"])),
    );
    put(
        out,
        "REPLAYGAIN_ALBUM_GAIN",
        join_values(&user(&["REPLAYGAIN_ALBUM_GAIN"])),
    );
    put(
        out,
        "REPLAYGAIN_ALBUM_PEAK",
        join_values(&user(&["REPLAYGAIN_ALBUM_PEAK"])),
    );
    put(out, "INITIAL_KEY", join_values(&frame("TKEY")));
    put(out, "REMIXED_BY", join_values(&frame("TPE4")));
    put(out, "PUBLISHER", join_values(&frame("TPUB")));
    put(out, "ISRC", join_values(&frame("TSRC")));
}

/// Keeps track of whether artwork extraction has been globally disabled
/// (thumbnail-only paths can set this to avoid disk churn).
static ARTWORK_EXTRACTION_ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_artwork_extraction_enabled(enabled: bool) {
    ARTWORK_EXTRACTION_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn artwork_extraction_enabled() -> bool {
    ARTWORK_EXTRACTION_ENABLED.load(Ordering::Relaxed)
}
