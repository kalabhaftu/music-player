use super::*;

// ======================================================================
// Validation (ApplyAdditionalFields / ApplyCustomFields ports)
// ======================================================================

/// The resolved, validated edit payload consumed by the container writers.
#[derive(Debug, Default)]
pub(super) struct EditPlan {
    pub(super) title: Option<String>,
    pub(super) artists: Option<Vec<String>>,
    pub(super) album: Option<String>,
    pub(super) album_artists: Option<Vec<String>>,
    pub(super) genres: Option<Vec<String>>,
    pub(super) year: Option<u32>,
    pub(super) track: Option<u32>,
    /// Raw lyrics text; empty means "clear".
    pub(super) lyrics: Option<String>,
    /// Decoded artwork bytes with its MIME type.
    pub(super) artwork: Option<(Vec<u8>, String)>,
    // Additional fields, keyed by catalog key (upper case).
    pub(super) track_count: Option<u32>,
    pub(super) disc: Option<u32>,
    pub(super) disc_count: Option<u32>,
    pub(super) bpm: Option<u32>,
    pub(super) date_tagged: Option<String>,
    pub(super) strings: BTreeMap<String, String>,
    pub(super) arrays: BTreeMap<String, Vec<String>>,
    pub(super) doubles: BTreeMap<String, f64>,
    /// Validated custom fields with the caller's key casing; `None` leaves
    /// every existing custom field untouched (C# passes null).
    pub(super) custom: Option<BTreeMap<String, String>>,
}

pub(super) fn split_values(value: &str) -> Vec<String> {
    value
        .split(';')
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

pub(super) fn parse_uint_field(value: &str, field: &str) -> Result<u32, String> {
    if value.trim().is_empty() {
        return Ok(0);
    }
    if !value.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("'{}' must be a whole number.", field));
    }
    value
        .parse::<u32>()
        .map_err(|_| format!("'{}' must be a whole number.", field))
}

pub(super) fn parse_double_field(value: &str, field: &str) -> Result<f64, String> {
    if value.trim().is_empty() {
        return Ok(f64::NAN);
    }
    match value.parse::<f64>() {
        Ok(parsed) if parsed.is_finite() => Ok(parsed),
        _ => Err(format!("'{}' must be a finite number.", field)),
    }
}

/// Accepts the ISO 8601 shapes `DateTime.TryParse(..., RoundtripKind)` does.
pub(super) fn parse_iso_datetime(value: &str) -> Option<DateTime<Utc>> {
    if let Ok(parsed) = DateTime::parse_from_rfc3339(value) {
        return Some(parsed.with_timezone(&Utc));
    }
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%d",
        "%Y/%m/%d",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(value, format) {
            return Some(naive.and_utc());
        }
        if let Ok(date) = NaiveDate::parse_from_str(value, format) {
            return Some(date.and_hms_opt(0, 0, 0)?.and_utc());
        }
    }
    None
}

/// Normalizes a validated date to the ID3 TDRC timestamp shape.
pub(super) fn format_iso_datetime(value: &str) -> String {
    match parse_iso_datetime(value) {
        Some(parsed) => {
            if parsed.timestamp_subsec_millis() > 0 {
                parsed.format("%Y-%m-%dT%H:%M:%S%.3f").to_string()
            } else {
                parsed.format("%Y-%m-%dT%H:%M:%S").to_string()
            }
        }
        None => value.to_string(),
    }
}

pub(super) fn is_uint_field(key: &str) -> bool {
    matches!(key, "TRACK_COUNT" | "DISC" | "DISC_COUNT" | "BPM")
}

pub(super) fn is_double_field(key: &str) -> bool {
    key.starts_with("REPLAYGAIN_")
}

pub(super) fn is_array_field(key: &str) -> bool {
    matches!(
        key,
        "ARTIST_SORT" | "ARTIST_ROLE" | "ALBUM_ARTIST_SORT" | "COMPOSERS" | "COMPOSER_SORT"
    )
}

/// Validates and resolves the standard + additional fields (the first half of
/// the C# SaveCore body plus ApplyAdditionalFields).
pub(super) fn build_edit_plan(edit: &TagEdit) -> Result<EditPlan, String> {
    let mut plan = EditPlan {
        title: edit.title.clone().map(|v| v.trim().to_string()),
        artists: edit.artist.as_ref().map(|v| split_values(v)),
        album: edit.album.clone().map(|v| v.trim().to_string()),
        album_artists: edit.album_artist.as_ref().map(|v| split_values(v)),
        genres: edit.genre.as_ref().map(|v| split_values(v)),
        year: edit.year,
        track: edit.track_number,
        lyrics: edit.lyrics.clone(),
        ..Default::default()
    };

    if let Some(path) = edit.artwork_path.as_ref() {
        let artwork_path = Path::new(path);
        let bytes = fs::read(artwork_path)
            .map_err(|_| format!("Artwork file not found: {}", path))?;
        let mime = sniff_image_mime(&bytes).ok_or_else(|| {
            format!("Artwork file not found: {}", path)
        })?;
        plan.artwork = Some((bytes, mime.to_string()));
    }

    let Some(fields) = edit.additional_fields.as_ref() else {
        return Ok(plan);
    };

    for (raw_key, value) in fields {
        let key = raw_key.trim().to_ascii_uppercase();
        if !ADDITIONAL_STANDARD_FIELDS.iter().any(|(k, _)| *k == key) {
            return Err(format!("Unknown standard tag field '{}'.", raw_key));
        }
        if is_uint_field(&key) {
            let parsed = parse_uint_field(value, raw_key)?;
            match key.as_str() {
                "TRACK_COUNT" => plan.track_count = Some(parsed),
                "DISC" => plan.disc = Some(parsed),
                "DISC_COUNT" => plan.disc_count = Some(parsed),
                "BPM" => plan.bpm = Some(parsed),
                _ => unreachable!(),
            }
        } else if is_double_field(&key) {
            plan.doubles.insert(key, parse_double_field(value, raw_key)?);
        } else if key == "DATE_TAGGED" {
            if value.trim().is_empty() {
                plan.date_tagged = Some(String::new());
            } else if parse_iso_datetime(value).is_some() {
                plan.date_tagged = Some(format_iso_datetime(value));
            } else {
                return Err("'Date tagged' must use an ISO 8601 date and time.".to_string());
            }
        } else if is_array_field(&key) {
            plan.arrays.insert(key, split_values(value));
        } else {
            plan.strings.insert(key, value.trim().to_string());
        }
    }
    Ok(plan)
}

