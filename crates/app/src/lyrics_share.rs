//! Local PNG rendering for selected lyric lines.

use std::ptr;

use image::{imageops, ImageEncoder, Rgba, RgbaImage};
use music_player_core::Track;
use windows::core::{w, PCWSTR};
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

const CARD_WIDTH: u32 = 1080;
const CARD_HEIGHT: u32 = 1350;

/// Renders an Instagram-style 4:5 lyric card as a shareable PNG.
pub(crate) fn render_png(
    track: &Track,
    quote_lines: &[String],
    accent: [u8; 3],
) -> Result<Vec<u8>, String> {
    let quote = quote_lines
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if quote.is_empty() {
        return Err("Select at least one lyric line to share.".into());
    }
    if quote.chars().count() > 480 {
        return Err("Choose fewer lyric lines so the quote fits the share card.".into());
    }

    let cover = track
        .artwork_path
        .as_deref()
        .filter(|path| !path.trim().is_empty())
        .and_then(|path| image::open(path).ok())
        .map(|image| image.to_rgba8())
        .or_else(|| {
            image::load_from_memory(include_bytes!("../assets/MusicPlayer-dark.png"))
                .ok()
                .map(|image| image.to_rgba8())
        });
    let mut card = make_background(cover.as_ref());
    if let Some(cover) = cover {
        let cover_tile = resize_crop_to_fill(&cover, 216, 216, imageops::FilterType::Lanczos3);
        draw_cover_shadow(&mut card, 75, 98, 216);
        imageops::overlay(&mut card, &cover_tile, 78, 94);
        draw_cover_border(&mut card, 77, 93, 218);
    }
    draw_accent_rule(&mut card, accent);

    draw_text_layer(
        &mut card,
        &track.title,
        &track.artist,
        &track.album,
        &quote,
        accent,
    )?;

    let mut output = Vec::new();
    image::codecs::png::PngEncoder::new(&mut output)
        .write_image(
            card.as_raw(),
            CARD_WIDTH,
            CARD_HEIGHT,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|error| format!("Could not encode the lyric card as PNG: {error}"))?;
    Ok(output)
}

