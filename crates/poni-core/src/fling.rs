//! The motion after a finger lifts: how fast it was going, a glide that
//! slows with friction, and the spring that lands a swiped page.

/// The glide's speed falls to 1/e in this many seconds.
const FRICTION_S: f32 = 0.33;
/// Slower than this (DIPs a second) a glide has stopped.
const STOPPED: f32 = 24.0;
/// The landing spring's pace, radians a second: critically damped, there
/// after about a quarter of a second.
const LAND: f32 = 22.0;
/// The speed is read over the finger's last this many seconds.
const WINDOW_S: f64 = 0.08;
/// A finger that rested this long before lifting has no flick.
const RESTED_S: f64 = 0.07;

/// Where the finger was lately, to say how fast it was going.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tracker {
    samples: [(f64, f32, f32); 16],
    n: usize,
}

impl Tracker {
    pub fn push(&mut self, t: f64, x: f32, y: f32) {
        self.samples[self.n % self.samples.len()] = (t, x, y);
        self.n += 1;
    }

    /// DIPs a second across and down, at `now`.
    pub fn velocity(&self, now: f64) -> (f32, f32) {
        let held = &self.samples[..self.n.min(self.samples.len())];
        let Some(&last) = held.iter().max_by(|a, b| a.0.total_cmp(&b.0)) else { return (0.0, 0.0) };
        if now - last.0 > RESTED_S {
            return (0.0, 0.0);
        }
        let first = held.iter().filter(|s| last.0 - s.0 <= WINDOW_S).min_by(|a, b| a.0.total_cmp(&b.0)).copied().unwrap_or(last);
        let dt = (last.0 - first.0) as f32;
        if dt < 0.004 {
            return (0.0, 0.0);
        }
        ((last.1 - first.1) / dt, (last.2 - first.2) / dt)
    }
}

/// A glide at `v` DIPs a second.
#[derive(Clone, Copy, Debug)]
pub struct Fling {
    v: f32,
}

impl Fling {
    /// None: too slow to glide at all.
    pub fn new(v: f32) -> Option<Fling> {
        (v.abs() >= 4.0 * STOPPED).then_some(Fling { v: v.clamp(-6000.0, 6000.0) })
    }

    /// How far it goes in the next `dt` seconds; None once it has stopped.
    pub fn step(&mut self, dt: f32) -> Option<f32> {
        if self.v.abs() < STOPPED {
            return None;
        }
        let keep = (-dt / FRICTION_S).exp();
        let d = self.v * FRICTION_S * (1.0 - keep);
        self.v *= keep;
        Some(d)
    }
}

/// A value `x` going at `v` to rest at 0, `dt` seconds on: (where, speed).
/// At rest it is exactly (0, 0).
pub fn land(x: f32, v: f32, dt: f32) -> (f32, f32) {
    let c = v + LAND * x;
    let fall = (-LAND * dt).exp();
    let at = (x + c * dt) * fall;
    let speed = (c - LAND * (x + c * dt)) * fall;
    // Arrived, or about to cross over: a page doesn't bounce.
    if (at.abs() < 0.5 && speed.abs() < 30.0) || at * x < 0.0 {
        (0.0, 0.0)
    } else {
        (at, speed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_is_the_last_stretchs_and_a_rested_finger_has_none() {
        let mut t = Tracker::default();
        for i in 0..40 {
            t.push(f64::from(i) * 0.008, 0.0, i as f32 * 8.0);
        }
        let (_, vy) = t.velocity(39.0 * 0.008);
        assert!((vy - 1000.0).abs() < 20.0, "{vy}");
        assert_eq!(t.velocity(39.0 * 0.008 + 0.2), (0.0, 0.0));
    }

    #[test]
    fn a_glide_slows_and_stops_the_same_at_any_rate() {
        let run = |hz: f32| {
            let mut f = Fling::new(1500.0).unwrap();
            let (mut total, mut last) = (0.0, f32::MAX);
            while let Some(d) = f.step(1.0 / hz) {
                assert!(d > 0.0 && d < last, "slowing");
                (total, last) = (total + d, d);
            }
            total
        };
        assert!((run(60.0) - run(144.0)).abs() < 5.0);
        assert!(run(90.0) > 400.0);
        assert!(Fling::new(40.0).is_none());
    }

    #[test]
    fn a_page_lands_without_bouncing() {
        let (mut x, mut v) = (300.0, -2000.0);
        for _ in 0..60 {
            (x, v) = land(x, v, 1.0 / 90.0);
            assert!(x >= 0.0);
        }
        assert_eq!((x, v), (0.0, 0.0));
    }
}
