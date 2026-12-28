//! The Music page's live light: along the open island's bottom edge, in the
//! album cover's colours (Classic and Pill themes). The picture itself is
//! `poni_core::artlight`; this keeps its motion and its cross-fade, and draws
//! it into the island's outline.
//!
//! It asks for frames (~30 a second, the app's ambient rate) only while the
//! Music page is open and the light drifts or fades. Paused music eases it to
//! a stop. It holds still with Windows' Animation effects off or on battery
//! saver, and the app draws no ambient frames while locked or the display off.

use crate::gfx::{Canvas, Image};
use crate::state::AppState;
use poni_core::artlight::{self, Frame, Palette};
use poni_core::geom::{Color, Rect};
use poni_core::settings::{MusicLight, Theme};
use poni_core::svgpath::Seg;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;

/// The band's height as a share of the open island's (the light fades out
/// before its top, so it shows in about the bottom quarter).
const BAND: f32 = 0.28;
/// Island pixels per picture column: the light changes slowly sideways.
const COLUMN_PX: f32 = 3.0;
/// A new cover's colours fade in over this long.
const FADE_S: f64 = 0.6;
/// A track whose cover hasn't come after this long gets the neutral light.
const NO_ART_S: f64 = 1.5;
/// Time constant of the drift easing to a stop, and starting again.
const EASE_S: f32 = 0.45;
/// Not drawn for this long: the island or the page was elsewhere.
const GAP_S: f64 = 0.5;

/// The device resources, kept between frames.
struct Surface {
    generation: u32,
    bitmap: ID2D1Bitmap,
    brush: ID2D1BitmapBrush,
    size: (u32, u32),
    outline: Option<([u32; 5], ID2D1PathGeometry)>,
}

#[derive(Default)]
pub struct Light {
    last: Option<f64>,
    /// Seconds of drift so far.
    t: f64,
    /// 0 (at rest) to 1.
    speed: f32,
    /// The cross-fade: from, to, and when it began.
    fade: Option<(Palette, Palette, f64)>,
    no_art_since: Option<f64>,
    pixels: Vec<u8>,
    surface: Option<Surface>,
}

/// Where and how to draw it.
pub struct Place {
    pub body: Rect,
    pub radius: f32,
    /// The floating (Pill) island.
    pub floating: bool,
    /// Opacity, for the island opening, closing and switching pages.
    pub alpha: f32,
    /// Draw it as a picture: no drift, no fade.
    pub still: bool,
}

/// The themes it is drawn in: the ones with a plain black island.
pub fn themed(theme: Theme) -> bool {
    matches!(theme, Theme::Classic | Theme::Pill)
}

impl Light {
    /// Draw this frame's light. `true`: it wants another frame.
    pub fn draw(&mut self, c: &mut Canvas, st: &AppState, p: &Place) -> bool {
        let style = st.settings.music_light;
        let Some(m) = st.media.as_ref().filter(|_| style != MusicLight::Off && themed(st.settings.theme)) else {
            return false;
        };
        if p.alpha <= 0.003 || p.body.w < 8.0 || p.body.h < 8.0 {
            return false;
        }
        let (palette, live) = self.step(st.now, m.is_playing(), m.art.as_ref(), p.still);
        self.paint(c, p, style, palette);
        live
    }

    /// Move on to `now`: this frame's colours, and whether another frame is
    /// wanted.
    fn step(&mut self, now: f64, playing: bool, art: Option<&Image>, still: bool) -> (Palette, bool) {
        let gap = self.last.map_or(f64::INFINITY, |t| now - t);
        self.last = Some(now);
        let resumed = !(0.0..=GAP_S).contains(&gap);
        let dt = if resumed { 0.0 } else { gap.min(0.1) as f32 };
        let target = if playing && !still { 1.0 } else { 0.0 };
        if resumed || still {
            self.speed = target;
        } else {
            self.speed += (target - self.speed) * (1.0 - (-dt / EASE_S).exp());
            if (self.speed - target).abs() < 0.02 {
                self.speed = target;
            }
        }
        self.t += f64::from(dt * self.speed);
        let (palette, fading) = self.palette(art, now, resumed || still);
        (palette, !still && (self.speed > 0.0 || fading))
    }

    /// This frame's colours, and whether they are still changing.
    fn palette(&mut self, art: Option<&Image>, now: f64, snap: bool) -> (Palette, bool) {
        let wanted = match art {
            Some(img) => {
                self.no_art_since = None;
                Some(img.light_palette())
            }
            None => {
                let since = *self.no_art_since.get_or_insert(now);
                (self.fade.is_none() || now - since >= NO_ART_S).then(|| artlight::neutral(0.5))
            }
        };
        let (from, to, began) = *self.fade.get_or_insert_with(|| {
            let p = wanted.unwrap_or_else(|| artlight::neutral(0.5));
            (p, p, now - FADE_S)
        });
        let k = (((now - began) / FADE_S) as f32).clamp(0.0, 1.0);
        let k = k * k * (3.0 - 2.0 * k);
        let mut shown = [0, 1, 2].map(|i| Color::lerp(from[i], to[i], k));
        match wanted {
            Some(w) if snap => {
                self.fade = Some((w, w, now - FADE_S));
                return (w, false);
            }
            Some(w) if w != to => {
                self.fade = Some((shown, w, now));
                return (shown, true);
            }
            _ => {}
        }
        if k >= 1.0 {
            shown = to;
        }
        // Waiting for a cover keeps frames coming until it is given up on.
        let waiting = !snap && art.is_none() && self.no_art_since.is_some_and(|t| now - t < NO_ART_S);
        (shown, k < 1.0 || waiting)
    }

