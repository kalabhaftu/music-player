#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

#[derive(Debug, Clone, Copy)]
struct Lab {
    l: f64,
    a: f64,
    b: f64,
}

#[derive(Debug, Clone, Copy)]
struct Hsl {
    h: f64, // 0.0..360.0
    s: f64, // 0.0..1.0
    l: f64, // 0.0..1.0
}

#[derive(Debug, Clone, Copy)]
pub struct ThemeConfig {
    pub sample_size: u32,
    pub k: usize,
    pub iterations: usize,
    pub primary_contrast: f64,
    pub secondary_contrast: f64,
    pub muted_contrast: f64,
    pub saturation_boost: f64,
    pub bg_min_lightness: f64,
    pub bg_max_lightness: f64,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            sample_size: 64,
            k: 8,
            iterations: 12,
            primary_contrast: 7.0,
            secondary_contrast: 4.5,
            muted_contrast: 2.0,
            saturation_boost: 1.0,
            bg_min_lightness: 0.14,
            bg_max_lightness: 0.80,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Cluster {
    pub color: Rgb,
    pub share: f64,
    pub border_ratio: f64,
    lab: Lab,
    hsl: Hsl,
}

#[derive(Debug, Clone)]
pub struct AdaptiveTheme {
    pub background: Rgb,
    pub primary: Rgb,
    pub secondary: Rgb,
    pub muted: Rgb,
    pub is_light: bool,
    pub is_monochrome: bool,
    pub contrast_primary: f64,
    pub contrast_secondary: f64,
    pub palette: Vec<Cluster>,
}

struct SamplePixel {
    lab: Lab,
    is_border: bool,
}

struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / ((1u64 << 53) as f64))
    }
}

/// Extracts an adaptive theme from a packed 8-bit RGBA buffer (`rgba.len() >= width * height * 4`).
pub fn extract_adaptive_theme(
    rgba: &[u8],
    width: u32,
    height: u32,
    config: &ThemeConfig,
) -> AdaptiveTheme {
    let samples = sample_center_crop(rgba, width, height, config.sample_size);
    if samples.is_empty() {
        return monochrome_fallback(Vec::new(), config);
    }

    let palette = kmeans_plus_plus(&samples, config.k, config.iterations);
    if palette.is_empty() {
        return monochrome_fallback(palette, config);
    }

    // Monochrome detection via share-weighted Lab chroma
    let weighted_chroma: f64 = palette
        .iter()
        .map(|c| c.share * lab_chroma(c.lab))
        .sum();

    let low_chroma_share: f64 = palette
        .iter()
        .filter(|c| lab_chroma(c.lab) < 12.0)
        .map(|c| c.share)
        .sum();

    if weighted_chroma < 10.0 || low_chroma_share > 0.92 {
        return monochrome_fallback(palette, config);
    }

    // Score clusters for background suitability, penalizing extremes and borders
    let bg_index = palette
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| {
            score_background_cluster(a).total_cmp(&score_background_cluster(b))
        })
        .map(|(i, _)| i)
        .unwrap_or(0);

    let bg_cluster = &palette[bg_index];
    let background = normalize_background(bg_cluster.hsl, config);
    let bg_hsl = rgb_to_hsl(background);
    let is_light = relative_luminance(background) > 0.32;

    // Search for a hue-distinct vibrant accent cluster for Primary foreground
    let accent_candidate = palette
        .iter()
        .enumerate()
        .filter(|(i, c)| {
            *i != bg_index
                && c.share >= 0.03
                && c.hsl.s >= 0.30
                && hue_distance(c.hsl.h, bg_hsl.h) >= 35.0
        })
        .max_by(|(_, a), (_, b)| {
            let sa = a.share.sqrt() * a.hsl.s * (hue_distance(a.hsl.h, bg_hsl.h) / 180.0);
            let sb = b.share.sqrt() * b.hsl.s * (hue_distance(b.hsl.h, bg_hsl.h) / 180.0);
            sa.total_cmp(&sb)
        })
        .map(|(_, c)| c.hsl);

    let primary_seed = match accent_candidate {
        Some(mut accent) => {
            if !is_light {
                // Keep dark-mode accents luminous and crisp rather than muddy
                accent.s = accent.s.min(0.65);
            }
            accent
        }
        None => Hsl {
            h: bg_hsl.h,
            s: (bg_hsl.s * 0.25).min(0.20),
            l: bg_hsl.l,
        },
    };

    let primary = solve_contrast_color(
        primary_seed,
        background,
        config.primary_contrast,
        is_light,
        accent_candidate.is_some(),
    );

    // Monochromatic secondary & muted tokens derived from background hue
    let secondary_seed = Hsl {
        h: bg_hsl.h,
        s: (bg_hsl.s * 0.45).min(0.40),
        l: bg_hsl.l,
    };
    let secondary = solve_contrast_color(
        secondary_seed,
        background,
        config.secondary_contrast,
        is_light,
        false,
    );

    let muted_seed = Hsl {
        h: bg_hsl.h,
        s: (bg_hsl.s * 0.35).min(0.30),
        l: bg_hsl.l,
    };
    let muted = solve_contrast_color(
        muted_seed,
        background,
        config.muted_contrast,
        is_light,
        false,
    );

    AdaptiveTheme {
        background,
        primary,
        secondary,
        muted,
        is_light,
        is_monochrome: false,
        contrast_primary: contrast_ratio(primary, background),
        contrast_secondary: contrast_ratio(secondary, background),
        palette,
    }
}

