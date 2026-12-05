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
    pub target_contrast: f64,
    pub secondary_contrast: f64,
    pub muted_contrast: f64,
    pub accent_chroma_threshold: f64,
    pub allow_light_themes: bool,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            sample_size: 64,
            k: 8,
            iterations: 12,
            target_contrast: 6.0,
            secondary_contrast: 4.2,
            muted_contrast: 3.1,
            accent_chroma_threshold: 0.25,
            allow_light_themes: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Cluster {
    pub color: Rgb,
    pub share: f64,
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
    r: u8,
    g: u8,
    b: u8,
    l: f64,
    a: f64,
    b_lab: f64,
}

/// Deterministic Mulberry32 PRNG matching the HTML reference 1:1.
struct Mulberry32(u32);

impl Mulberry32 {
    fn new(seed: u32) -> Self {
        Self(seed)
    }

    fn next_f64(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6D2B_79F5);
        let a = self.0;
        let mut t = (a ^ (a >> 15)).wrapping_mul(1 | a);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        ((t ^ (t >> 14)) as f64) / 4_294_967_296.0
    }
}

/// Extracts an adaptive theme from a packed 8-bit RGBA buffer (`rgba.len() >= width * height * 4`),
/// using the sampler's crop, clustering and contrast rules. Browser color management
/// and premultiplied-alpha rounding can still affect the sampled bytes.
pub fn extract_adaptive_theme(
    rgba: &[u8],
    width: u32,
    height: u32,
    config: &ThemeConfig,
) -> AdaptiveTheme {
    let (mut pixels, hash_seed) = sample_center_crop_area(rgba, width, height, config.sample_size);
    if pixels.is_empty() {
        let fallback_lab = rgb_to_lab(Rgb::new(44, 44, 44));
        pixels.push(SamplePixel {
            r: 44,
            g: 44,
            b: 44,
            l: fallback_lab.l,
            a: fallback_lab.a,
            b_lab: fallback_lab.b,
        });
    }

    let k = config.k.min(pixels.len()).max(1);
    let clusters = kmeans_plus_plus(&pixels, k, config.iterations, hash_seed ^ 0x5EED_1234);
    if clusters.is_empty() {
        return monochrome_theme(Vec::new(), config);
    }

    // Monochrome detection matching HTML: weightedAvgSat < 0.12 || !hasChromaticCluster
    let weighted_avg_sat: f64 = clusters.iter().map(|c| c.share * c.hsl.s).sum();
    let has_chromatic = clusters.iter().any(|c| c.share > 0.05 && c.hsl.s > 0.15);
    let is_monochrome = weighted_avg_sat < 0.12 || !has_chromatic;

    if is_monochrome {
        return monochrome_theme(clusters, config);
    }

    // Score clusters for background suitability matching HTML
    let mut bg_index = 0usize;
    let mut best_score = -1.0f64;
    for (idx, c) in clusters.iter().enumerate() {
        let s = c.hsl.s;
        let l = c.hsl.l;
        let lightness_penalty = if l > 0.90 && s < 0.18 {
            0.03
        } else if l > 0.85 && s < 0.16 {
            0.10
        } else if l < 0.06 {
            0.04
        } else if l < 0.11 && s < 0.18 {
            0.18
        } else {
            1.0
        };
        let score = c.share * (0.45 + 1.35 * s) * lightness_penalty;
        if score > best_score {
            best_score = score;
            bg_index = idx;
        }
    }

    let winner = &clusters[bg_index];
    let mut bg_h = winner.hsl.h;
    let mut bg_s = winner.hsl.s;
    let mut bg_l = winner.hsl.l;
    if !config.allow_light_themes {
        bg_l = bg_l.clamp(0.14, 0.28);
        bg_s = bg_s.min(0.78);
    } else if bg_l < 0.50 {
        bg_l = bg_l.clamp(0.13, 0.36);
        bg_s = bg_s.min(0.82);
    } else {
        bg_l = bg_l.clamp(0.68, 0.84);
        bg_s = bg_s.min(0.72);
    }
    let _ = &mut bg_h;
    let background = hsl_to_rgb(Hsl { h: bg_h, s: bg_s, l: bg_l });
    let bg_hsl = rgb_to_hsl(background);
    let bg_lab = rgb_to_lab(background);

    let contrast_black = contrast_ratio(background, Rgb::new(0, 0, 0));
    let contrast_white = contrast_ratio(background, Rgb::new(255, 255, 255));
    let is_light = contrast_black > contrast_white;

    // Hue-distinct vibrant accent cluster
    let mut accent_idx: Option<usize> = None;
    let mut best_accent_score = -1.0f64;
    for (idx, c) in clusters.iter().enumerate() {
        if idx == bg_index {
            continue;
        }
        let h_dist = hue_distance(c.hsl.h, bg_hsl.h);
        let d_e = lab_dist_sq(c.lab, bg_lab).sqrt();
        if h_dist >= 38.0 && d_e >= 22.0 && c.hsl.s >= config.accent_chroma_threshold && c.share >= 0.025 {
            let hue_distance_weight = 0.55 + (h_dist / 180.0) * 0.75;
            let score = c.hsl.s * c.share.sqrt() * hue_distance_weight;
            if score > best_accent_score {
                best_accent_score = score;
                accent_idx = Some(idx);
            }
        }
    }

    let primary = if let Some(idx) = accent_idx {
        let accent = &clusters[idx];
        let accent_sat = accent.hsl.s.clamp(0.48, if is_light { 0.85 } else { 0.82 });
        solve_lightness_for_contrast(accent.hsl.h, accent_sat, background, is_light, config.target_contrast)
    } else {
        let tint_sat = (bg_hsl.s * 0.18).min(0.16);
        let base_l = if is_light { 0.08 } else { 0.96 };
        let base_rgb = hsl_to_rgb(Hsl { h: bg_hsl.h, s: tint_sat, l: base_l });
        if contrast_ratio(base_rgb, background) >= config.target_contrast {
            base_rgb
        } else {
            solve_lightness_for_contrast(bg_hsl.h, tint_sat, background, is_light, config.target_contrast)
        }
    };

    let sec_sat = (bg_hsl.s * 0.52).clamp(0.14, 0.42);
    let sec_target = config.secondary_contrast.min(config.target_contrast - 0.6);
    let secondary = solve_lightness_for_contrast(bg_hsl.h, sec_sat, background, is_light, sec_target);

    let muted_sat = (bg_hsl.s * 0.38).clamp(0.08, 0.32);
    let muted = solve_lightness_for_contrast(bg_hsl.h, muted_sat, background, is_light, config.muted_contrast);

    AdaptiveTheme {
        background,
        primary,
        secondary,
        muted,
        is_light,
        is_monochrome: false,
        contrast_primary: contrast_ratio(primary, background),
        contrast_secondary: contrast_ratio(secondary, background),
        palette: clusters,
    }
}

