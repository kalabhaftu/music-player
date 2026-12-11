use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn sidecar_path<P: AsRef<Path>>(track_path: P) -> PathBuf {
    let track_path = track_path.as_ref();
    let key = track_path.to_string_lossy();
    if crate::cue::entry_identity(&key).is_some() {
        return PathBuf::from(format!("{key}.lrc"));
    }
    let mut p = track_path.to_path_buf();
    p.set_extension("lrc");
    p
}

pub fn has_sidecar<P: AsRef<Path>>(track_path: P) -> bool {
    let path = track_path.as_ref();
    path.with_extension("ttml").is_file() || sidecar_path(path).is_file()
}

pub fn read_sidecar<P: AsRef<Path>>(track_path: P) -> Option<String> {
    let path = track_path.as_ref();
    let lrc = sidecar_path(path);
    [lrc.with_extension("ttml"), lrc]
        .into_iter()
        .find_map(|candidate| {
            let raw = fs::read_to_string(&candidate).ok()?;
            if raw.trim().is_empty() {
                return None;
            }
            if candidate.extension().is_some_and(|ext| ext == "ttml")
                && super::ttml::parse_ttml(&raw).is_none()
            {
                return None;
            }
            Some(raw)
        })
}

pub fn write_sidecar<P: AsRef<Path>>(track_path: P, content: &str) -> std::io::Result<()> {
    let path = sidecar_path(track_path);
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(directory)?;
    staged.write_all(content.as_bytes())?;
    staged.as_file().sync_all()?;
    staged.persist(path).map(|_| ()).map_err(|error| error.error)
}

pub fn remove_sidecar<P: AsRef<Path>>(track_path: P) -> std::io::Result<()> {
    let p = sidecar_path(track_path);
    if p.exists() {
        fs::remove_file(p)?;
    }
    Ok(())
}
