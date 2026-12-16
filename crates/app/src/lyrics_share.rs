//! Local Spotify-style PNG rendering for selected lyric lines.

#[cfg(windows)]
use std::ptr;

use image::{imageops, Rgba, RgbaImage};
use music_player_core::Track;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
#[cfg(windows)]
use windows::core::{w, PCWSTR};
#[cfg(windows)]
use windows::Win32::Graphics::GdiPlus::{
    FlushIntentionSync, GdipCreateBitmapFromScan0, GdipCreateFont, GdipCreateFontFamilyFromName,
    GdipCreateSolidFill, GdipCreateStringFormat, GdipDeleteBrush, GdipDeleteFont,
    GdipDeleteFontFamily, GdipDeleteGraphics, GdipDeleteStringFormat, GdipDisposeImage,
    GdipDrawString, GdipFlush, GdipGetImageGraphicsContext, GdipGraphicsClear,
    GdipSetStringFormatAlign, GdipSetTextRenderingHint, GdiplusShutdown, GdiplusStartup,
    GdiplusStartupInput, GpBitmap, GpBrush, GpFont, GpFontFamily, GpGraphics, GpImage, GpSolidFill,
    GpStringFormat, RectF, Status, StringAlignmentCenter, StringAlignmentNear,
    TextRenderingHintAntiAlias, UnitPixel,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) enum ShareCardTheme {
    Artwork,
    Vibrant,
    Midnight,
    Minimal,
}

impl ShareCardTheme {
    pub(crate) fn from_label(label: &str) -> Self {
        match label.trim().to_ascii_lowercase().as_str() {
            "vibrant" => Self::Vibrant,
            "midnight" => Self::Midnight,
            "minimal" | "light" => Self::Minimal,
            _ => Self::Artwork,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) enum ShareCardSize {
    Portrait,
    Square,
    Story,
}

impl ShareCardSize {
    pub(crate) fn from_label(label: &str) -> Self {
        let lower = label.trim().to_ascii_lowercase();
        if lower.contains("square") || lower.contains("1:1") {
            Self::Square
        } else if lower.contains("story") || lower.contains("9:16") {
            Self::Story
        } else {
            Self::Portrait
        }
    }

    pub(crate) fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Portrait => (1080, 1350),
            Self::Square => (1080, 1080),
            Self::Story => (1080, 1920),
        }
    }
}

#[derive(Clone, Copy)]
struct CardColors {
    primary_text: u32,
    secondary_text: u32,
    muted_text: u32,
}

#[derive(serde::Serialize)]
pub(crate) struct ShareCardOptions {
    pub accent: [u8; 3],
    pub theme: ShareCardTheme,
    pub size: ShareCardSize,
    pub show_brand: bool,
}

pub(crate) enum ShareExport {
    Saved(PathBuf),
    Identical(PathBuf),
}

const VERSION_KEY: &str = "Music Player lyric card v1";

pub(crate) fn export_card(
    destination: &Path,
    track: &Track,
    quote_lines: &[String],
    timing: &[Option<music_player_core::lyrics::LyricsLine>],
    offset_ms: i64,
    options: &ShareCardOptions,
) -> Result<ShareExport, String> {
    static EXPORT_LOCK: Mutex<()> = Mutex::new(());
    let cover_bytes = track
        .artwork_path
        .as_deref()
        .and_then(|path| fs::read(path).ok());
    let cover_digest = cover_bytes
        .as_ref()
        .map(|bytes| format!("{:x}", Sha256::digest(bytes)));
    let identity = serde_json::to_vec(&(
        &track.title,
        &track.artist,
        quote_lines,
        timing,
        offset_ms,
        options,
        cover_digest,
    ))
    .map_err(|error| error.to_string())?;
    let fingerprint = format!("{:x}", Sha256::digest(identity));
    let directory = destination.parent().ok_or("Choose a destination folder.")?;
    let _lock = EXPORT_LOCK.lock().map_err(|error| error.to_string())?;
    for entry in fs::read_dir(directory)
        .map_err(|error| error.to_string())?
        .flatten()
    {
        let path = entry.path();
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            continue;
        }
        if card_fingerprint_matches(&path, &fingerprint) {
            return Ok(ShareExport::Identical(path));
        }
    }

    let card = render_card(track, quote_lines, cover_bytes.as_deref(), options)?;
    let temporary =
        tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
    let mut encoder = png::Encoder::new(temporary.as_file(), card.width(), card.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .add_itxt_chunk(VERSION_KEY.into(), fingerprint)
        .map_err(|error| error.to_string())?;
    let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
    writer
        .write_image_data(card.as_raw())
        .map_err(|error| error.to_string())?;
    writer.finish().map_err(|error| error.to_string())?;

    let stem = destination
        .file_stem()
        .and_then(|name| name.to_str())
        .unwrap_or("Lyrics");
    let ratio = match options.size {
        ShareCardSize::Portrait => "4x5",
        ShareCardSize::Square => "1x1",
        ShareCardSize::Story => "9x16",
    };
    let suffix = format!("{:?} {ratio}", options.theme);
    let mut path = destination.to_owned();
    let mut temporary = temporary;
    for index in 1.. {
        match temporary.persist_noclobber(&path) {
            Ok(_) => return Ok(ShareExport::Saved(path)),
            Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
                temporary = error.file;
                path = if index == 1 {
                    destination.with_file_name(format!("{stem} - {suffix}.png"))
                } else {
                    destination.with_file_name(format!("{stem} - {suffix} ({index}).png"))
                };
            }
            Err(error) => return Err(error.error.to_string()),
        }
    }
    unreachable!()
}