fn make_background(cover: Option<&RgbaImage>) -> RgbaImage {
    let mut background = cover.map_or_else(
        || RgbaImage::from_pixel(CARD_WIDTH, CARD_HEIGHT, Rgba([18, 21, 23, 255])),
        |cover| {
            let fill = resize_crop_to_fill(
                cover,
                CARD_WIDTH,
                CARD_HEIGHT,
                imageops::FilterType::Triangle,
            );
            imageops::blur(&fill, 34.0)
        },
    );
    for (x, y, pixel) in background.enumerate_pixels_mut() {
        let vertical = y as f32 / CARD_HEIGHT as f32;
        let vignette = 0.21 + vertical * 0.17;
        let edge = ((x as f32 / CARD_WIDTH as f32 - 0.5).abs() * 0.10).min(0.08);
        let keep = (vignette - edge).clamp(0.12, 0.34);
        pixel.0[0] = (pixel.0[0] as f32 * keep).round() as u8;
        pixel.0[1] = (pixel.0[1] as f32 * keep).round() as u8;
        pixel.0[2] = (pixel.0[2] as f32 * keep).round() as u8;
        pixel.0[3] = 255;
    }
    background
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

fn draw_cover_shadow(card: &mut RgbaImage, x: u32, y: u32, size: u32) {
    for dy in 0..size {
        for dx in 0..size {
            let shadow = card.get_pixel_mut(x + dx + 3, y + dy + 7);
            shadow.0[0] = (shadow.0[0] as u16 * 58 / 255) as u8;
            shadow.0[1] = (shadow.0[1] as u16 * 58 / 255) as u8;
            shadow.0[2] = (shadow.0[2] as u16 * 58 / 255) as u8;
        }
    }
}

fn draw_cover_border(card: &mut RgbaImage, x: u32, y: u32, size: u32) {
    for px in x..x + size {
        blend_rgb(card.get_pixel_mut(px, y), [255, 255, 255], 80);
        blend_rgb(card.get_pixel_mut(px, y + size - 1), [255, 255, 255], 80);
    }
    for py in y..y + size {
        blend_rgb(card.get_pixel_mut(x, py), [255, 255, 255], 80);
        blend_rgb(card.get_pixel_mut(x + size - 1, py), [255, 255, 255], 80);
    }
}

fn draw_accent_rule(card: &mut RgbaImage, accent: [u8; 3]) {
    for x in 80..1000 {
        let fade = if x < 150 {
            ((x - 80) * 255 / 70) as u8
        } else if x > 930 {
            ((1000 - x) * 255 / 70) as u8
        } else {
            255
        };
        for y in 390..393 {
            blend_rgb(card.get_pixel_mut(x, y), accent, fade);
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

fn draw_text_layer(
    card: &mut RgbaImage,
    title: &str,
    artist: &str,
    album: &str,
    quote: &str,
    accent: [u8; 3],
) -> Result<(), String> {
    let width = CARD_WIDTH as i32;
    let height = CARD_HEIGHT as i32;
    let text_pixels = vec![0u8; CARD_WIDTH as usize * CARD_HEIGHT as usize * 4];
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
    let mut body_font: *mut GpFont = ptr::null_mut();
    let mut quiet_font: *mut GpFont = ptr::null_mut();
    let mut white_brush: *mut GpSolidFill = ptr::null_mut();
    let mut muted_brush: *mut GpSolidFill = ptr::null_mut();
    let mut accent_brush: *mut GpSolidFill = ptr::null_mut();
    let mut format: *mut GpStringFormat = ptr::null_mut();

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
            check(GdipCreateFont(
                family,
                42.0,
                1, // Bold
                UnitPixel,
                &mut title_font,
            ))?;
            let quote_size = if quote.chars().count() > 320 {
                36.0
            } else if quote.chars().count() > 180 {
                42.0
            } else {
                50.0
            };
            check(GdipCreateFont(
                family,
                quote_size,
                0,
                UnitPixel,
                &mut body_font,
            ))?;
            check(GdipCreateFont(family, 23.0, 0, UnitPixel, &mut quiet_font))?;
            check(GdipCreateSolidFill(0xFFF7F8F5, &mut white_brush))?;
            check(GdipCreateSolidFill(0xD7E3E5DE, &mut muted_brush))?;
            let accent_argb = 0xFF00_0000
                | ((accent[0] as u32) << 16)
                | ((accent[1] as u32) << 8)
                | accent[2] as u32;
            check(GdipCreateSolidFill(accent_argb, &mut accent_brush))?;
            check(GdipCreateStringFormat(0, 0, &mut format))?;
            check(GdipSetTextRenderingHint(
                graphics,
                TextRenderingHintAntiAlias,
            ))?;

            check(GdipSetStringFormatAlign(format, StringAlignmentNear))?;
            draw_string(
                graphics,
                format,
                accent_brush as *const GpBrush,
                title_font,
                "LYRIC MOMENT",
                RectF {
                    X: 332.0,
                    Y: 105.0,
                    Width: 650.0,
                    Height: 42.0,
                },
            )?;
            draw_string(
                graphics,
                format,
                white_brush as *const GpBrush,
                title_font,
                title,
                RectF {
                    X: 332.0,
                    Y: 150.0,
                    Width: 670.0,
                    Height: 104.0,
                },
            )?;
            draw_string(
                graphics,
                format,
                muted_brush as *const GpBrush,
                quiet_font,
                artist,
                RectF {
                    X: 334.0,
                    Y: 270.0,
                    Width: 660.0,
                    Height: 40.0,
                },
            )?;
            if !album.trim().is_empty() {
                draw_string(
                    graphics,
                    format,
                    muted_brush as *const GpBrush,
                    quiet_font,
                    album,
                    RectF {
                        X: 334.0,
                        Y: 312.0,
                        Width: 660.0,
                        Height: 36.0,
                    },
                )?;
            }

            check(GdipSetStringFormatAlign(format, StringAlignmentCenter))?;
            draw_string(
                graphics,
                format,
                white_brush as *const GpBrush,
                body_font,
                quote,
                RectF {
                    X: 92.0,
                    Y: 500.0,
                    Width: 896.0,
                    Height: 590.0,
                },
            )?;
            check(GdipSetStringFormatAlign(format, StringAlignmentNear))?;
            draw_string(
                graphics,
                format,
                muted_brush as *const GpBrush,
                quiet_font,
                "Shared from Music Player",
                RectF {
                    X: 82.0,
                    Y: 1230.0,
                    Width: 900.0,
                    Height: 42.0,
                },
            )?;
            check(GdipFlush(graphics, FlushIntentionSync))?;
        }
        Ok(())
    })();

    unsafe {
        if !format.is_null() {
            GdipDeleteStringFormat(format);
        }
        if !accent_brush.is_null() {
            GdipDeleteBrush(accent_brush as *mut windows::Win32::Graphics::GdiPlus::GpBrush);
        }
        if !muted_brush.is_null() {
            GdipDeleteBrush(muted_brush as *mut windows::Win32::Graphics::GdiPlus::GpBrush);
        }
        if !white_brush.is_null() {
            GdipDeleteBrush(white_brush as *mut windows::Win32::Graphics::GdiPlus::GpBrush);
        }
        if !quiet_font.is_null() {
            GdipDeleteFont(quiet_font);
        }
        if !body_font.is_null() {
            GdipDeleteFont(body_font);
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

fn check(status: Status) -> Result<(), String> {
    if status.0 == 0 {
        Ok(())
    } else {
        Err(format!("Windows text rendering failed ({})", status.0))
    }
}
