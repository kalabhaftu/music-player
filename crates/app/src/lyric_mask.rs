//! Cache inactive text as alpha only. Theme changes and scrolling reuse the mask.
use ab_glyph::{point, Font, FontArc, PxScale, ScaleFont};
use slint::{Image, Rgba8Pixel, SharedPixelBuffer, SharedString};
use std::{cell::RefCell, collections::VecDeque, sync::OnceLock};

#[derive(PartialEq)]
struct Mask(SharedString, i32, i32, i32, bool, i32);

thread_local! {
    static MASKS: RefCell<VecDeque<(Mask, Image)>> = const { RefCell::new(VecDeque::new()) };
}

pub(crate) fn render(
    text: SharedString,
    width: i32,
    height: i32,
    size: i32,
    left: bool,
    radius: i32,
) -> Image {
    let key = Mask(text, width, height, size, left, radius);
    MASKS.with_borrow_mut(|cache| {
        if let Some((_, image)) = cache.iter().find(|(k, _)| k == &key) {
            return image.clone();
        }
        let image = raster(&key).unwrap_or_default();
        if cache.len() >= 24 {
            cache.pop_front();
        }
        cache.push_back((key, image.clone()));
        image
    })
}

fn raster(key: &Mask) -> Option<Image> {
    let Mask(ref text, width, height, size, left, radius) = *key;
    // Keep native shaping for complex scripts and unusually large paragraphs.
    if width <= 0
        || size <= 0
        || height <= 0
        || width.saturating_mul(height) > 400_000
        || text
            .chars()
            .any(|ch| ch > '\u{052f}' && !matches!(ch, '\u{2000}'..='\u{206f}'))
    {
        return None;
    }
    static FONT: OnceLock<Option<FontArc>> = OnceLock::new();
    let font = FONT
        .get_or_init(|| {
            [
                r"C:\Windows\Fonts\segoeuib.ttf",
                "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            ]
            .iter()
            .find_map(|path| FontArc::try_from_vec(std::fs::read(path).ok()?).ok())
        })
        .as_ref()?;
    // Half-resolution masks are already low-pass filtered. Never downsample the focused line.
    let (w, h) = ((width as u32).div_ceil(2), (height as u32).div_ceil(2));
    let scale = PxScale::from(size as f32 * 0.61);
    let scaled = font.as_scaled(scale);
    let advance = |ch| scaled.h_advance(scaled.glyph_id(ch));
    let mut rows = Vec::new();
    let mut row = String::new();
    let mut len = 0.0;
    for word in text.split_whitespace() {
        if word.chars().any(|ch| scaled.glyph_id(ch).0 == 0) {
            return None;
        }
        let run = word.chars().map(advance).sum::<f32>();
        if run > w as f32 {
            if !row.is_empty() {
                rows.push((std::mem::take(&mut row), len));
                len = 0.0;
            }
            for ch in word.chars() {
                if !row.is_empty() && len + advance(ch) > w as f32 {
                    rows.push((std::mem::take(&mut row), len));
                    len = 0.0;
                }
                row.push(ch);
                len += advance(ch);
            }
            continue;
        }
        if !row.is_empty() && len + advance(' ') + run > w as f32 {
            rows.push((std::mem::take(&mut row), len));
            len = 0.0;
        }
        if !row.is_empty() {
            row.push(' ');
            len += advance(' ');
        }
        row.push_str(word);
        len += run;
    }
    rows.push((row, len));
    // Slint and the platform font can wrap a long line at different words.
    // Fit the mask to the measured box instead of switching off blur mid-verse.
    let step = (h as f32 / rows.len() as f32).min(scale.y * 1.2);
    let top = (h as f32 - step * rows.len() as f32) * 0.5;
    let fit = (step / scale.y).min(1.0);
    let scale = PxScale::from(scale.y * fit);
    let scaled = font.as_scaled(scale);
    let mut mask = image::GrayImage::new(w, h);
    for (i, (row, len)) in rows.iter().enumerate() {
        let mut x = if left { 0.0 } else { (w as f32 - len * fit) / 2.0 };
        let y = top + (i as f32 + 0.5) * step + (scaled.ascent() + scaled.descent()) / 2.0;
        for ch in row.chars() {
            let glyph = scaled
                .glyph_id(ch)
                .with_scale_and_position(scale, point(x, y));
            if let Some(outline) = font.outline_glyph(glyph) {
                let origin = outline.px_bounds().min;
                outline.draw(|dx, dy, coverage| {
                    let x = (origin.x as i32 + dx as i32) as u32;
                    let y = (origin.y as i32 + dy as i32) as u32;
                    if let Some(pixel) = mask.get_pixel_mut_checked(x, y) {
                        pixel[0] = pixel[0].max((coverage * 255.0) as u8);
                    }
                });
            }
            x += scaled.h_advance(scaled.glyph_id(ch));
        }
    }
    let blurred = image::imageops::blur(&mask, (radius as f32 / 20.0).max(0.55));
    let mut rgba = SharedPixelBuffer::<Rgba8Pixel>::new(w, h);
    for (pixel, &alpha) in rgba.make_mut_slice().iter_mut().zip(blurred.as_raw()) {
        *pixel = Rgba8Pixel::new(255, 255, 255, alpha);
    }
    Some(Image::from_rgba8(rgba))
}