fn card_fingerprint_matches(path: &Path, fingerprint: &str) -> bool {
    // Skip directories and special files before attempting to open an image.
    if !path.is_file() {
        return false;
    }
    let Some(reader) = File::open(path)
        .ok()
        .and_then(|file| png::Decoder::new(BufReader::new(file)).read_info().ok())
    else {
        return false;
    };
    reader.info().utf8_text.iter().any(|chunk| {
        chunk.keyword == VERSION_KEY && chunk.get_text().is_ok_and(|value| value == fingerprint)
    })
}

/// Renders a Spotify-inspired lyric card as a shareable PNG.
fn render_card(
    track: &Track,
    quote_lines: &[String],
    cover_bytes: Option<&[u8]>,
    options: &ShareCardOptions,
) -> Result<RgbaImage, String> {
    let ShareCardOptions {
        accent,
        theme,
        size,
        show_brand,
    } = *options;
    let clean_lines: Vec<String> = quote_lines
        .iter()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect();
    if clean_lines.is_empty() {
        return Err("Select at least one lyric line to share.".into());
    }
    let quote = clean_lines.join("\n");
    if quote.chars().count() > 520 {
        return Err("Choose fewer lyric lines so the quote fits the share card.".into());
    }

    let (card_w, card_h) = size.dimensions();
    let cover = cover_bytes
        .and_then(|bytes| image::load_from_memory(bytes).ok())
        .map(|image| image.to_rgba8())
        .or_else(|| {
            image::load_from_memory(include_bytes!("../assets/MusicPlayer-dark.png"))
                .ok()
                .map(|image| image.to_rgba8())
        });

    let dominant = cover.as_ref().map(extract_vibrant_color).unwrap_or(accent);
    let mut card = make_background(cover.as_ref(), dominant, accent, theme, card_w, card_h);
    let palette = card_colors(theme, dominant);

    // Full-bleed card matching the live preview (no extra outer background frame).
    let panel_x = 0u32;
    let panel_y = 0u32;
    let panel_w = card_w;
    let panel_h = card_h;
    let inner_x = 84u32;
    let inner_y: u32 = match size {
        ShareCardSize::Square => 84,
        ShareCardSize::Portrait => 96,
        ShareCardSize::Story => 140,
    };
    let cover_size: u32 = 136;

    if let Some(cover) = cover {
        let cover_tile = resize_crop_to_fill(
            &cover,
            cover_size,
            cover_size,
            imageops::FilterType::Lanczos3,
        );
        draw_rounded_shadow(
            &mut card,
            inner_x,
            inner_y + 6,
            cover_size,
            cover_size,
            22,
            95,
        );
        overlay_rounded(&mut card, &cover_tile, inner_x, inner_y, 20);
        draw_rounded_rect_border(
            &mut card,
            inner_x,
            inner_y,
            cover_size,
            cover_size,
            20,
            [255, 255, 255],
            55,
        );
    }

    draw_text_layer(
        &mut card,
        card_w,
        card_h,
        panel_x,
        panel_y,
        panel_w,
        panel_h,
        cover_size,
        &track.title,
        &track.artist,
        &quote,
        palette,
        show_brand,
    )?;

    apply_rounded_corners(&mut card, 48);

    Ok(card)
}

