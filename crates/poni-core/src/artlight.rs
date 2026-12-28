//! The Music page's light: the colours taken from the album cover, and the
//! light itself as a small picture (premultiplied BGRA) the island stretches
//! along its bottom edge.

use crate::geom::Color;
use crate::settings::MusicLight;

/// The light's colours, left to right.
pub type Palette = [Color; 3];

/// Hue buckets of 15 degrees.
const BINS: usize = 24;
/// Less of the cover than this in real colour and it counts as grey.
const MIN_COLOURED: f32 = 0.015;
/// Where the left-to-right order starts on the colour wheel (degrees): cool
/// colours on the left, warm ones on the right.
const WHEEL_START: f32 = 150.0;

/// Three colours for the light from a cover's premultiplied BGRA pixels. A
/// grey or black cover gives a soft neutral light, never a made-up colour.
pub fn pick(pbgra: &[u8]) -> Palette {
    let px = pbgra.len() / 4;
    // About 4000 samples, whatever the size.
    let step = (px / 4096).max(1) | 1;
    let mut bins = [(0.0f32, [0.0f32; 3]); BINS];
    let (mut seen, mut coloured, mut luma) = (0u32, 0u32, 0.0f32);
    for p in pbgra.chunks_exact(4).step_by(step) {
        let a = f32::from(p[3]) / 255.0;
        if a <= 0.5 {
            continue;
        }
        let un = |v: u8| (f32::from(v) / 255.0 / a).min(1.0);
        let (r, g, b) = (un(p[2]), un(p[1]), un(p[0]));
        seen += 1;
        luma += 0.299 * r + 0.587 * g + 0.114 * b;
        let (h, s, v) = hsv(r, g, b);
        // Near-black and washed-out pixels carry no hue worth showing.
        if s < 0.22 || v < 0.16 {
            continue;
        }
        coloured += 1;
        let w = s * v * v;
        let bin = &mut bins[(h / (360.0 / BINS as f32)) as usize % BINS];
        bin.0 += w;
        bin.1[0] += r * w;
        bin.1[1] += g * w;
        bin.1[2] += b * w;
    }
    if seen == 0 || (coloured as f32) < seen as f32 * MIN_COLOURED {
        return neutral(if seen == 0 { 0.0 } else { luma / seen as f32 });
    }

    // Each bin with its neighbours, so a hue on a bin's edge isn't split.
    let around = |i: usize| bins[(i + BINS - 1) % BINS].0 * 0.5 + bins[i].0 + bins[(i + 1) % BINS].0 * 0.5;
    let mut picked: Vec<usize> = Vec::new();
    while picked.len() < 3 {
        let next = (0..BINS)
            .filter(|&i| picked.iter().all(|&p| apart(i, p) >= 3))
            .max_by(|&a, &b| around(a).total_cmp(&around(b)));
        let Some(next) = next else { break };
        // A further hue has to be a real part of the cover.
        if picked.first().is_some_and(|&first| around(next) < around(first) * 0.08) || around(next) <= 0.0 {
            break;
        }
        picked.push(next);
    }
    let mut hues: Vec<(f32, f32, f32)> = picked
        .iter()
        .map(|&i| {
            let (mut w, mut rgb) = (0.0, [0.0f32; 3]);
            for d in [BINS - 1, 0, 1] {
                let bin = bins[(i + d) % BINS];
                w += bin.0;
                (0..3).for_each(|k| rgb[k] += bin.1[k]);
            }
            let (h, s, v) = hsv(rgb[0] / w, rgb[1] / w, rgb[2] / w);
            // Lifted to read as light on black, the hue kept.
            (h, s.clamp(0.62, 0.9), v.max(0.94))
        })
        .collect();
    hues.sort_by(|a, b| (a.0 - WHEEL_START).rem_euclid(360.0).total_cmp(&(b.0 - WHEEL_START).rem_euclid(360.0)));
    match hues[..] {
        // One hue: two close shades of it.
        [(h, s, v)] => [from_hsv(h - 12.0, s, v), from_hsv(h, s * 0.8, v), from_hsv(h + 12.0, s, v)],
        // Two hues: the middle goes round the colour wheel, cool to warm (a
        // straight mix of opposite colours would be grey).
        [a, b] => {
            let mid = a.0 + (b.0 - a.0).rem_euclid(360.0) / 2.0;
            [from_hsv(a.0, a.1, a.2), from_hsv(mid, (a.1 + b.1) / 2.0, a.2.max(b.2)), from_hsv(b.0, b.1, b.2)]
        }
        _ => [0, 1, 2].map(|i| from_hsv(hues[i].0, hues[i].1, hues[i].2)),
    }
}

