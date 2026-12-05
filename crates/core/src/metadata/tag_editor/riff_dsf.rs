use super::*;

// ======================================================================
// RIFF/WAVE and FORM/AIFF chunk writers
// ======================================================================

/// Replaces the `ID3 ` chunk inside a RIFF or FORM container, keeping every
/// other chunk verbatim and fixing the container size field.
pub(super) fn rewrite_riff_chunk(
    data: &[u8],
    plan: &EditPlan,
    form: &[u8; 4],
    big_endian: bool,
) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let type_ok = if big_endian {
        &data[8..12] == b"AIFF" || &data[8..12] == b"AIFC"
    } else {
        &data[8..12] == b"WAVE"
    };
    if data.len() < 12 || &data[0..4] != form || !type_ok {
        return Err("Invalid container header.".into());
    }
    let read_size = |bytes: &[u8]| -> usize {
        if big_endian {
            u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize
        } else {
            u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize
        }
    };
    let write_size = |value: usize| -> [u8; 4] {
        if big_endian {
            (value as u32).to_be_bytes()
        } else {
            (value as u32).to_le_bytes()
        }
    };
    let push_chunk = |out: &mut Vec<u8>, id: &[u8], body: &[u8]| {
        out.extend_from_slice(id);
        out.extend_from_slice(&write_size(body.len()));
        out.extend_from_slice(body);
        if body.len() & 1 == 1 {
            out.push(0);
        }
    };

    // Walk the top-level chunks; remember where the ID3 chunk lived.
    #[derive(Clone)]
    struct Chunk {
        id: [u8; 4],
        body: Vec<u8>,
    }
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut trailing: Vec<u8> = Vec::new();
    let mut id3_position: Option<usize> = None;
    let mut offset = 12usize;
    while offset + 8 <= data.len() {
        let chunk_id = &data[offset..offset + 4];
        let size = read_size(&data[offset + 4..offset + 8]);
        if offset + 8 + size > data.len() {
            // Truncated final chunk: keep everything from here on raw.
            trailing = data[offset..].to_vec();
            break;
        }
        let mut chunk = Chunk {
            id: [chunk_id[0], chunk_id[1], chunk_id[2], chunk_id[3]],
            body: data[offset + 8..offset + 8 + size].to_vec(),
        };
        if chunk_id == b"ID3 " || chunk_id == b"id3 " {
            if id3_position.is_none() {
                id3_position = Some(chunks.len());
            } else {
                // Duplicate tag chunks: the first one wins, like the reader.
                chunk.body.clear();
            }
        }
        chunks.push(chunk);
        offset += 8 + size + (size & 1);
    }

    let payload = id3_position.map(|index| chunks[index].body.clone());
    let new_tag = build_id3_tag(payload.as_deref(), plan)?;

    if new_tag.is_none() && id3_position.is_none() {
        // Nothing to write and no tag present: leave the container unchanged.
        return Ok(data.to_vec());
    }

    let mut out = Vec::with_capacity(data.len() + new_tag.as_ref().map_or(0, |t| t.len()));
    out.extend_from_slice(&data[0..12]);
    let mut inserted = false;
    for (index, chunk) in chunks.iter().enumerate() {
        if Some(index) == id3_position {
            if let Some(tag) = new_tag.as_ref() {
                push_chunk(&mut out, b"ID3 ", tag);
            }
            // An empty frame list drops the ID3 chunk (empty tags removed).
            inserted = true;
            continue;
        }
        push_chunk(&mut out, &chunk.id, &chunk.body);
    }
    if !inserted {
        // TagLib appends the ID3 chunk after the audio data.
        push_chunk(&mut out, b"ID3 ", new_tag.as_ref().unwrap());
    }
    if !trailing.is_empty() {
        out.extend_from_slice(&trailing);
    }
    let container_size = write_size(out.len() - 8);
    out[4..8].copy_from_slice(&container_size);
    Ok(out)
}

// ======================================================================
// DSF writer
// ======================================================================

/// DSF layout: audio bytes then the ID3v2 tail tag. The writer truncates at
/// the metadata pointer, appends the new tag, and updates the pointer plus
/// the total file size.
pub(super) fn rewrite_dsf(data: &[u8], plan: &EditPlan) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if data.len() < 28 || &data[0..4] != b"DSD " {
        return Err("Invalid DSF file.".into());
    }
    let metadata_ptr = u64::from_le_bytes([
        data[20], data[21], data[22], data[23], data[24], data[25], data[26], data[27],
    ]) as usize;
    let audio_end = if metadata_ptr >= 28 && metadata_ptr <= data.len() {
        metadata_ptr
    } else {
        data.len()
    };
    let payload: Option<&[u8]> = if audio_end < data.len() {
        Some(&data[audio_end..])
    } else {
        None
    };
    let new_tag = build_id3_tag(payload, plan)?;

    let mut out = data[..audio_end].to_vec();
    if let Some(tag) = new_tag {
        out.extend_from_slice(&tag);
        out[20..28].copy_from_slice(&(audio_end as u64).to_le_bytes());
    } else if audio_end < data.len() {
        // An emptied tag removes the tail and clears the pointer.
        out[20..28].copy_from_slice(&0u64.to_le_bytes());
    } else {
        // No tag existed and nothing to write: leave the file unchanged.
        return Ok(out);
    }
    let total_size = (out.len() as u64).to_le_bytes();
    out[12..20].copy_from_slice(&total_size);
    Ok(out)
}