fn card_colors(theme: ShareCardTheme, dominant: [u8; 3]) -> CardColors {
    match theme {
        ShareCardTheme::Minimal => CardColors {
            primary_text: 0xFF141614,
            secondary_text: 0xCC2C312C,
            muted_text: 0x99495149,
        },
        ShareCardTheme::Vibrant => {
            let luma = 0.299 * dominant[0] as f32
                + 0.587 * dominant[1] as f32
                + 0.114 * dominant[2] as f32;
            let dark_ink = luma > 178.0;
            CardColors {
                primary_text: if dark_ink { 0xFF111311 } else { 0xFFFFFFFF },
                secondary_text: if dark_ink { 0xCC1E221E } else { 0xD8FFFFFF },
                muted_text: if dark_ink { 0x992C302C } else { 0xA6FFFFFF },
            }
        }
        ShareCardTheme::Midnight => CardColors {
            primary_text: 0xFFF7F8F5,
            secondary_text: 0xC8DCE0DA,
            muted_text: 0x8EB8BEB6,
        },
        ShareCardTheme::Artwork => CardColors {
            primary_text: 0xFFFFFFFF,
            secondary_text: 0xD8EEF0EC,
            muted_text: 0x9AD8DCD6,
        },
    }
}

fn extract_vibrant_color(cover: &RgbaImage) -> [u8; 3] {
    let small = imageops::resize(cover, 32, 32, imageops::FilterType::Triangle);
    let mut best = [52u8, 92u8, 122u8];
    let mut best_score = -1.0f32;
    let mut sum_r = 0u64;
    let mut sum_g = 0u64;
    let mut sum_b = 0u64;
    let mut count = 0u64;

    for pixel in small.pixels() {
        let r = pixel.0[0] as f32 / 255.0;
        let g = pixel.0[1] as f32 / 255.0;
        let b = pixel.0[2] as f32 / 255.0;
        sum_r += pixel.0[0] as u64;
        sum_g += pixel.0[1] as u64;
        sum_b += pixel.0[2] as u64;
        count += 1;

        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let sat = if max > 0.001 { (max - min) / max } else { 0.0 };
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        if luma < 0.14 || luma > 0.86 {
            continue;
        }
        let luma_weight = 1.0 - (luma - 0.45).abs() * 1.4;
        let score = sat * 1.6 + luma_weight.max(0.0);
        if score > best_score {
            best_score = score;
            best = [pixel.0[0], pixel.0[1], pixel.0[2]];
        }
    }

    if best_score < 0.25 && count > 0 {
        let avg = [
            (sum_r / count) as u8,
            (sum_g / count) as u8,
            (sum_b / count) as u8,
        ];
        // Lift very dark/monochrome covers slightly so the gradient still has depth.
        [
            avg[0].clamp(38, 175),
            avg[1].clamp(42, 175),
            avg[2].clamp(46, 185),
        ]
    } else {
        best
    }
}