/// Shifts an RGB color's HSL lightness by `delta` (clamped to [0.02, 0.98])
/// for deriving layered UI surfaces (sidebar, panel, raised, hover, control).
pub(crate) fn shift_surface_lightness(rgb: Rgb, delta: f64) -> Rgb {
    let mut hsl = rgb_to_hsl(rgb);
    hsl.l = (hsl.l + delta).clamp(0.02, 0.98);
    hsl_to_rgb(hsl)
}

fn monochrome_fallback(palette: Vec<Cluster>, config: &ThemeConfig) -> AdaptiveTheme {
    let background = Rgb::new(0x2C, 0x2C, 0x2C);
    let base = Hsl { h: 0.0, s: 0.0, l: 0.17 };

    let primary = solve_contrast_color(base, background, config.primary_contrast, false, false);
    let secondary = solve_contrast_color(base, background, config.secondary_contrast, false, false);
    let muted = solve_contrast_color(base, background, config.muted_contrast, false, false);

    AdaptiveTheme {
        background,
        primary,
        secondary,
        muted,
        is_light: false,
        is_monochrome: true,
        contrast_primary: contrast_ratio(primary, background),
        contrast_secondary: contrast_ratio(secondary, background),
        palette,
    }
}

fn sample_center_crop(rgba: &[u8], width: u32, height: u32, size: u32) -> Vec<SamplePixel> {
    if width == 0 || height == 0 || size == 0 {
        return Vec::new();
    }
    let expected = (width as usize) * (height as usize) * 4;
    if rgba.len() < expected {
        return Vec::new();
    }

    let side = width.min(height);
    let ox = (width - side) / 2;
    let oy = (height - side) / 2;
    let border_margin = (size / 10).max(2);

    let mut samples = Vec::with_capacity((size * size) as usize);

    for dy in 0..size {
        let sy = oy + (((dy as f64 + 0.5) * side as f64) / size as f64) as u32;
        let sy = sy.min(height - 1);

        for dx in 0..size {
            let sx = ox + (((dx as f64 + 0.5) * side as f64) / size as f64) as u32;
            let sx = sx.min(width - 1);

            let idx = ((sy as usize) * (width as usize) + (sx as usize)) * 4;
            if rgba[idx + 3] < 128 {
                continue;
            }

            let rgb = Rgb::new(rgba[idx], rgba[idx + 1], rgba[idx + 2]);
            let is_border = dx < border_margin
                || dx >= size - border_margin
                || dy < border_margin
                || dy >= size - border_margin;

            samples.push(SamplePixel {
                lab: rgb_to_lab(rgb),
                is_border,
            });
        }
    }

    samples
}