pub(super) fn sniff_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        return Some("image/jpeg");
    }
    if bytes.len() >= 8 && bytes[0..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Some("image/png");
    }
    if bytes.len() >= 12 && (&bytes[0..4] == b"RIFF" || &bytes[4..8] == b"WAVE") {
        return None;
    }
    if bytes.len() >= 4 && &bytes[0..4] == b"GIF8" {
        return Some("image/gif");
    }
    None
}

/// Validates the custom field set (ApplyCustomFields' loop) and returns the
/// desired mapping with the caller's key casing; `None` = no custom edit.
pub(super) fn validated_custom_fields(
    fields: Option<&std::collections::HashMap<String, String>>,
    format: Option<&'static str>,
) -> Result<Option<BTreeMap<String, String>>, String> {
    let Some(fields) = fields else {
        return Ok(None);
    };
    let Some(format) = format else {
        return Err("Custom tags are not supported for this file format.".to_string());
    };
    let mut desired: BTreeMap<String, String> = BTreeMap::new();
    for (raw_key, value) in fields {
        let key = raw_key.trim();
        if key.is_empty() || key.contains('=') || key.contains('\n') || key.contains('\r') {
            return Err("Custom tag names cannot be empty or contain '=', or line breaks.".to_string());
        }
        if format == "xiph"
            && !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err("Xiph field names can contain only ASCII letters, digits, and underscores.".to_string());
        }
        if format != "id3" && is_common_field(key) {
            return Err(format!("'{}' is already edited in a standard tag field.", key));
        }
        if format == "id3" {
            if let Some(frame_id) = key
                .strip_prefix("ID3:")
                .or_else(|| key.strip_prefix("id3:"))
            {
                let upper = frame_id.to_ascii_uppercase();
                if upper.len() != 4
                    || !upper.chars().all(|c| c.is_ascii_alphanumeric())
                    || is_common_id3_frame(&upper)
                    || upper == "TXXX"
                {
                    return Err(
                        "Use ID3: followed by a non-standard four-character text frame identifier.".to_string(),
                    );
                }
            }
        }
        desired.insert(key.to_string(), value.clone());
    }
    Ok(Some(desired))
}

pub(super) fn is_common_id3_frame(id: &str) -> bool {
    const COMMON_ID3_FRAMES: &[&str] = &[
        "TIT2", "TPE1", "TALB", "TPE2", "TCON", "TYER", "TDRC", "TRCK", "TSOT", "TIT3", "TIT1",
        "TSOP", "TMCL", "TIPL", "TCOM", "TSOC", "TSO2", "TSOA", "TPOS", "TBPM", "TPE3", "TCOP",
        "TKEY", "TPE4", "TPUB", "TSRC",
    ];
    COMMON_ID3_FRAMES.iter().any(|f| f.eq_ignore_ascii_case(id))
}

// ======================================================================
// Dispatch into container writers
// ======================================================================

/// Rewrites `data` in place for `container`, returning the new bytes.
/// Every supported container returns rewritten bytes.
pub(super) fn rewrite_staged(
    container: SaveContainer,
    plan: &EditPlan,
    data: Vec<u8>,
) -> Result<Option<Vec<u8>>, Box<dyn std::error::Error>> {
    match container {
        SaveContainer::Id3Head => Ok(Some(rewrite_id3_head(&data, plan, false)?)),
        SaveContainer::Id3HeadAac => Ok(Some(rewrite_id3_head(&data, plan, true)?)),
        SaveContainer::Wav => Ok(Some(rewrite_riff_chunk(&data, plan, b"RIFF", false)?)),
        SaveContainer::Aiff => Ok(Some(rewrite_riff_chunk(&data, plan, b"FORM", true)?)),
        SaveContainer::Dsf => Ok(Some(rewrite_dsf(&data, plan)?)),
        SaveContainer::Flac => Ok(Some(rewrite_flac(&data, plan)?)),
        SaveContainer::Asf => Ok(Some(rewrite_asf(&data, plan)?)),
        SaveContainer::Ape => Ok(Some(rewrite_ape_tag(&data, plan)?)),
        SaveContainer::Mp4 => Ok(Some(rewrite_mp4(&data, plan)?)),
        SaveContainer::UnsupportedTagWrite => Err(
            "Tag editing is not available for OGG, OGA, or Opus files yet. The file was not changed."
                .into(),
        ),
        // Mirrors TagLib's UnsupportedFormatException for these extensions.
        SaveContainer::FailUnsupported => Err("unsupported format".into()),
    }
}