fn make_background(
    cover: Option<&RgbaImage>,
    dominant: [u8; 3],
    accent: [u8; 3],
    theme: ShareCardTheme,
    width: u32,
    height: u32,
) -> RgbaImage {
    match theme {
        ShareCardTheme::Artwork => {
            let mut bg = cover.map_or_else(
                || RgbaImage::from_pixel(width, height, Rgba([22, 26, 24, 255])),
                |cover| {
                    let filled =
                        resize_crop_to_fill(cover, 420, (420 * height) / width, imageops::FilterType::Triangle);
                    let blurred = imageops::blur(&filled, 2.4);
                    imageops::resize(&blurred, width, height, imageops::FilterType::Triangle)
                },
            );
            for (_x, y, pixel) in bg.enumerate_pixels_mut() {
                let fy = y as f32 / height as f32;
                // Preserve visible album artwork detail while keeping white lyrics crisp (matching preview).
                let keep = (0.42 - fy * 0.20).clamp(0.18, 0.42);
                let r = (pixel.0[0] as f32 * keep + 10.0 * (1.0 - keep)).min(255.0);
                let g = (pixel.0[1] as f32 * keep + 12.0 * (1.0 - keep)).min(255.0);
                let b = (pixel.0[2] as f32 * keep + 11.0 * (1.0 - keep)).min(255.0);
                pixel.0 = [r as u8, g as u8, b as u8, 255];
            }
            bg
        }
        ShareCardTheme::Vibrant => {
            let mut bg = RgbaImage::new(width, height);
            let top = [
                (dominant[0] as f32 * 1.08).min(235.0),
                (dominant[1] as f32 * 1.08).min(235.0),
                (dominant[2] as f32 * 1.08).min(235.0),
            ];
            let bot = [
                (dominant[0] as f32 * 0.42).max(16.0),
                (dominant[1] as f32 * 0.42).max(18.0),
                (dominant[2] as f32 * 0.48).max(20.0),
            ];
            for (x, y, pixel) in bg.enumerate_pixels_mut() {
                let fx = x as f32 / width as f32;
                let fy = y as f32 / height as f32;
                let t = (fy * 0.82 + fx * 0.18).clamp(0.0, 1.0);
                let r = top[0] * (1.0 - t) + bot[0] * t;
                let g = top[1] * (1.0 - t) + bot[1] * t;
                let b = top[2] * (1.0 - t) + bot[2] * t;
                pixel.0 = [r as u8, g as u8, b as u8, 255];
            }
            bg
        }
        ShareCardTheme::Midnight => {
            let mut bg = RgbaImage::new(width, height);
            let glow = [
                (dominant[0] as u16 + accent[0] as u16) as f32 * 0.5,
                (dominant[1] as u16 + accent[1] as u16) as f32 * 0.5,
                (dominant[2] as u16 + accent[2] as u16) as f32 * 0.5,
            ];
            for (x, y, pixel) in bg.enumerate_pixels_mut() {
                let fx = x as f32 / width as f32;
                let fy = y as f32 / height as f32;
                let dx = fx - 0.22;
                let dy = fy - 0.16;
                let radial = (1.0 - (dx * dx + dy * dy).sqrt() * 1.45).clamp(0.0, 1.0);
                let aura = radial * radial * 0.34;
                let r = (12.0 + glow[0] * aura).min(255.0);
                let g = (14.0 + glow[1] * aura).min(255.0);
                let b = (15.0 + glow[2] * aura).min(255.0);
                pixel.0 = [r as u8, g as u8, b as u8, 255];
            }
            bg
        }
        ShareCardTheme::Minimal => {
            let mut bg = RgbaImage::new(width, height);
            for (x, y, pixel) in bg.enumerate_pixels_mut() {
                let fx = x as f32 / width as f32;
                let fy = y as f32 / height as f32;
                let t = (fx * 0.35 + fy * 0.65).clamp(0.0, 1.0);
                let r = (242.0 - t * 14.0 + dominant[0] as f32 * 0.03).min(250.0);
                let g = (240.0 - t * 14.0 + dominant[1] as f32 * 0.03).min(248.0);
                let b = (235.0 - t * 12.0 + dominant[2] as f32 * 0.03).min(244.0);
                pixel.0 = [r as u8, g as u8, b as u8, 255];
            }
            bg
        }
    }
}

fn resize_crop_to_fill(
    source: &RgbaImage,
    width: u32,
    height: u32,
    filter: imageops::FilterType,
) -> RgbaImage {
    let scale = (width as f64 / source.width() as f64).max(height as f64 / source.height() as f64);
    let scaled_width = (source.width() as f64 * scale).ceil() as u32;
    let scaled_height = (source.height() as f64 * scale).ceil() as u32;
    let resized = imageops::resize(
        source,
        scaled_width.max(width),
        scaled_height.max(height),
        filter,
    );
    let left = (resized.width() - width) / 2;
    let top = (resized.height() - height) / 2;
    imageops::crop_imm(&resized, left, top, width, height).to_image()
}