/// Builds an adaptive theme directly from a user-selected solid background
/// color using the same light/dark detection and WCAG contrast solver as
/// `extract_adaptive_theme`.
pub fn theme_from_color(background: Rgb, config: &ThemeConfig) -> AdaptiveTheme {
    let bg_hsl = rgb_to_hsl(background);
    let contrast_black = contrast_ratio(background, Rgb::new(0, 0, 0));
    let contrast_white = contrast_ratio(background, Rgb::new(255, 255, 255));
    let is_light = contrast_black > contrast_white;
    let is_monochrome = bg_hsl.s < 0.08;

    let primary = if is_monochrome {
        let base_l = if is_light { 0.08 } else { 0.96 };
        let base_rgb = hsl_to_rgb(Hsl { h: 0.0, s: 0.0, l: base_l });
        if contrast_ratio(base_rgb, background) >= config.target_contrast {
            base_rgb
        } else {
            solve_lightness_for_contrast(0.0, 0.0, background, is_light, config.target_contrast)
        }
    } else {
        let tint_sat = (bg_hsl.s * 0.22).clamp(0.08, 0.22);
        let base_l = if is_light { 0.08 } else { 0.96 };
        let base_rgb = hsl_to_rgb(Hsl { h: bg_hsl.h, s: tint_sat, l: base_l });
        if contrast_ratio(base_rgb, background) >= config.target_contrast {
            base_rgb
        } else {
            solve_lightness_for_contrast(bg_hsl.h, tint_sat, background, is_light, config.target_contrast)
        }
    };

    let sec_sat = if is_monochrome { 0.0 } else { (bg_hsl.s * 0.52).clamp(0.14, 0.42) };
    let sec_target = config.secondary_contrast.min(config.target_contrast - 0.6);
    let secondary = solve_lightness_for_contrast(bg_hsl.h, sec_sat, background, is_light, sec_target);

    let muted_sat = if is_monochrome { 0.0 } else { (bg_hsl.s * 0.38).clamp(0.08, 0.32) };
    let muted = solve_lightness_for_contrast(bg_hsl.h, muted_sat, background, is_light, config.muted_contrast);

    AdaptiveTheme {
        background,
        primary,
        secondary,
        muted,
        is_light,
        is_monochrome,
        contrast_primary: contrast_ratio(primary, background),
        contrast_secondary: contrast_ratio(secondary, background),
        palette: Vec::new(),
    }
}