fn kmeans_plus_plus(samples: &[SamplePixel], k: usize, iterations: usize) -> Vec<Cluster> {
    let k = k.min(samples.len()).max(1);
    let mut rng = XorShift64::new(0x9E37_79B9_7F4A_7C15);

    // Deterministic K-Means++ initialization
    let mut centroids = Vec::with_capacity(k);
    centroids.push(samples[samples.len() / 2].lab);

    let mut min_dist_sq = vec![f64::INFINITY; samples.len()];

    for _ in 1..k {
        let last = *centroids.last().unwrap();
        let mut total_dist = 0.0;

        for (i, s) in samples.iter().enumerate() {
            let d = lab_dist_sq(s.lab, last);
            if d < min_dist_sq[i] {
                min_dist_sq[i] = d;
            }
            total_dist += min_dist_sq[i];
        }

        if total_dist <= 1e-9 {
            break;
        }

        let mut threshold = rng.next_f64() * total_dist;
        let mut chosen = samples.len() - 1;
        for (i, &d) in min_dist_sq.iter().enumerate() {
            threshold -= d;
            if threshold <= 0.0 {
                chosen = i;
                break;
            }
        }
        centroids.push(samples[chosen].lab);
    }

    let k = centroids.len();
    let mut assignments = vec![0usize; samples.len()];

    for _ in 0..iterations {
        let mut sum_l = vec![0.0; k];
        let mut sum_a = vec![0.0; k];
        let mut sum_b = vec![0.0; k];
        let mut counts = vec![0usize; k];
        let mut changed = false;

        for (i, s) in samples.iter().enumerate() {
            let mut best_c = 0;
            let mut best_d = f64::INFINITY;

            for (c_idx, &cent) in centroids.iter().enumerate() {
                let d = lab_dist_sq(s.lab, cent);
                if d < best_d {
                    best_d = d;
                    best_c = c_idx;
                }
            }

            if assignments[i] != best_c {
                assignments[i] = best_c;
                changed = true;
            }

            sum_l[best_c] += s.lab.l;
            sum_a[best_c] += s.lab.a;
            sum_b[best_c] += s.lab.b;
            counts[best_c] += 1;
        }

        for c in 0..k {
            if counts[c] > 0 {
                let n = counts[c] as f64;
                centroids[c] = Lab {
                    l: sum_l[c] / n,
                    a: sum_a[c] / n,
                    b: sum_b[c] / n,
                };
            }
        }

        if !changed {
            break;
        }
    }

    let mut counts = vec![0usize; k];
    let mut border_counts = vec![0usize; k];
    for (i, &c) in assignments.iter().enumerate() {
        counts[c] += 1;
        if samples[i].is_border {
            border_counts[c] += 1;
        }
    }

    let total = samples.len() as f64;
    let mut clusters: Vec<Cluster> = centroids
        .into_iter()
        .enumerate()
        .filter(|(i, _)| counts[*i] > 0)
        .map(|(i, lab)| {
            let color = lab_to_rgb(lab);
            Cluster {
                color,
                share: counts[i] as f64 / total,
                border_ratio: border_counts[i] as f64 / counts[i] as f64,
                lab,
                hsl: rgb_to_hsl(color),
            }
        })
        .collect();

    clusters.sort_by(|a, b| b.share.total_cmp(&a.share));
    clusters
}

fn score_background_cluster(c: &Cluster) -> f64 {
    let chroma = lab_chroma(c.lab);

    let extreme_penalty = if c.hsl.l < 0.08 || c.hsl.l > 0.90 {
        0.15
    } else if c.hsl.l < 0.12 || c.hsl.l > 0.84 {
        0.55
    } else {
        1.0
    };

    let border_penalty = if c.border_ratio > 0.55 && (c.hsl.l < 0.12 || c.hsl.l > 0.85) {
        0.25
    } else if c.border_ratio > 0.65 {
        0.60
    } else {
        1.0
    };

    let chroma_weight = 0.40 + 0.60 * (chroma / 55.0).min(1.5);
    c.share * chroma_weight * extreme_penalty * border_penalty
}

fn normalize_background(mut hsl: Hsl, config: &ThemeConfig) -> Rgb {
    hsl.s = (hsl.s * config.saturation_boost).clamp(0.0, 1.0);

    if hsl.l > 0.58 && hsl.s > 0.25 {
        // Light pastel surface (e.g. bright teal/mint covers)
        hsl.l = hsl.l.clamp(0.68, config.bg_max_lightness);
        hsl.s = hsl.s.clamp(0.32, 0.72);
    } else {
        // Rich dark / midtone surface
        hsl.l = hsl.l.clamp(config.bg_min_lightness, 0.36);
        hsl.s = hsl.s.clamp(0.22, 0.78);
    }

    hsl_to_rgb(hsl)
}