    fn paint(&mut self, c: &mut Canvas, p: &Place, style: MusicLight, palette: Palette) {
        let body = if p.floating { crate::pill::shape::snap(p.body, c.scale()) } else { p.body };
        let scale = c.scale().max(0.5);
        let height = (body.h * BAND).round();
        let cols = ((body.w * scale / COLUMN_PX).ceil() as u32).clamp(8, 1024);
        let rows = ((height * scale).round() as u32).clamp(2, 512);
        let frame = Frame { style, palette, cols: cols as usize, rows: rows as usize, width: body.w, height, t: self.t as f32, alpha: p.alpha };
        artlight::render(&frame, &mut self.pixels);

        let generation = c.target_generation();
        let target = c.target();
        if self.surface.as_ref().is_none_or(|s| s.generation != generation || s.size != (cols, rows)) {
            self.surface = make_surface(&target, generation, (cols, rows));
        }
        let Some(s) = self.surface.as_mut() else { return };
        let radius = p.radius.min(if p.floating { body.h / 2.0 } else { body.h }).min(body.w / 2.0).max(0.0);
        let key = [body.x, body.y, body.w, body.h, radius].map(f32::to_bits);
        if s.outline.as_ref().is_none_or(|o| o.0 != key) {
            s.outline = c.geometry(&bottom_of(body, radius, height)).map(|g| (key, g));
        }
        let Some((_, outline)) = s.outline.as_ref() else { return };
        unsafe {
            if s.bitmap.CopyFromMemory(None, self.pixels.as_ptr().cast(), cols * 4).is_err() {
                return;
            }
            s.brush.SetTransform(&Matrix3x2 {
                M11: body.w / cols as f32,
                M12: 0.0,
                M21: 0.0,
                M22: height / rows as f32,
                M31: body.x,
                M32: body.bottom() - height,
            });
            target.FillGeometry(outline, &s.brush, None);
        }
    }
}

fn make_surface(target: &ID2D1RenderTarget, generation: u32, size: (u32, u32)) -> Option<Surface> {
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let brush_props = D2D1_BITMAP_BRUSH_PROPERTIES {
        extendModeX: D2D1_EXTEND_MODE_CLAMP,
        extendModeY: D2D1_EXTEND_MODE_CLAMP,
        interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    };
    unsafe {
        let bitmap = target.CreateBitmap(D2D_SIZE_U { width: size.0, height: size.1 }, None, 0, &props).ok()?;
        let brush = target.CreateBitmapBrush(&bitmap, Some(&brush_props), None).ok()?;
        Some(Surface { generation, bitmap, brush, size, outline: None })
    }
}

/// The island's outline from `height` above its bottom edge down, with the
/// same rounded bottom corners as the body.
fn bottom_of(body: Rect, r: f32, height: f32) -> Vec<Seg> {
    let (x0, x1, y1) = (body.x, body.right(), body.bottom());
    let top = (y1 - height.max(r)).max(body.y);
    vec![
        Seg::MoveTo(x0, top),
        Seg::LineTo(x0, y1 - r),
        Seg::ArcTo(r, r, 0.0, false, false, x0 + r, y1),
        Seg::LineTo(x1 - r, y1),
        Seg::ArcTo(r, r, 0.0, false, false, x1, y1 - r),
        Seg::LineTo(x1, top),
        Seg::Close,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::ImageData;

    /// Frames at 30 a second; the last one's answer.
    fn run(l: &mut Light, now: &mut f64, secs: f64, playing: bool, art: Option<&Image>) -> (Palette, bool) {
        let mut last = l.step(*now, playing, art, false);
        for _ in 0..(secs * 30.0) as usize {
            *now += 1.0 / 30.0;
            last = l.step(*now, playing, art, false);
        }
        last
    }

    #[test]
    fn pausing_eases_to_a_stop_and_a_new_cover_fades_in() {
        let cover = |bgr: [u8; 3]| ImageData::new(1, 1, vec![bgr[0], bgr[1], bgr[2], 255]);
        let (red, blue) = (cover([20, 30, 230]), cover([230, 60, 20]));
        let (mut l, mut now) = (Light::default(), 10.0);
        assert_eq!(run(&mut l, &mut now, 1.0, true, Some(&red)), (red.light_palette(), true));
        now += 1.0 / 30.0;
        assert!(l.step(now, false, Some(&red), false).1 && l.speed > 0.8, "it eases, not stops dead");
        assert!(!run(&mut l, &mut now, 3.0, false, Some(&red)).1, "at rest no frames");
        let at = l.t;
        // A new cover while paused: frames for the fade only, without drift.
        let (mid, live) = run(&mut l, &mut now, 0.3, false, Some(&blue));
        assert!(live && mid != red.light_palette() && mid != blue.light_palette());
        assert_eq!(run(&mut l, &mut now, 0.5, false, Some(&blue)), (blue.light_palette(), false));
        assert_eq!(l.t, at);
        // Held still (animations off, saver): no drift, no frames.
        assert!(!l.step(now + 0.03, true, Some(&blue), true).1);
        assert_eq!(l.t, at);
    }
}