fn monochrome_theme(palette: Vec<Cluster>, config: &ThemeConfig) -> AdaptiveTheme {
    let background = Rgb::new(44, 44, 44);
    let is_light = false;
    let base_rgb = hsl_to_rgb(Hsl { h: 0.0, s: 0.0, l: 0.96 });
    let primary = if contrast_ratio(base_rgb, background) >= config.target_contrast {
        base_rgb
    } else {
        solve_lightness_for_contrast(0.0, 0.0, background, is_light, config.target_contrast)
    };
    let sec_target = config.secondary_contrast.min(config.target_contrast - 0.6);
    let secondary = solve_lightness_for_contrast(0.0, 0.0, background, is_light, sec_target);
    let muted = solve_lightness_for_contrast(0.0, 0.0, background, is_light, config.muted_contrast);

    AdaptiveTheme {
        background,
        primary,
        secondary,
        muted,
        is_light,
        is_monochrome: true,
        contrast_primary: contrast_ratio(primary, background),
        contrast_secondary: contrast_ratio(secondary, background),
        palette,
    }
}

/// Shifts an RGB color's HSL lightness by `delta` (clamped to [0.02, 0.98])
/// for deriving layered UI surfaces.
pub(crate) fn shift_surface_lightness(rgb: Rgb, delta: f64) -> Rgb {
    let mut hsl = rgb_to_hsl(rgb);
    hsl.l = (hsl.l + delta).clamp(0.02, 0.98);
    hsl_to_rgb(hsl)
}

/// Samples the centered square using the low-quality canvas bilinear filter.
/// Canvas samples at pixel centers with 1/16-pixel interpolation precision;
/// filtering is performed on premultiplied RGBA, then read back as straight RGBA.
fn sample_center_crop_area(
    rgba: &[u8],
    width: u32,
    height: u32,
    size: u32,
) -> (Vec<SamplePixel>, u32) {
    let mut hash_seed = 0x811C_9DC5u32;
    let expected = (width as usize).checked_mul(height as usize).and_then(|n| n.checked_mul(4));
    if width == 0 || height == 0 || size == 0 || expected.is_none_or(|n| rgba.len() < n) {
        return (Vec::new(), hash_seed);
    }

    let side = width.min(height) as f64;
    let ox = (width as f64 - side) / 2.0;
    let oy = (height as f64 - side) / 2.0;
    let mut pixels = Vec::with_capacity(size as usize * size as usize);
    for dy in 0..size {
        let y = oy + (dy as f64 + 0.5) * side / size as f64 - 0.5;
        let y0 = y.floor() as i64;
        let fy = ((y - y.floor()) * 16.0).floor() as u32;
        for dx in 0..size {
            let x = ox + (dx as f64 + 0.5) * side / size as f64 - 0.5;
            let x0 = x.floor() as i64;
            let fx = ((x - x.floor()) * 16.0).floor() as u32;
            let mut sums = [0u32; 4];
            for (sy, wy) in [(y0, 16 - fy), (y0 + 1, fy)] {
                for (sx, wx) in [(x0, 16 - fx), (x0 + 1, fx)] {
                    let ix = sx.clamp(0, width as i64 - 1) as usize;
                    let iy = sy.clamp(0, height as i64 - 1) as usize;
                    let offset = (iy * width as usize + ix) * 4;
                    let weight = wx * wy;
                    let alpha = rgba[offset + 3] as u32;
                    sums[3] += alpha * weight;
                    for channel in 0..3 {
                        let premultiplied = (rgba[offset + channel] as u32 * alpha + 127) / 255;
                        sums[channel] += premultiplied * weight;
                    }
                }
            }
            let a = sums[3] / 256;
            if a < 128 { continue; }
            let channel = |i: usize| -> u8 {
                (((sums[i] / 256) * 255 + a / 2) / a).min(255) as u8
            };
            let (r, g, b) = (channel(0), channel(1), channel(2));
            let lab = rgb_to_lab(Rgb::new(r, g, b));
            pixels.push(SamplePixel { r, g, b, l: lab.l, a: lab.a, b_lab: lab.b });
            let packed = ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
            hash_seed = (hash_seed ^ packed).wrapping_mul(0x0100_0193);
        }
    }
    (pixels, hash_seed)
}

