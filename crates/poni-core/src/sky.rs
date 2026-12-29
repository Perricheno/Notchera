//! The sun and moon over one place, worked out here (no network): when the
//! sun rises, sets and stands highest, the golden and blue hours, polar days
//! and nights, and the moon's phase. Positions come from [`crate::astro`].
//!
//! A "day" is any 24 hours from `start`, the place's midnight in UTC seconds.
//! The day is sampled every ten minutes and each crossing narrowed to the
//! second, so it needs no special cases at high latitudes.

use crate::astro::{self, unix_to_jd};

pub const DAY_S: i64 = 86_400;
/// The sun's centre at sunrise and sunset: its radius and the refraction.
pub const HORIZON: f64 = -0.833;
/// Golden hour: the sun between these two altitudes.
pub const GOLDEN: (f64, f64) = (-4.0, 6.0);
/// Blue hour: the sun between these two altitudes.
pub const BLUE: (f64, f64) = (-6.0, -4.0);
const STEP_S: i64 = 600;

/// The sun's altitude at a UTC moment, degrees.
pub fn altitude(lat: f64, lng: f64, unix: i64) -> f64 {
    astro::sun_altitude(unix_to_jd(unix), lat, lng)
}

/// The moments in `(from, to]` when the sun crosses `level` degrees, each with
/// whether it was rising.
pub fn crossings(lat: f64, lng: f64, from: i64, to: i64, level: f64) -> Vec<(i64, bool)> {
    let above = |t: i64| altitude(lat, lng, t) > level;
    let mut out = Vec::new();
    let (mut a, mut was) = (from, above(from));
    while a < to {
        let b = (a + STEP_S).min(to);
        let is = above(b);
        if is != was {
            let (mut lo, mut hi) = (a, b);
            while hi - lo > 1 {
                let mid = lo + (hi - lo) / 2;
                if above(mid) == was {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            out.push((hi, is));
        }
        (a, was) = (b, is);
    }
    out
}

/// The parts of `[from, to]` with the sun between `lo` and `hi` degrees.
pub fn spans(lat: f64, lng: f64, from: i64, to: i64, (lo, hi): (f64, f64)) -> Vec<(i64, i64)> {
    let mut marks = vec![from, to];
    for level in [lo, hi] {
        marks.extend(crossings(lat, lng, from, to, level).iter().map(|c| c.0));
    }
    marks.sort_unstable();
    marks
        .windows(2)
        .filter(|w| w[1] > w[0])
        .filter(|w| {
            let alt = altitude(lat, lng, w[0] + (w[1] - w[0]) / 2);
            alt > lo && alt <= hi
        })
        .map(|w| (w[0], w[1]))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayKind {
    Normal,
    /// The sun stays up all day.
    PolarDay,
    /// The sun stays down all day.
    PolarNight,
}

/// One day's sun.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Day {
    pub start: i64,
    pub rise: Option<i64>,
    pub set: Option<i64>,
    /// When the sun stands highest, and how high (degrees).
    pub noon: i64,
    pub noon_alt: f64,
    /// Seconds with the sun up.
    pub length_s: i64,
    pub kind: DayKind,
}

pub fn day(lat: f64, lng: f64, start: i64) -> Day {
    let end = start + DAY_S;
    let crossed = crossings(lat, lng, start, end, HORIZON);
    let rise = crossed.iter().find(|c| c.1).map(|c| c.0);
    let set = crossed.iter().rev().find(|c| !c.1).map(|c| c.0);

    let mut up = altitude(lat, lng, start) > HORIZON;
    let (mut since, mut length_s) = (start, 0);
    for &(t, rising) in &crossed {
        if up {
            length_s += t - since;
        }
        (since, up) = (t, rising);
    }
    if up {
        length_s += end - since;
    }
    let kind = match (crossed.is_empty(), up) {
        (true, true) => DayKind::PolarDay,
        (true, false) => DayKind::PolarNight,
        _ => DayKind::Normal,
    };

    // The highest sample, then a finer look on both sides of it.
    let best = |from: i64, to: i64, step: usize| (from..=to).step_by(step).max_by(|&a, &b| altitude(lat, lng, a).total_cmp(&altitude(lat, lng, b))).unwrap_or(from);
    let rough = best(start, end, STEP_S as usize);
    let noon = best((rough - STEP_S).max(start), (rough + STEP_S).min(end), 15);
    Day { start, rise, set, noon, noon_alt: altitude(lat, lng, noon), length_s, kind }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SunEvent {
    Sunrise,
    Sunset,
}

impl SunEvent {
    pub fn name(self) -> &'static str {
        match self {
            SunEvent::Sunrise => "Sunrise",
            SunEvent::Sunset => "Sunset",
        }
    }
}

/// The next sunrise or sunset after `now`. In a polar day or night that may
/// be months away; `None` only where none comes within 200 days.
pub fn next_event(lat: f64, lng: f64, now: i64) -> Option<(SunEvent, i64)> {
    (0..200).find_map(|d| {
        let from = now + d * DAY_S;
        crossings(lat, lng, from, from + DAY_S, HORIZON)
            .first()
            .map(|&(t, rising)| (if rising { SunEvent::Sunrise } else { SunEvent::Sunset }, t))
    })
}

/// The five moments of a day the page follows, in the order they come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    /// Civil dawn: the sun 6 degrees under, coming up.
    FirstLight,
    Sunrise,
    Noon,
    Sunset,
    /// Civil dusk.
    LastLight,
}

impl Moment {
    pub const ALL: [Moment; 5] = [Moment::FirstLight, Moment::Sunrise, Moment::Noon, Moment::Sunset, Moment::LastLight];

    pub fn name(self) -> &'static str {
        match self {
            Moment::FirstLight => "First light",
            Moment::Sunrise => "Sunrise",
            Moment::Noon => "Noon",
            Moment::Sunset => "Sunset",
            Moment::LastLight => "Last light",
        }
    }
}