/// Binary searches HSL lightness to meet `target_contrast` while preserving hue/saturation.
fn solve_contrast_color(
    seed: Hsl,
    bg: Rgb,
    target_contrast: f64,
    is_light_bg: bool,
    keep_if_passing: bool,
) -> Rgb {
    if keep_if_passing {
        let initial = hsl_to_rgb(seed);
        if contrast_ratio(initial, bg) >= target_contrast {
            return initial;
        }
    }

    if is_light_bg {
        let mut lo = 0.0;
        let mut hi = seed.l.clamp(0.0, 1.0);

        if contrast_ratio(hsl_to_rgb(Hsl { l: 0.0, ..seed }), bg) < target_contrast {
            return Rgb::new(0, 0, 0);
        }

        for _ in 0..24 {
            let mid = (lo + hi) * 0.5;
            let candidate = hsl_to_rgb(Hsl { l: mid, ..seed });
            if contrast_ratio(candidate, bg) >= target_contrast {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        hsl_to_rgb(Hsl { l: lo, ..seed })
    } else {
        let mut lo = seed.l.clamp(0.0, 1.0);
        let mut hi = 1.0;

        if contrast_ratio(hsl_to_rgb(Hsl { l: 1.0, ..seed }), bg) < target_contrast {
            return Rgb::new(255, 255, 255);
        }

        for _ in 0..24 {
            let mid = (lo + hi) * 0.5;
            let candidate = hsl_to_rgb(Hsl { l: mid, ..seed });
            if contrast_ratio(candidate, bg) >= target_contrast {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hsl_to_rgb(Hsl { l: hi, ..seed })
    }
}

// --- Color Math ---

fn srgb_to_linear(v: u8) -> f64 {
    let c = v as f64 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f64) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

fn rgb_to_lab(rgb: Rgb) -> Lab {
    let r = srgb_to_linear(rgb.r);
    let g = srgb_to_linear(rgb.g);
    let b = srgb_to_linear(rgb.b);

    let x = (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047;
    let y = (0.2126729 * r + 0.7151522 * g + 0.0721750 * b) / 1.00000;
    let z = (0.0193339 * r + 0.1191920 * g + 0.9503041 * b) / 1.08883;

    let f = |t: f64| {
        if t > 0.008856 {
            t.cbrt()
        } else {
            7.787 * t + 16.0 / 116.0
        }
    };

    let fx = f(x);
    let fy = f(y);
    let fz = f(z);

    Lab {
        l: 116.0 * fy - 16.0,
        a: 500.0 * (fx - fy),
        b: 200.0 * (fy - fz),
    }
}

fn lab_to_rgb(lab: Lab) -> Rgb {
    let fy = (lab.l + 16.0) / 116.0;
    let fx = lab.a / 500.0 + fy;
    let fz = fy - lab.b / 200.0;

    let inv = |t: f64| {
        let t3 = t * t * t;
        if t3 > 0.008856 {
            t3
        } else {
            (t - 16.0 / 116.0) / 7.787
        }
    };

    let x = 0.95047 * inv(fx);
    let y = 1.00000 * inv(fy);
    let z = 1.08883 * inv(fz);

    let r = 3.2404542 * x - 1.5371385 * y - 0.4985314 * z;
    let g = -0.9692660 * x + 1.8760108 * y + 0.0415560 * z;
    let b = 0.0556434 * x - 0.2040259 * y + 1.0572252 * z;

    Rgb::new(linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(b))
}

fn lab_dist_sq(a: Lab, b: Lab) -> f64 {
    let dl = a.l - b.l;
    let da = a.a - b.a;
    let db = a.b - b.b;
    dl * dl + da * da + db * db
}

fn lab_chroma(lab: Lab) -> f64 {
    (lab.a * lab.a + lab.b * lab.b).sqrt()
}

fn rgb_to_hsl(rgb: Rgb) -> Hsl {
    let r = rgb.r as f64 / 255.0;
    let g = rgb.g as f64 / 255.0;
    let b = rgb.b as f64 / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;

    if d < 1e-9 {
        return Hsl { h: 0.0, s: 0.0, l };
    }

    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };

    let mut h = if (max - r).abs() < 1e-9 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-9 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h *= 60.0;

    Hsl { h, s, l }
}

fn hsl_to_rgb(hsl: Hsl) -> Rgb {
    let c = (1.0 - (2.0 * hsl.l - 1.0).abs()) * hsl.s;
    let h_prime = hsl.h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (h_prime % 2.0 - 1.0).abs());
    let m = hsl.l - c * 0.5;

    let (r, g, b) = match h_prime as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };

    Rgb::new(
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn hue_distance(h1: f64, h2: f64) -> f64 {
    let d = (h1 - h2).abs().rem_euclid(360.0);
    d.min(360.0 - d)
}

pub fn relative_luminance(rgb: Rgb) -> f64 {
    0.2126 * srgb_to_linear(rgb.r)
        + 0.7152 * srgb_to_linear(rgb.g)
        + 0.0722 * srgb_to_linear(rgb.b)
}

pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}
