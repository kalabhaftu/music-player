use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Seek, SeekFrom, Read, Result as IoResult};
use std::path::Path;
use chrono::{DateTime, Utc};

/// Computes a streaming SHA-256 hash of a file in 1 MB chunks.
/// Returns a 64-character uppercase hexadecimal string.
pub fn hash_file<P: AsRef<Path>>(path: P) -> IoResult<String> {
    let mut file = File::open(path)?;
    hash_stream(&mut file)
}

// Ignore a valid leading MP3 metadata block when comparing audio across folders.
pub(crate) fn media_hash(path: &str) -> IoResult<String> {
    let mut file = File::open(path)?;
    if path.to_ascii_lowercase().ends_with(".mp3") && file.metadata()?.len() > 10 {
        let mut h = [0u8; 10];
        file.read_exact(&mut h)?;
        let mut start = 0;
        if &h[..3] == b"ID3" && (2..=4).contains(&h[3]) && h[6..].iter().all(|v| *v < 128) {
            let length = h[6..].iter().fold(0u64, |n, b| n * 128 + u64::from(*b));
            if length + 10 < file.metadata()?.len() {
                start = length + 10;
            }
        }
        file.seek(SeekFrom::Start(start))?;
    }
    hash_stream(&mut file)
}

fn hash_stream(file: &mut File) -> IoResult<String> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];

    loop {
        let bytes_read = file.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }

    let hash_bytes = hasher.finalize();
    let mut hex_str = String::with_capacity(64);
    for byte in hash_bytes {
        use std::fmt::Write;
        write!(&mut hex_str, "{:02X}", byte).unwrap();
    }
    Ok(hex_str)
}

/// Retrieves the current file size and UTC modification timestamp in ISO 8601 format.
pub fn get_file_state<P: AsRef<Path>>(path: P) -> IoResult<(i64, String)> {
    let metadata = std::fs::metadata(path)?;
    let size = metadata.len() as i64;
    let modified: DateTime<Utc> = metadata.modified()?.into();
    let modified_str = modified.to_rfc3339();
    Ok((size, modified_str))
}