/// The five moments around the solar noon of the date starting at `start`, in
/// [`Moment::ALL`]'s order, so those that happen are in time order too (a
/// sunset after midnight stays with its own day). `None` where the sun never
/// crosses that height: a polar day or night, a white night.
pub fn moments(lat: f64, lng: f64, start: i64) -> [Option<i64>; 5] {
    let noon = day(lat, lng, start).noon;
    let before = |level| crossings(lat, lng, noon - DAY_S / 2, noon, level).iter().rev().find(|c| c.1).map(|c| c.0);
    let after = |level| crossings(lat, lng, noon, noon + DAY_S / 2, level).iter().find(|c| !c.1).map(|c| c.0);
    [before(BLUE.0), before(HORIZON), Some(noon), after(HORIZON), after(BLUE.0)]
}

/// The first of the five moments after `now`, on the place's clock `offset`
/// seconds east of UTC. There is always one: the sun has a noon every day.
pub fn next_moment(lat: f64, lng: f64, now: i64, offset: i64) -> Option<(Moment, i64)> {
    let today = (now + offset).div_euclid(DAY_S) * DAY_S - offset;
    (-1..=2)
        .flat_map(|d| Moment::ALL.into_iter().zip(moments(lat, lng, today + d * DAY_S)))
        .filter_map(|(m, t)| t.filter(|&t| t > now).map(|t| (m, t)))
        .min_by_key(|&(_, t)| t)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moon {
    /// Where the month stands: 0 new, 0.25 first quarter, 0.5 full, 0.75 last.
    pub phase: f64,
    /// The lit share of the disc, 0 to 1.
    pub lit: f64,
}

impl Moon {
    pub fn name(&self) -> &'static str {
        // The four exact phases take about a day each side.
        const NEAR: f64 = 0.034;
        let p = self.phase;
        match () {
            _ if !(NEAR..=1.0 - NEAR).contains(&p) => "New moon",
            _ if (p - 0.25).abs() <= NEAR => "First quarter",
            _ if (p - 0.5).abs() <= NEAR => "Full moon",
            _ if (p - 0.75).abs() <= NEAR => "Last quarter",
            _ if p < 0.25 => "Waxing crescent",
            _ if p < 0.5 => "Waxing gibbous",
            _ if p < 0.75 => "Waning gibbous",
            _ => "Waning crescent",
        }
    }
}

