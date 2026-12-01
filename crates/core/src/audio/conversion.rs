//! Background audio conversion through an explicitly selected FFmpeg executable.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversionFormat {
    Flac,
    Mp3,
    Wav,
    Opus,
}

impl ConversionFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Mp3 => "mp3",
            Self::Wav => "wav",
            Self::Opus => "opus",
        }
    }
    fn codec(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Mp3 => "libmp3lame",
            Self::Wav => "pcm_s32le",
            Self::Opus => "libopus",
        }
    }
}

static NEXT_CONVERSION: AtomicU64 = AtomicU64::new(0);

struct ScratchDir {
    directory: PathBuf,
    output: PathBuf,
}
impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.output);
        let _ = fs::remove_dir(&self.directory);
    }
}

/// Convert one file to a new destination. Existing files are never overwritten;
/// the original remains untouched, including if FFmpeg fails.
pub fn convert_audio(
    ffmpeg: &Path,
    source: &Path,
    destination: &Path,
    format: ConversionFormat,
) -> Result<(), String> {
    if !ffmpeg.is_file() {
        return Err("FFmpeg executable was not found".into());
    }
    if !source.is_file() {
        return Err("Source audio file was not found".into());
    }
    if destination.exists() {
        return Err("The output file already exists; choose a different name".into());
    }
    if !destination
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case(format.extension()))
    {
        return Err(format!("Output file must end in .{}", format.extension()));
    }
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if !parent.is_dir() {
        return Err("Output folder does not exist".into());
    }
    let scratch = loop {
        let n = NEXT_CONVERSION.fetch_add(1, Ordering::Relaxed);
        let dir = parent.join(format!(
            ".musicplayer-conversion-{}-{n}",
            std::process::id()
        ));
        match fs::create_dir(&dir) {
            Ok(()) => {
                let output = dir.join(format!("output.{}", format.extension()));
                break ScratchDir {
                    directory: dir,
                    output,
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Could not create temporary output folder: {e}")),
        }
    };
    let staged = &scratch.output;
    let mut command = Command::new(ffmpeg);
    command
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-n", "-i"])
        .arg(source)
        .args([
            "-map",
            "0:a",
            "-map",
            "0:v:m:attached_pic?",
            "-map_metadata",
            "0",
            "-map_chapters",
            "0",
            "-c:a",
            format.codec(),
            "-c:v",
            "copy",
            "-disposition:v",
            "attached_pic",
        ]);
    match format {
        ConversionFormat::Mp3 => {
            command.args(["-q:a", "2"]);
        }
        ConversionFormat::Opus => {
            command.args(["-b:a", "192k"]);
        }
        _ => {}
    }
    command
        .arg(staged)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not start FFmpeg: {e}"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or("Could not capture FFmpeg errors")?;
    let reader = std::thread::spawn(move || {
        let mut reader = stderr;
        let mut captured = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok(count) = reader.read(&mut buf) {
            if count == 0 {
                break;
            }
            let remaining = 16_384usize.saturating_sub(captured.len());
            captured.extend_from_slice(&buf[..count.min(remaining)]);
        }
        String::from_utf8_lossy(&captured).trim().to_string()
    });
    let status = child
        .wait()
        .map_err(|e| format!("Could not wait for FFmpeg: {e}"))?;
    let errors = reader.join().unwrap_or_default();
    if !status.success() {
        return Err(if errors.is_empty() {
            format!("FFmpeg exited with {status}")
        } else {
            format!("FFmpeg: {errors}")
        });
    }
    if fs::metadata(staged).map(|m| m.len()).unwrap_or(0) == 0 {
        return Err("FFmpeg did not produce an audio file".into());
    }
    // create_new ensures that a file appearing while conversion runs is never overwritten.
    let mut target = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|e| format!("Could not create output file: {e}"))?;
    let result = (|| -> std::io::Result<()> {
        let mut input = fs::File::open(staged)?;
        std::io::copy(&mut input, &mut target)?;
        target.flush()
    })();
    drop(target);
    if let Err(error) = result {
        let _ = fs::remove_file(destination);
        return Err(format!("Could not finish output file: {error}"));
    }
    Ok(())
}