/// A soft white-grey light, a little dimmer for a dark cover.
pub fn neutral(luma: f32) -> Palette {
    let v = 0.42 + 0.3 * luma.clamp(0.0, 1.0);
    [v * 0.85, v, v * 0.85].map(|v| Color::rgba(v, v, v, 1.0))
}

fn apart(a: usize, b: usize) -> usize {
    let d = a.abs_diff(b);
    d.min(BINS - d)
}

fn hsv(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    let h = if d <= 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, if max > 0.0 { d / max } else { 0.0 }, max)
}

fn from_hsv(h: f32, s: f32, v: f32) -> Color {
    let f = |n: f32| {
        let k = (n + h.rem_euclid(360.0) / 60.0) % 6.0;
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    Color::rgba(f(5.0), f(3.0), f(1.0), 1.0)
}

/// One frame of the light.
pub struct Frame {
    pub style: MusicLight,
    pub palette: Palette,
    /// The picture's size in pixels.
    pub cols: usize,
    pub rows: usize,
    /// The band it covers, in DIPs.
    pub width: f32,
    pub height: f32,
    /// Seconds of drift so far.
    pub t: f32,
    /// Opacity of the whole light.
    pub alpha: f32,
}

/// Paint `f` into `out` (`cols * rows * 4` bytes, top row first). The top row
/// stays clear, so a brush that repeats it upwards paints nothing there.
pub fn render(f: &Frame, out: &mut Vec<u8>) {
    let (cols, rows) = (f.cols, f.rows);
    out.clear();
    out.resize(cols * rows * 4, 0);
    if cols == 0 || rows < 2 || f.style == MusicLight::Off {
        return;
    }
    let (h, t) = (f.height, f.t);
    let dip = h / rows as f32;
    let tau = std::f32::consts::TAU;
    for x in 0..cols {
        let u = (x as f32 + 0.5) / cols as f32;
        let at = x as f32 * f.width / cols as f32;
        // The colours lean slowly to one side and back.
        let c = blend(&f.palette, u + 0.07 * (t * 0.21 + u * 2.0).sin());
        // The glow's soft top edge: two swells going opposite ways.
        let top = h * (0.80 + 0.11 * (tau * at / 360.0 + t * 0.55).sin() + 0.08 * (tau * at / 215.0 - t * 0.37 + 1.7).sin());
        // The four lines, top first: height above the bottom edge here. They
        // run nearly together, each swaying at its own pace.
        let line = |i: usize| {
            // The top one stays under the playback buttons (under 0.3 of the
            // band, about 17 DIP).
            const LINES: [(f32, f32, f32); 4] = [(0.245, 0.0, 0.23), (0.185, 0.45, 0.31), (0.125, 0.90, 0.19), (0.065, 1.35, 0.27)];
            let (base, shift, pace) = LINES[i];
            let phase = shift + t * 0.34 + 0.6 * (t * pace + shift * 3.0).sin();
            h * base + h * 0.038 * (tau * at / 270.0 + phase).sin()
        };
        let lines =  if f.style == MusicLight::Waves { [line(0), line(1), line(2), line(3)] } else { [0.0; 4] };
        for y in 0..rows {
            // DIPs above the bottom edge.
            let d = (rows as f32 - 0.5 - y as f32) * dip;
            // A bright rim right at the edge.
            let rim = (1.0 - d / 8.0).max(0.0);
            let mut white = 0.0;
            let a = match f.style {
                MusicLight::Glow => {
                    let s = (1.0 - d / top).max(0.0);
                    white = 0.14 * rim * rim;
                    over(0.92 * s * s * (1.6 - 0.6 * s), 0.7 * rim * rim)
                }
                _ => {
                    let mut a = over(0.6 * rim * rim, 0.45 * (1.0 - d / (h * 0.66)).max(0.0).powi(2));
                    for (i, &ly) in lines.iter().enumerate() {
                        let level = 0.55 + 0.15 * i as f32;
                        let off = d - ly;
                        // The translucent fill under the line, stronger just below it.
                        if off < 0.0 {
                            a = over(a, level * (0.09 + 0.20 * (1.0 + off / (h * 0.14)).max(0.0)));
                        }
                        // The line (about 1 DIP) and the glow round it.
                        let core = (1.35 - off.abs() / 0.8).clamp(0.0, 1.0);
                        let halo = 1.0 / (1.0 + off * off / 5.0);
                        a = over(a, level * (0.9 * core + 0.32 * halo * halo));
                        white += 0.42 * core * level;
                    }
                    a
                }
            };
            // Nothing reaches the band's top: no edge where it starts.
            let fade = ((h - d - dip) / (h * 0.16)).clamp(0.0, 1.0);
            let a = a * fade * fade * (3.0 - 2.0 * fade) * f.alpha;
            if a <= 0.0 {
                continue;
            }
            let w = white.min(0.6);
            // Ordered dithering: no steps in the dark end of the gradient.
            let dither = (f32::from(BAYER[y & 3][x & 3]) + 0.5) / 16.0;
            let byte = |v: f32| (v * 255.0 + dither).clamp(0.0, 255.0) as u8;
            let pm = |v: f32| byte((v + (1.0 - v) * w) * a);
            let o = (y * cols + x) * 4;
            let alpha = byte(a);
            out[o..o + 4].copy_from_slice(&[pm(c.b).min(alpha), pm(c.g).min(alpha), pm(c.r).min(alpha), alpha]);
        }
    }
}

const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

fn over(a: f32, b: f32) -> f32 {
    a + b.min(1.0) * (1.0 - a)
}

fn blend(p: &Palette, u: f32) -> Color {
    let k = ((u - 0.08) / 0.84).clamp(0.0, 1.0) * 2.0;
    let (a, b, k) = if k < 1.0 { (p[0], p[1], k) } else { (p[1], p[2], k - 1.0) };
    let c = Color::lerp(a, b, k);
    // Between far-apart hues a straight mix turns murky: keep it as bright.
    let max = |c: Color| c.r.max(c.g).max(c.b);
    let lift = (max(a) + (max(b) - max(a)) * k) / max(c).max(0.01);
    Color::rgba(c.r * lift, c.g * lift, c.b * lift, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cover of equal vertical stripes of these RGB colours.
    fn cover(colours: &[(u8, u8, u8)]) -> Vec<u8> {
        let mut px = Vec::new();
        for y in 0..96 {
            for x in 0..96 {
                let (r, g, b) = colours[(x * colours.len() / 96 + y * 0) % colours.len()];
                px.extend_from_slice(&[b, g, r, 255]);
            }
        }
        px
    }

    #[test]
    fn a_colourful_cover_gives_its_colours_cool_to_warm() {
        let p = pick(&cover(&[(240, 70, 140), (20, 200, 220), (130, 80, 230)]));
        let hues: Vec<f32> = p.iter().map(|c| hsv(c.r, c.g, c.b).0).collect();
        assert!((hues[0] - 186.0).abs() < 15.0 && (hues[1] - 260.0).abs() < 15.0 && (hues[2] - 335.0).abs() < 15.0, "{hues:?}");
    }

    #[test]
    fn a_grey_cover_gives_a_neutral_light() {
        for greys in [&[(128, 128, 128)][..], &[(20, 20, 20), (230, 230, 230), (120, 124, 122)]] {
            for c in pick(&cover(greys)) {
                assert!(c.r == c.g && c.g == c.b && c.r > 0.3 && c.r < 0.8, "{c:?}");
            }
        }
    }

    #[test]
    fn a_black_cover_still_gives_a_soft_light() {
        // Near-black noise has hues that mean nothing.
        for c in pick(&cover(&[(0, 0, 0), (9, 2, 3), (2, 3, 12)])) {
            assert!(c.r == c.g && c.g == c.b && c.r > 0.3, "{c:?}");
        }
        assert_eq!(pick(&[]), neutral(0.0));
    }

    #[test]
    fn a_dark_cover_with_one_colour_keeps_that_hue() {
        let mut px = cover(&[(4, 4, 4)]);
        for p in px.chunks_exact_mut(4).take(900) {
            p.copy_from_slice(&[30, 60, 220, 255]);
        }
        for c in pick(&px) {
            let (h, s, v) = hsv(c.r, c.g, c.b);
            assert!(!(30.0..=335.0).contains(&h) && s > 0.3 && v > 0.9, "{h} {s} {v}");
        }
    }

    #[test]
    fn the_light_is_brightest_at_the_bottom_and_clear_at_the_top() {
        let mut out = Vec::new();
        for style in [MusicLight::Glow, MusicLight::Waves] {
            let f = Frame { style, palette: neutral(1.0), cols: 100, rows: 90, width: 600.0, height: 60.0, t: 3.0, alpha: 1.0 };
            render(&f, &mut out);
            let row = |y: usize| (0..100).map(|x| u32::from(out[(y * 100 + x) * 4 + 3])).sum::<u32>() / 100;
            assert_eq!(row(0), 0, "{style:?}");
            assert!(row(89) > 120 && row(89) > row(45) && row(10) < 40, "{style:?}: {} {} {}", row(89), row(45), row(10));
            assert!(out.chunks_exact(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]), "premultiplied");
        }
    }
}