pub fn moon(unix: i64) -> Moon {
    let jd = unix_to_jd(unix);
    let (m, s) = (astro::moon(jd), astro::sun(jd));
    let ahead = (m.lon - s.lon).rem_euclid(360.0);
    let apart = (m.lat.to_radians().cos() * ahead.to_radians().cos()).clamp(-1.0, 1.0).acos();
    Moon { phase: ahead / 360.0, lit: (1.0 - apart.cos()) / 2.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datetime::days_from_civil;

    /// UTC seconds of a date and time.
    fn at(y: i32, mo: u8, d: u8, h: i64, mi: i64) -> i64 {
        days_from_civil(y, mo, d) * DAY_S + h * 3600 + mi * 60
    }

    /// Published sunrise, sunset and day length (sunrise-sunset.org, read
    /// 29 December 2026), each at the city's own clock offset.
    #[test]
    fn matches_published_sunrise_and_sunset() {
        type T = (i32, u8, u8, i64, i64);
        let cases: [(&str, f64, f64, i64, T, T, i64); 7] = [
            ("London, June", 51.51, -0.13, 1, (2026, 6, 21, 3, 43), (2026, 6, 21, 20, 22), 59913),
            ("London, December", 51.51, -0.13, 0, (2026, 12, 21, 8, 4), (2026, 12, 21, 15, 54), 28192),
            ("New York", 40.71, -74.01, -4, (2026, 6, 21, 9, 25), (2026, 6, 22, 0, 31), 54344),
            ("Sydney", -33.87, 151.21, 11, (2026, 12, 20, 18, 41), (2026, 12, 21, 9, 5), 51883),
            ("Tokyo", 35.68, 139.69, 9, (2026, 3, 19, 20, 45), (2026, 3, 20, 8, 52), 43636),
            ("Astana, June", 51.13, 71.43, 5, (2026, 6, 20, 22, 59), (2026, 6, 21, 15, 33), 59661),
            ("Nairobi", -1.29, 36.82, 3, (2026, 9, 23, 3, 22), (2026, 9, 23, 15, 29), 43609),
        ];
        for (name, lat, lng, offset, rise, set, length) in cases {
            let t = |x: T| at(x.0, x.1, x.2, x.3, x.4);
            // The local date is the one the published sunset falls on.
            let date = (t(set) + offset * 3600).div_euclid(DAY_S);
            let d = day(lat, lng, date * DAY_S - offset * 3600);
            assert_eq!(d.kind, DayKind::Normal, "{name}");
            assert!((d.rise.unwrap() - t(rise)).abs() <= 120, "{name}: rise off {} s", d.rise.unwrap() - t(rise));
            assert!((d.set.unwrap() - t(set)).abs() <= 120, "{name}: set off {} s", d.set.unwrap() - t(set));
            assert!((d.length_s - length).abs() <= 180, "{name}: length off {} s", d.length_s - length);
        }
    }

    #[test]
    fn astana_in_winter_has_its_published_times_and_noon() {
        // 29 December 2026: sunrise 03:17:53, noon 07:16:12, sunset 11:14:30 UTC.
        let d = day(51.13, 71.43, at(2026, 12, 29, 0, 0) - 5 * 3600);
        let day0 = at(2026, 12, 29, 0, 0);
        assert!((d.rise.unwrap() - day0 - 11873).abs() <= 120);
        assert!((d.noon - day0 - 26172).abs() <= 120);
        assert!((d.set.unwrap() - day0 - 40470).abs() <= 120);
        assert!((d.noon_alt - 15.7).abs() < 0.5, "{}", d.noon_alt);
    }

    #[test]
    fn polar_day_and_night() {
        // Tromso at the two solstices.
        let june = day(69.65, 18.96, at(2026, 6, 21, 0, 0) - 2 * 3600);
        assert_eq!((june.kind, june.rise, june.set, june.length_s), (DayKind::PolarDay, None, None, DAY_S));
        let dec = day(69.65, 18.96, at(2026, 12, 21, 0, 0) - 3600);
        assert_eq!((dec.kind, dec.rise, dec.length_s), (DayKind::PolarNight, None, 0));
        // The sun comes back in the middle of January.
        let (event, t) = next_event(69.65, 18.96, at(2026, 12, 21, 12, 0)).unwrap();
        assert_eq!(event, SunEvent::Sunrise);
        assert!(t > at(2027, 1, 10, 0, 0) && t < at(2027, 1, 20, 0, 0), "{t}");
    }

    #[test]
    fn next_event_follows_the_clock() {
        let before = at(2026, 6, 21, 2, 0);
        let (e, t) = next_event(51.51, -0.13, before).unwrap();
        assert_eq!(e, SunEvent::Sunrise);
        let (e, _) = next_event(51.51, -0.13, t).unwrap();
        assert_eq!(e, SunEvent::Sunset);
    }

    #[test]
    fn golden_and_blue_hours_surround_the_sun() {
        let start = at(2026, 3, 20, 0, 0);
        let d = day(51.51, -0.13, start);
        let golden = spans(51.51, -0.13, start, start + DAY_S, GOLDEN);
        let blue = spans(51.51, -0.13, start, start + DAY_S, BLUE);
        assert_eq!((golden.len(), blue.len()), (2, 2));
        assert!(golden[0].0 < d.rise.unwrap() && d.rise.unwrap() < golden[0].1);
        assert!(golden[1].0 < d.set.unwrap() && d.set.unwrap() < golden[1].1);
        assert_eq!(blue[0].1, golden[0].0);
    }

    #[test]
    fn the_five_moments_run_in_order() {
        let start = at(2026, 12, 29, 0, 0) - 5 * 3600;
        let five = moments(51.13, 71.43, start).map(|t| t.expect("all five in an Astana winter"));
        assert!(five.windows(2).all(|w| w[0] < w[1]), "{five:?}");
        assert_eq!(Some(five[1]), day(51.13, 71.43, start).rise);
        // Each is the next until it passes; after the last, tomorrow's first.
        assert_eq!(next_moment(51.13, 71.43, five[0] - 1, 5 * 3600), Some((Moment::FirstLight, five[0])));
        assert_eq!(next_moment(51.13, 71.43, five[2], 5 * 3600), Some((Moment::Sunset, five[3])));
        let (m, t) = next_moment(51.13, 71.43, five[4], 5 * 3600).unwrap();
        assert!(m == Moment::FirstLight && t > five[4] + 3600, "{m:?} {t}");
    }

    #[test]
    fn a_polar_day_and_night_have_fewer_moments() {
        // Tromso: in June only noon; in December twilight and noon, no sun.
        let june = moments(69.65, 18.96, at(2026, 6, 21, 0, 0) - 2 * 3600);
        assert_eq!(june.map(|t| t.is_some()), [false, false, true, false, false]);
        let dec = moments(69.65, 18.96, at(2026, 12, 29, 0, 0) - 3600);
        assert_eq!(dec.map(|t| t.is_some()), [true, false, true, false, true]);
        assert!(next_moment(69.65, 18.96, at(2026, 6, 21, 12, 0), 2 * 3600).is_some_and(|(m, _)| m == Moment::Noon));
    }

    #[test]
    fn moon_phases_at_known_moments() {
        // 17 February 2026 12:01 UTC: new moon (annular eclipse).
        let new = moon(at(2026, 2, 17, 12, 1));
        assert!(new.lit < 0.001 && new.name() == "New moon", "{new:?}");
        // 3 March 2026 11:38 UTC: full moon (total eclipse).
        let full = moon(at(2026, 3, 3, 11, 38));
        assert!(full.lit > 0.999 && (full.phase - 0.5).abs() < 0.003, "{full:?}");
        assert_eq!(full.name(), "Full moon");
        let waxing = moon(at(2026, 2, 21, 12, 0));
        assert_eq!(waxing.name(), "Waxing crescent");
    }
}
