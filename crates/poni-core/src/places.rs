//! Names for a location: GeoNames' cities of 15,000 people or more, one small
//! file for each 5-degree square (`site/places/1/near/` in the repo, served
//! from GitHub; tools/make_world_places.py builds them). Only the squares
//! around the PC are asked for, and nothing of them is kept but the name of
//! the nearest city.
//!
//! A file's lines, fields split by tabs: `C <code> <country>` and
//! `P <name> <search key> <code> <region> <lat> <lng>`. Other lines and extra
//! fields are passed over.

use crate::weather::openmeteo::clean;

/// Where the files are. A new format goes in a new folder.
pub const BASE_URL: &str = "https://raw.githubusercontent.com/lucacadalora/oyenza-studio/main/site/places/1/";
const SQUARE_DEG: f64 = 5.0;
/// Farther than this from every city, the location has no name.
pub const NEAR_KM: f64 = 60.0;
/// The biggest square's file is under 100 KB.
const MAX_BYTES: usize = 512 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct City {
    pub name: String,
    /// "Scotland, United Kingdom", or the country.
    pub region: String,
    pub km: f64,
}

/// The files of the squares within [`NEAR_KM`] of a point, its own first.
pub fn files_near(lat: f64, lng: f64) -> Vec<String> {
    let dlat = NEAR_KM / 111.0;
    // A degree of longitude shrinks toward the poles (held at 80 degrees).
    let dlng = NEAR_KM / (111.0 * lat.abs().min(80.0).to_radians().cos());
    let square = |v: f64| (v / SQUARE_DEG).floor() as i32 * SQUARE_DEG as i32;
    let wrap = |v: i32| (v + 180).rem_euclid(360) - 180;
    let mut out = vec![format!("near/{}_{}", square(lat), wrap(square(lng)))];
    for la in [(lat - dlat).max(-90.0), lat, (lat + dlat).min(89.999)] {
        for lo in [lng - dlng, lng, lng + dlng] {
            let f = format!("near/{}_{}", square(la), wrap(square(lo)));
            if !out.contains(&f) {
                out.push(f);
            }
        }
    }
    out
}

pub fn url(file: &str) -> String {
    format!("{BASE_URL}{file}.txt")
}

/// The city of a file nearest a point, within [`NEAR_KM`].
pub fn nearest(text: &str, lat: f64, lng: f64) -> Option<City> {
    if text.len() > MAX_BYTES {
        return None;
    }
    let mut best: Option<(f64, &str, &str, &str)> = None;
    for line in text.lines() {
        let mut f = line.split('\t');
        if f.next() != Some("P") {
            continue;
        }
        let (Some(name), Some(_key), Some(cc), Some(region), Some(plat), Some(plng)) = (f.next(), f.next(), f.next(), f.next(), f.next(), f.next()) else { continue };
        let (Ok(plat), Ok(plng)) = (plat.parse::<f64>(), plng.parse::<f64>()) else { continue };
        let km = distance_km(lat, lng, plat, plng);
        if km <= NEAR_KM && best.is_none_or(|b| km < b.0) {
            best = Some((km, name, cc, region));
        }
    }
    let (km, name, cc, region) = best?;
    let country = text
        .lines()
        .find_map(|l| {
            let mut f = l.split('\t');
            (f.next() == Some("C") && f.next() == Some(cc)).then(|| f.next()).flatten()
        })
        .unwrap_or("");
    let region = if region.is_empty() { clean(country) } else { format!("{}, {}", clean(region), clean(country)) };
    Some(City { name: clean(name), region, km })
}

/// Great-circle distance in km (haversine).
pub fn distance_km(lat1: f64, lng1: f64, lat2: f64, lng2: f64) -> f64 {
    let r = |d: f64| d.to_radians();
    let a = (r(lat2 - lat1) / 2.0).sin().powi(2) + r(lat1).cos() * r(lat2).cos() * (r(lng2 - lng1) / 2.0).sin().powi(2);
    2.0 * 6371.0088 * a.sqrt().min(1.0).asin()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# cities\nC\tGB\tUnited Kingdom\nC\tUS\tUnited States\textra\nP\tEdinburgh\t\tGB\tScotland\t55.952\t-3.196\t0\nP\tLivingston\t\tGB\tScotland\t55.903\t-3.523\t0\nP\tbroken\n";

    #[test]
    fn names_the_nearest_city() {
        let c = nearest(SAMPLE, 55.95, -3.2).unwrap();
        assert_eq!((c.name.as_str(), c.region.as_str()), ("Edinburgh", "Scotland, United Kingdom"));
        assert!(c.km < 1.0);
        assert_eq!(nearest(SAMPLE, 51.5, -0.1), None, "too far");
        assert_eq!(nearest("", 0.0, 0.0), None);
    }

    #[test]
    fn asks_for_the_squares_around_only() {
        assert_eq!(files_near(51.1, 72.5), ["near/50_70"]);
        assert_eq!(files_near(55.1, -3.0)[..2], ["near/55_-5".to_string(), "near/50_-5".to_string()]);
        assert!(files_near(0.1, 179.9).contains(&"near/0_-180".to_string()));
        assert_eq!(url("near/50_70"), "https://raw.githubusercontent.com/lucacadalora/oyenza-studio/main/site/places/1/near/50_70.txt");
    }
}