fn rounded_rect_sdf(px: f32, py: f32, w: f32, h: f32, r: f32) -> f32 {
    let cx = px - w * 0.5;
    let cy = py - h * 0.5;
    let bx = w * 0.5 - r;
    let by = h * 0.5 - r;
    let qx = cx.abs() - bx;
    let qy = cy.abs() - by;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

fn draw_rounded_rect_border(
    card: &mut RgbaImage,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    radius: u32,
    color: [u8; 3],
    alpha: u8,
) {
    let r = radius as f32;
    let wf = w as f32;
    let hf = h as f32;
    for dy in 0..h {
        let py = y + dy;
        if py >= card.height() {
            break;
        }
        for dx in 0..w {
            let px = x + dx;
            if px >= card.width() {
                break;
            }
            let d = rounded_rect_sdf(dx as f32 + 0.5, dy as f32 + 0.5, wf, hf, r);
            if d > -1.75 && d < 0.75 {
                let cov = (1.0 - (d + 0.5).abs()).clamp(0.0, 1.0);
                let a = (alpha as f32 * cov).round() as u8;
                blend_rgb(card.get_pixel_mut(px, py), color, a);
            }
        }
    }
}

fn draw_rounded_shadow(
    card: &mut RgbaImage,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    radius: u32,
    max_alpha: u8,
) {
    let pad = 22i32;
    let r = radius as f32;
    let wf = w as f32;
    let hf = h as f32;
    for dy in -pad..(h as i32 + pad) {
        let py = y as i32 + dy;
        if py < 0 || py >= card.height() as i32 {
            continue;
        }
        for dx in -pad..(w as i32 + pad) {
            let px = x as i32 + dx;
            if px < 0 || px >= card.width() as i32 {
                continue;
            }
            let d = rounded_rect_sdf(dx as f32 + 0.5, dy as f32 + 0.5, wf, hf, r);
            if d < pad as f32 {
                let falloff = (1.0 - (d.max(0.0) / pad as f32)).clamp(0.0, 1.0);
                let a = (max_alpha as f32 * falloff * falloff).round() as u8;
                blend_rgb(card.get_pixel_mut(px as u32, py as u32), [0, 0, 0], a);
            }
        }
    }
}

fn overlay_rounded(card: &mut RgbaImage, tile: &RgbaImage, x: u32, y: u32, radius: u32) {
    let w = tile.width();
    let h = tile.height();
    let wf = w as f32;
    let hf = h as f32;
    let r = radius as f32;
    for dy in 0..h {
        let py = y + dy;
        if py >= card.height() {
            break;
        }
        for dx in 0..w {
            let px = x + dx;
            if px >= card.width() {
                break;
            }
            let d = rounded_rect_sdf(dx as f32 + 0.5, dy as f32 + 0.5, wf, hf, r);
            if d < 0.75 {
                let cov = (0.75 - d).clamp(0.0, 1.0);
                let src = tile.get_pixel(dx, dy).0;
                let a = (src[3] as f32 * cov).round() as u8;
                blend_rgb(card.get_pixel_mut(px, py), [src[0], src[1], src[2]], a);
            }
        }
    }
}

fn blend_rgb(target: &mut Rgba<u8>, color: [u8; 3], alpha: u8) {
    let alpha = alpha as u32;
    let inverse = 255 - alpha;
    for (channel, source) in target.0[..3].iter_mut().zip(color) {
        *channel = ((source as u32 * alpha + *channel as u32 * inverse) / 255) as u8;
    }
    target.0[3] = 255;
}

fn truncate_ellipsis(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let cut = max_chars.saturating_sub(1);
    let mut out: String = trimmed.chars().take(cut).collect();
    if let Some(space) = out.rfind(' ') {
        if space > cut / 2 {
            out.truncate(space);
        }
    }
    let out = out.trim_end_matches([' ', ',', '-', '(', '[', '/']);
    format!("{out}…")
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn draw_text_layer(
    card: &mut RgbaImage,
    card_w: u32,
    card_h: u32,
    _panel_x: u32,
    _panel_y: u32,
    panel_w: u32,
    panel_h: u32,
    cover_size: u32,
    title: &str,
    artist: &str,
    quote: &str,
    palette: CardColors,
    show_brand: bool,
) -> Result<(), String> {
    let width = card_w as i32;
    let height = card_h as i32;
    let text_pixels = vec![0u8; card_w as usize * card_h as usize * 4];
    let mut token = 0usize;
    let input = GdiplusStartupInput {
        GdiplusVersion: 1,
        ..Default::default()
    };
    let startup_status = unsafe { GdiplusStartup(&mut token, &input, ptr::null_mut()) };
    let mut bitmap: *mut GpBitmap = ptr::null_mut();
    let mut graphics: *mut GpGraphics = ptr::null_mut();
    let mut family: *mut GpFontFamily = ptr::null_mut();
    let mut title_font: *mut GpFont = ptr::null_mut();
    let mut artist_font: *mut GpFont = ptr::null_mut();
    let mut body_font: *mut GpFont = ptr::null_mut();
    let mut footer_font: *mut GpFont = ptr::null_mut();
    let mut primary_brush: *mut GpSolidFill = ptr::null_mut();
    let mut secondary_brush: *mut GpSolidFill = ptr::null_mut();
    let mut muted_brush: *mut GpSolidFill = ptr::null_mut();
    let mut format: *mut GpStringFormat = ptr::null_mut();

    let display_title = truncate_ellipsis(title, 34);
    let display_artist = truncate_ellipsis(artist, 42);

    let line_count = quote.lines().count();
    let char_count = quote.chars().count();
    let quote_size = if char_count > 340 || line_count > 7 {
        36.0
    } else if char_count > 220 || line_count > 5 {
        44.0
    } else if char_count > 120 || line_count > 3 {
        52.0
    } else {
        60.0
    };

    let result = (|| -> Result<(), String> {
        check(startup_status)?;
        unsafe {
            check(GdipCreateBitmapFromScan0(
                width,
                height,
                width * 4,
                0x000E200B, // PixelFormat32bppPARGB
                Some(text_pixels.as_ptr()),
                &mut bitmap,
            ))?;
            check(GdipGetImageGraphicsContext(
                bitmap as *mut GpImage,
                &mut graphics,
            ))?;
            check(GdipGraphicsClear(graphics, 0))?;
            check(GdipCreateFontFamilyFromName(
                w!("Segoe UI"),
                ptr::null_mut(),
                &mut family,
            ))?;
            check(GdipCreateFont(family, 34.0, 1, UnitPixel, &mut title_font))?;
            check(GdipCreateFont(family, 25.0, 0, UnitPixel, &mut artist_font))?;
            check(GdipCreateFont(
                family,
                quote_size,
                1, // Bold Spotify-style lyrics
                UnitPixel,
                &mut body_font,
            ))?;
            check(GdipCreateFont(family, 22.0, 1, UnitPixel, &mut footer_font))?;
            check(GdipCreateSolidFill(
                palette.primary_text,
                &mut primary_brush,
            ))?;
            check(GdipCreateSolidFill(
                palette.secondary_text,
                &mut secondary_brush,
            ))?;
            check(GdipCreateSolidFill(palette.muted_text, &mut muted_brush))?;
            check(GdipCreateStringFormat(0, 0, &mut format))?;
            check(GdipSetTextRenderingHint(
                graphics,
                TextRenderingHintAntiAlias,
            ))?;

            let inner_x = 84.0f32;
            let inner_y: f32 = if panel_h >= 1800 {
                140.0
            } else if panel_h >= 1200 {
                96.0
            } else {
                84.0
            };
            let inner_w = (panel_w as f32 - inner_x * 2.0).max(200.0);

            // Header metadata beside rounded artwork (cleanly spaced, never colliding)
            let meta_x = inner_x + cover_size as f32 + 30.0;
            let meta_w = (inner_w - cover_size as f32 - 30.0).max(200.0);
            check(GdipSetStringFormatAlign(format, StringAlignmentNear))?;
            draw_string(
                graphics,
                format,
                primary_brush as *const GpBrush,
                title_font,
                &display_title,
                RectF {
                    X: meta_x,
                    Y: inner_y + 22.0,
                    Width: meta_w,
                    Height: 48.0,
                },
            )?;
            draw_string(
                graphics,
                format,
                secondary_brush as *const GpBrush,
                artist_font,
                &display_artist,
                RectF {
                    X: meta_x,
                    Y: inner_y + 78.0,
                    Width: meta_w,
                    Height: 38.0,
                },
            )?;

            // Vertically center the bold lyric quote block inside the middle canvas
            let area_top = inner_y + cover_size as f32 + 56.0;
            let footer_y = (panel_h as f32 - inner_y - 36.0).max(area_top + 220.0);
            let avail_h = (footer_y - area_top - 40.0).max(220.0);
            let chars_per_line = (inner_w / (quote_size * 0.56)).max(14.0);
            let est_wrapped_lines: f32 = quote
                .lines()
                .map(|line| ((line.chars().count().max(1) as f32) / chars_per_line).ceil())
                .sum();
            let est_text_h = (est_wrapped_lines * quote_size * 1.38).min(avail_h);
            let quote_top = area_top + ((avail_h - est_text_h) * 0.48).max(0.0);
            let quote_height = (footer_y - quote_top - 24.0).max(200.0);
            let align = if line_count <= 2 && char_count <= 90 {
                StringAlignmentCenter
            } else {
                StringAlignmentNear
            };
            check(GdipSetStringFormatAlign(format, align))?;
            draw_string(
                graphics,
                format,
                primary_brush as *const GpBrush,
                body_font,
                quote,
                RectF {
                    X: inner_x,
                    Y: quote_top,
                    Width: inner_w,
                    Height: quote_height,
                },
            )?;

            // Optional minimal footer mark
            if show_brand {
                check(GdipSetStringFormatAlign(format, StringAlignmentNear))?;
                draw_string(
                    graphics,
                    format,
                    muted_brush as *const GpBrush,
                    footer_font,
                    "Music Player",
                    RectF {
                        X: inner_x,
                        Y: footer_y,
                        Width: inner_w,
                        Height: 36.0,
                    },
                )?;
            }

            check(GdipFlush(graphics, FlushIntentionSync))?;
        }
        Ok(())
    })();

    unsafe {
        if !format.is_null() {
            GdipDeleteStringFormat(format);
        }
        if !muted_brush.is_null() {
            GdipDeleteBrush(muted_brush as *mut GpBrush);
        }
        if !secondary_brush.is_null() {
            GdipDeleteBrush(secondary_brush as *mut GpBrush);
        }
        if !primary_brush.is_null() {
            GdipDeleteBrush(primary_brush as *mut GpBrush);
        }
        if !footer_font.is_null() {
            GdipDeleteFont(footer_font);
        }
        if !body_font.is_null() {
            GdipDeleteFont(body_font);
        }
        if !artist_font.is_null() {
            GdipDeleteFont(artist_font);
        }
        if !title_font.is_null() {
            GdipDeleteFont(title_font);
        }
        if !family.is_null() {
            GdipDeleteFontFamily(family);
        }
        if !graphics.is_null() {
            GdipDeleteGraphics(graphics);
        }
        if !bitmap.is_null() {
            GdipDisposeImage(bitmap as *mut GpImage);
        }
        if token != 0 {
            GdiplusShutdown(token);
        }
    }
    result?;

    for (background, text_pixel) in card.pixels_mut().zip(text_pixels.chunks_exact(4)) {
        let alpha = text_pixel[3] as u16;
        let inverse = 255 - alpha;
        // GDI+ stores the premultiplied overlay as BGRA on little-endian Windows.
        let red = text_pixel[2] as u16;
        let green = text_pixel[1] as u16;
        let blue = text_pixel[0] as u16;
        background.0[0] = (red + background.0[0] as u16 * inverse / 255).min(255) as u8;
        background.0[1] = (green + background.0[1] as u16 * inverse / 255).min(255) as u8;
        background.0[2] = (blue + background.0[2] as u16 * inverse / 255).min(255) as u8;
    }
    Ok(())
}

#[cfg(windows)]
fn draw_string(
    graphics: *mut GpGraphics,
    format: *mut GpStringFormat,
    brush: *const GpBrush,
    font: *mut GpFont,
    text: &str,
    bounds: RectF,
) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        check(GdipDrawString(
            graphics,
            PCWSTR(wide.as_ptr()),
            -1,
            font,
            &bounds,
            format,
            brush,
        ))
    }
}

