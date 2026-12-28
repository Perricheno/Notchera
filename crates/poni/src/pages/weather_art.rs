//! The weather page's drawings: the sky's little pictures and the moon as it
//! is lit tonight. Flat shapes, coloured as the things they are.

use crate::gfx::Canvas;
use poni_core::geom::{Color, Point, Rect};
use poni_core::svgpath::Seg;
use poni_core::weather::Sky;
use std::f32::consts::{PI, TAU};

pub const SUN: Color = Color::hex(0xFFD24A);
pub const MOONLIGHT: Color = Color::hex(0xE6E3F5);
pub const RAIN: Color = Color::hex(0x64C3FF);
const CLOUD: Color = Color::hex(0xD9DEE8);
const CLOUD_DARK: Color = Color::hex(0x9AA3B5);

/// The sky `sky`, by day or night, in a square of side `s` centred on `c`.
pub fn sky(cv: &mut Canvas, sky: Sky, night: bool, c: Point, s: f32) {
    let at = |x: f32, y: f32| Point::new(c.x + x * s, c.y + y * s);
    let orb = |cv: &mut Canvas, p: Point, r: f32| {
        if night {
            crescent(cv, p, r * 1.25);
        } else {
            sun(cv, p, r);
        }
    };
    match sky {
        Sky::Clear => orb(cv, c, s * 0.24),
        Sky::PartlyCloudy => {
            orb(cv, at(0.14, -0.15), s * 0.18);
            cloud(cv, at(-0.06, 0.09), s * 0.82, CLOUD);
        }
        Sky::Cloudy => {
            cloud(cv, at(0.14, -0.10), s * 0.66, CLOUD_DARK);
            cloud(cv, at(-0.05, 0.08), s * 0.90, CLOUD);
        }
        Sky::Fog => {
            for (i, (x, w)) in [(-0.34, 0.60), (-0.42, 0.84), (-0.28, 0.62)].into_iter().enumerate() {
                let y = -0.2 + 0.2 * i as f32;
                cv.line(at(x, y), at(x + w, y), CLOUD, (s * 0.085).max(1.2));
            }
        }
        _ => {
            cloud(cv, at(0.0, -0.11), s * 0.88, if sky == Sky::Thunder { CLOUD_DARK } else { CLOUD });
            let w = (s * 0.075).max(1.1);
            let drop = |cv: &mut Canvas, x: f32, len: f32| cv.line(at(x + len * 0.35, 0.22), at(x - len * 0.35, 0.22 + len), RAIN, w);
            let flake = |cv: &mut Canvas, x: f32, y: f32| cv.fill_circle(at(x, y), (s * 0.06).max(1.0), Color::white(0.95));
            match sky {
                Sky::Drizzle => [-0.2, 0.02, 0.24].iter().for_each(|&x| drop(cv, x, 0.11)),
                Sky::Rain => [-0.2, 0.02, 0.24].iter().for_each(|&x| drop(cv, x, 0.24)),
                Sky::Sleet => {
                    drop(cv, -0.18, 0.2);
                    flake(cv, 0.05, 0.36);
                    drop(cv, 0.26, 0.2);
                }
                Sky::Snow => [(-0.21, 0.27), (0.02, 0.39), (0.24, 0.27)].iter().for_each(|&(x, y)| flake(cv, x, y)),
                _ => {
                    let p = |x, y| {
                        let q = at(x, y);
                        (q.x, q.y)
                    };
                    let pts = [p(0.04, 0.08), p(-0.14, 0.31), p(-0.01, 0.31), p(-0.08, 0.50), p(0.17, 0.23), p(0.04, 0.23), p(0.12, 0.08)];
                    let mut segs: Vec<Seg> = pts.iter().enumerate().map(|(i, &(x, y))| if i == 0 { Seg::MoveTo(x, y) } else { Seg::LineTo(x, y) }).collect();
                    segs.push(Seg::Close);
                    cv.path(&segs, Some(SUN), None);
                }
            }
        }
    }
}

pub fn sun(cv: &mut Canvas, c: Point, r: f32) {
    cv.fill_circle(c, r, SUN);
    let w = (r * 0.28).max(1.1);
    for i in 0..8 {
        let a = i as f32 * TAU / 8.0;
        let at = |d: f32| Point::new(c.x + d * a.cos(), c.y + d * a.sin());
        cv.line(at(r * 1.45), at(r * 1.85), SUN, w);
    }
}

/// The clear night's crescent.
fn crescent(cv: &mut Canvas, c: Point, r: f32) {
    let mut segs = vec![Seg::MoveTo(c.x - r * 0.05, c.y - r)];
    segs.push(Seg::ArcTo(r, r, 0.0, true, false, c.x + r * 0.95, c.y + r * 0.3));
    segs.push(Seg::ArcTo(r * 0.82, r * 0.82, 0.0, false, true, c.x - r * 0.05, c.y - r));
    segs.push(Seg::Close);
    cv.path(&segs, Some(MOONLIGHT), None);
}

/// A cloud `w` wide, centred on `c`: one outline, so it fades as one shape.
fn cloud(cv: &mut Canvas, c: Point, w: f32, col: Color) {
    let at = |x: f32, y: f32| (c.x + x * w, c.y + y * w);
    let (x0, y0) = at(-0.27, 0.22);
    let (x1, y1) = at(-0.29, -0.09);
    let (x2, y2) = at(0.14, -0.13);
    let (x3, y3) = at(0.28, 0.22);
    let segs = [
        Seg::MoveTo(x0, y0),
        Seg::ArcTo(w * 0.158, w * 0.158, 0.0, false, true, x1, y1),
        Seg::ArcTo(w * 0.225, w * 0.225, 0.0, false, true, x2, y2),
        Seg::ArcTo(w * 0.182, w * 0.182, 0.0, false, true, x3, y3),
        Seg::Close,
    ];
    cv.path(&segs, Some(col), None);
}

/// The moon of `phase` (0 new, 0.5 full) as it looks from north of the
/// equator, or mirrored from `south` of it.
pub fn moon(cv: &mut Canvas, c: Point, r: f32, phase: f32, south: bool) {
    cv.fill_circle(c, r, Color::hex(0x2B2E45));
    let waxing = phase <= 0.5;
    let p = if waxing { phase } else { 1.0 - phase };
    // The lit limb is on the right while it grows, seen from the north.
    let side = if waxing != south { 1.0 } else { -1.0 };
    let edge = (p * TAU).cos();
    const N: usize = 24;
    let point = |i: usize, k: f32| {
        let a = -PI / 2.0 + PI * i as f32 / N as f32;
        (c.x + side * r * k * a.cos(), c.y + r * a.sin())
    };
    let mut segs = Vec::with_capacity(2 * N + 2);
    for i in 0..=N {
        let (x, y) = point(i, 1.0);
        segs.push(if i == 0 { Seg::MoveTo(x, y) } else { Seg::LineTo(x, y) });
    }
    for i in (0..=N).rev() {
        let (x, y) = point(i, edge);
        segs.push(Seg::LineTo(x, y));
    }
    segs.push(Seg::Close);
    cv.path(&segs, Some(MOONLIGHT), None);
    cv.stroke_circle(c, r, Color::white(0.22), 0.8);
}

/// A rounded rectangle filled from `top` to `bottom`.
pub fn gradient_box(cv: &mut Canvas, r: Rect, radius: f32, top: Color, bottom: Color) {
    let segs = super::card::rrect_segments(r, [radius.min(r.w / 2.0).min(r.h / 2.0); 4]);
    cv.fill_path_stops(&segs, r.y, r.bottom(), &[(0.0, top), (1.0, bottom)]);
}