fn kmeans_plus_plus(
    pixels: &[SamplePixel],
    k: usize,
    iterations: usize,
    seed: u32,
) -> Vec<Cluster> {
    let cluster_count = k.min(pixels.len()).max(1);
    let mut rng = Mulberry32::new(seed);

    let mut centroids: Vec<Lab> = Vec::with_capacity(cluster_count);
    let first_idx = ((rng.next_f64() * pixels.len() as f64).floor() as usize).min(pixels.len() - 1);
    centroids.push(Lab {
        l: pixels[first_idx].l,
        a: pixels[first_idx].a,
        b: pixels[first_idx].b_lab,
    });

    let mut min_dist_sq = vec![f64::INFINITY; pixels.len()];
    for c in 1..cluster_count {
        let last = centroids[c - 1];
        let mut total_dist_sq = 0.0;
        for (i, p) in pixels.iter().enumerate() {
            let dl = p.l - last.l;
            let da = p.a - last.a;
            let db = p.b_lab - last.b;
            let d_sq = dl * dl + da * da + db * db;
            if d_sq < min_dist_sq[i] {
                min_dist_sq[i] = d_sq;
            }
            total_dist_sq += min_dist_sq[i];
        }

        if total_dist_sq <= 1e-6 {
            let fallback = &pixels[(c * 97) % pixels.len()];
            centroids.push(Lab {
                l: fallback.l,
                a: fallback.a,
                b: fallback.b_lab,
            });
            continue;
        }

        let mut threshold = rng.next_f64() * total_dist_sq;
        let mut chosen_idx = pixels.len() - 1;
        for (i, &d) in min_dist_sq.iter().enumerate() {
            threshold -= d;
            if threshold <= 0.0 {
                chosen_idx = i;
                break;
            }
        }
        let chosen = &pixels[chosen_idx];
        centroids.push(Lab {
            l: chosen.l,
            a: chosen.a,
            b: chosen.b_lab,
        });
    }

    let mut assignments = vec![0usize; pixels.len()];
    for _ in 0..iterations {
        let mut sum_l = vec![0.0; cluster_count];
        let mut sum_a = vec![0.0; cluster_count];
        let mut sum_b = vec![0.0; cluster_count];
        let mut counts = vec![0usize; cluster_count];

        for (i, p) in pixels.iter().enumerate() {
            let mut best_c = 0;
            let mut best_d = f64::INFINITY;
            for (c, cen) in centroids.iter().enumerate() {
                let dl = p.l - cen.l;
                let da = p.a - cen.a;
                let db = p.b_lab - cen.b;
                let d_sq = dl * dl + da * da + db * db;
                if d_sq < best_d {
                    best_d = d_sq;
                    best_c = c;
                }
            }
            assignments[i] = best_c;
            sum_l[best_c] += p.l;
            sum_a[best_c] += p.a;
            sum_b[best_c] += p.b_lab;
            counts[best_c] += 1;
        }

        for c in 0..cluster_count {
            if counts[c] > 0 {
                let n = counts[c] as f64;
                centroids[c].l = sum_l[c] / n;
                centroids[c].a = sum_a[c] / n;
                centroids[c].b = sum_b[c] / n;
            }
        }
    }

    // Aggregate exact RGB averages per cluster (matching HTML JS 1:1)
    let mut sum_r = vec![0.0; cluster_count];
    let mut sum_g = vec![0.0; cluster_count];
    let mut sum_bl = vec![0.0; cluster_count];
    let mut counts = vec![0usize; cluster_count];

    for (i, &c) in assignments.iter().enumerate() {
        sum_r[c] += pixels[i].r as f64;
        sum_g[c] += pixels[i].g as f64;
        sum_bl[c] += pixels[i].b as f64;
        counts[c] += 1;
    }

    let total = pixels.len() as f64;
    let mut clusters = Vec::with_capacity(cluster_count);
    for c in 0..cluster_count {
        if counts[c] == 0 {
            continue;
        }
        let n = counts[c] as f64;
        let color = Rgb::new(
            (sum_r[c] / n).round().clamp(0.0, 255.0) as u8,
            (sum_g[c] / n).round().clamp(0.0, 255.0) as u8,
            (sum_bl[c] / n).round().clamp(0.0, 255.0) as u8,
        );
        clusters.push(Cluster {
            color,
            share: n / total,
            lab: rgb_to_lab(color),
            hsl: rgb_to_hsl(color),
        });
    }

    clusters.sort_by(|a, b| b.share.total_cmp(&a.share));
    clusters
}