#[cfg(windows)]
fn check(status: Status) -> Result<(), String> {
    if status.0 == 0 {
        Ok(())
    } else {
        Err(format!("Windows text rendering failed ({})", status.0))
    }
}


#[cfg(not(windows))]
#[allow(clippy::too_many_arguments)]
fn draw_text_layer(
    card: &mut RgbaImage,
    _card_w: u32,
    _card_h: u32,
    _panel_x: u32,
    _panel_y: u32,
    panel_w: u32,
    panel_h: u32,
    cover_size: u32,
    title: &str,
    artist: &str,
    quote: &str,
    palette: CardColors,
    show_brand: bool,
) -> Result<(), String> {
    use ab_glyph::{Font, FontRef, PxScale, ScaleFont};

    let font_candidates: &[&str] = &[
        // macOS
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
        // Linux
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/dejavu/DejaVuSans-Bold.ttf",
    ];
    let font_bytes = font_candidates
        .iter()
        .find_map(|path| std::fs::read(path).ok())
        .ok_or_else(|| "No system TrueType font found for lyric card rendering.".to_string())?;
    let font = FontRef::try_from_slice(&font_bytes)
        .map_err(|_| "Could not parse system font for lyric card rendering.".to_string())?;

    let argb_to_rgba = |c: u32| -> [u8; 4] {
        [
            ((c >> 16) & 0xFF) as u8,
            ((c >> 8) & 0xFF) as u8,
            (c & 0xFF) as u8,
            ((c >> 24) & 0xFF) as u8,
        ]
    };

    let draw_line = |img: &mut RgbaImage, text: &str, x0: f32, y0: f32, size: f32, color: [u8; 4]| {
        let scale = PxScale::from(size);
        let scaled = font.as_scaled(scale);
        let mut cursor_x = x0;
        let baseline = y0 + scaled.ascent();
        let mut prev: Option<ab_glyph::GlyphId> = None;
        for ch in text.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                cursor_x += scaled.kern(p, gid);
            }
            let glyph = gid.with_scale_and_position(scale, ab_glyph::point(cursor_x, baseline));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, cov| {
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    if px >= 0 && py >= 0 && (px as u32) < img.width() && (py as u32) < img.height() {
                        let a = ((cov * color[3] as f32).round() as u32).min(255) as u8;
                        blend_rgb(img.get_pixel_mut(px as u32, py as u32), [color[0], color[1], color[2]], a);
                    }
                });
            }
            cursor_x += scaled.h_advance(gid);
            prev = Some(gid);
        }
    };

    let inner_x = 84.0f32;
    let inner_y: f32 = if panel_h >= 1800 { 140.0 } else if panel_h >= 1200 { 96.0 } else { 84.0 };
    let inner_w = (panel_w as f32 - inner_x * 2.0).max(200.0);
    let meta_x = inner_x + cover_size as f32 + 30.0;

    let display_title = truncate_ellipsis(title, 34);
    let display_artist = truncate_ellipsis(artist, 42);
    draw_line(card, &display_title, meta_x, inner_y + 22.0, 34.0, argb_to_rgba(palette.primary_text));
    draw_line(card, &display_artist, meta_x, inner_y + 78.0, 25.0, argb_to_rgba(palette.secondary_text));

    let line_count = quote.lines().count();
    let char_count = quote.chars().count();
    let quote_size = if char_count > 340 || line_count > 7 {
        36.0
    } else if char_count > 220 || line_count > 5 {
        44.0
    } else if char_count > 120 || line_count > 3 {
        52.0
    } else {
        60.0
    };

    // Word-wrap quote lines to fit inner_w cleanly
    let max_chars = (inner_w / (quote_size * 0.56)).max(14.0) as usize;
    let mut wrapped = Vec::new();
    for raw_line in quote.lines() {
        let mut current = String::new();
        for word in raw_line.split_whitespace() {
            if !current.is_empty() && current.chars().count() + 1 + word.chars().count() > max_chars {
                wrapped.push(current);
                current = word.to_string();
            } else {
                if !current.is_empty() {
                    current.push(' ');
                }
                current.push_str(word);
            }
        }
        if !current.is_empty() {
            wrapped.push(current);
        }
    }

    let area_top = inner_y + cover_size as f32 + 56.0;
    let footer_y = (panel_h as f32 - inner_y - 36.0).max(area_top + 220.0);
    let avail_h = (footer_y - area_top - 40.0).max(220.0);
    let line_step = quote_size * 1.32;
    let total_h = (wrapped.len() as f32 * line_step).min(avail_h);
    let mut y = area_top + ((avail_h - total_h) * 0.48).max(0.0);
    let ink = argb_to_rgba(palette.primary_text);
    for line in wrapped {
        if y + quote_size > footer_y - 16.0 {
            break;
        }
        draw_line(card, &line, inner_x, y, quote_size, ink);
        y += line_step;
    }

    if show_brand {
        draw_line(card, "Music Player", inner_x, footer_y, 22.0, argb_to_rgba(palette.muted_text));
    }
    Ok(())
}

fn apply_rounded_corners(card: &mut RgbaImage, radius: u32) {
    let width = card.width();
    let height = card.height();
    let w = width as f32;
    let h = height as f32;
    let r = radius as f32;
    for (x, y, pixel) in card.enumerate_pixels_mut() {
        // Fast skip for pixels away from the four corners.
        if (x >= radius && x < width.saturating_sub(radius))
            || (y >= radius && y < height.saturating_sub(radius))
        {
            continue;
        }
        let d = rounded_rect_sdf(x as f32 + 0.5, y as f32 + 0.5, w, h, r);
        if d >= 0.75 {
            pixel.0[3] = 0;
        } else if d > -0.75 {
            let cov = (0.75 - d) / 1.5;
            pixel.0[3] = (pixel.0[3] as f32 * cov.clamp(0.0, 1.0)).round() as u8;
        }
    }
}