fn solve_lightness_for_contrast(
    h: f64,
    s: f64,
    bg: Rgb,
    is_light_bg: bool,
    target_ratio: f64,
) -> Rgb {
    let bg_l = rgb_to_hsl(bg).l;
    let mut low = if is_light_bg { 0.02 } else { bg_l };
    let mut high = if is_light_bg { bg_l } else { 0.98 };
    let mut best_rgb = hsl_to_rgb(Hsl {
        h,
        s,
        l: if is_light_bg { low } else { high },
    });
    let mut best_diff = (contrast_ratio(best_rgb, bg) - target_ratio).abs();

    for _ in 0..18 {
        let mid = (low + high) * 0.5;
        let cand = hsl_to_rgb(Hsl { h, s, l: mid });
        let ratio = contrast_ratio(cand, bg);
        let diff = (ratio - target_ratio).abs();
        if diff < best_diff {
            best_diff = diff;
            best_rgb = cand;
        }

        if is_light_bg {
            if ratio < target_ratio {
                high = mid;
            } else {
                low = mid;
            }
        } else if ratio < target_ratio {
            low = mid;
        } else {
            high = mid;
        }
    }

    let endpoint = hsl_to_rgb(Hsl {
        h,
        s,
        l: if is_light_bg { 0.02 } else { 0.98 },
    });
    if contrast_ratio(best_rgb, bg) < target_ratio - 0.15
        && contrast_ratio(endpoint, bg) > contrast_ratio(best_rgb, bg)
    {
        return endpoint;
    }
    best_rgb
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

fn srgb_to_linear_wcag(v: u8) -> f64 {
    let c = v as f64 / 255.0;
    if c <= 0.03928 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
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

fn lab_dist_sq(a: Lab, b: Lab) -> f64 {
    let dl = a.l - b.l;
    let da = a.a - b.a;
    let db = a.b - b.b;
    dl * dl + da * da + db * db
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
    let h = hsl.h.rem_euclid(360.0);
    let c = (1.0 - (2.0 * hsl.l - 1.0).abs()) * hsl.s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = hsl.l - c * 0.5;

    let (r, g, b) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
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
    0.2126 * srgb_to_linear_wcag(rgb.r)
        + 0.7152 * srgb_to_linear_wcag(rgb.g)
        + 0.0722 * srgb_to_linear_wcag(rgb.b)
}

pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}
