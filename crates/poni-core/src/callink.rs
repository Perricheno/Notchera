//! Calendar links pasted into Settings: what is accepted, how a link is shown
//! (never whole: it is the key to the calendar), when it is read again, and
//! what a failure says. The HTTP and the sealed files are the Windows crate's.

use serde::{Deserialize, Serialize};

/// Read again this often while someone is at the PC (calendar apps publish
/// changes minutes to hours late, so more often buys nothing).
pub const EVERY_S: i64 = 30 * 60;
/// A file larger than this is refused.
pub const MAX_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_REDIRECTS: usize = 5;
pub const MAX_LINKS: usize = 12;
const MAX_URL: usize = 2048;

/// One calendar, as kept sealed on disk.
#[derive(Clone, Serialize, Deserialize)]
pub struct Link {
    pub id: u32,
    pub name: String,
    /// An index into the Settings section's colours.
    pub colour: u8,
    pub url: String,
}

/// Never the address: it would end up in a log.
impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Link({})", self.id)
    }
}

/// The pasted text as an https address. `webcal://` is the same file over
/// https. The error is a sentence for the person.
pub fn normalize(text: &str) -> Result<String, &'static str> {
    let text = text.trim().trim_matches(['<', '>', '"']);
    if text.is_empty() {
        return Err("The clipboard is empty. Copy the calendar's link first.");
    }
    if text.len() > MAX_URL || text.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\\') {
        return Err("That isn't a calendar link. Copy the address alone.");
    }
    let Some((scheme, rest)) = text.split_once("://") else { return Err("That isn't a link. It should start with https:// or webcal://.") };
    match scheme.to_ascii_lowercase().as_str() {
        "https" | "webcal" | "webcals" => {}
        "http" => return Err("Only https links: an http link would travel unprotected."),
        _ => return Err("That isn't a calendar link. It should start with https:// or webcal://."),
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || !authority.contains('.') {
        return Err("That link has no proper web address in it.");
    }
    Ok(format!("https://{rest}"))
}

/// The link as Settings shows it: the site, then dots.
pub fn mask(url: &str) -> String {
    let host = url.split_once("://").map_or("", |(_, r)| r).split(['/', '?', '#']).next().unwrap_or("");
    format!("{host}/\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}")
}

/// Where a redirect from `base` to `location` goes: https only.
pub fn redirect(base: &str, location: &str) -> Option<String> {
    if location.starts_with("//") {
        return normalize(&format!("https:{location}")).ok();
    }
    if location.starts_with('/') {
        let rest = base.strip_prefix("https://")?;
        let authority = rest.split(['/', '?', '#']).next()?;
        return normalize(&format!("https://{authority}{location}")).ok();
    }
    if location.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) {
        return normalize(location).ok();
    }
    None
}

/// Seconds until the next read: half an hour, or after `fails` failures in a
/// row 5, 10, 20… minutes up to six hours.
pub fn wait_after(fails: u32) -> i64 {
    if fails == 0 {
        EVERY_S
    } else {
        (300i64 << (fails - 1).min(7)).min(6 * 3600)
    }
}

/// An HTTP status as a sentence.
pub fn status_text(status: u16) -> String {
    match status {
        401 | 403 => "The calendar refused the link. It may have been reset or made private: copy it again.".into(),
        404 | 410 => "There is no calendar at this link any more. Copy the new one.".into(),
        429 => "The calendar asked us to slow down. Trying again later.".into(),
        500..=599 => format!("The calendar's server is having trouble ({status}). Trying again later."),
        _ => format!("The calendar's server answered {status}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_https_and_webcal_only() {
        assert_eq!(normalize("  webcal://p01-caldav.example.com/published/2/abc ").unwrap(), "https://p01-caldav.example.com/published/2/abc");
        assert_eq!(normalize("<https://calendar.example.com/ical/x%40y/private-1/basic.ics>").unwrap(), "https://calendar.example.com/ical/x%40y/private-1/basic.ics");
        for bad in ["", "hello", "http://example.com/a.ics", "file:///c:/a.ics", "https://user@example.com/a", "https://nohost", "https://example.com/a b", "https:///a"] {
            assert!(normalize(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_secret_never_shows() {
        let url = "https://calendar.example.com/ical/me/private-SECRET/basic.ics?key=SECRET2";
        assert!(!mask(url).contains("SECRET"));
        assert!(mask(url).starts_with("calendar.example.com/"));
        let link = Link { id: 1, name: "n".into(), colour: 0, url: url.into() };
        assert!(!format!("{link:?}").contains("SECRET"));
    }

    #[test]
    fn redirects_stay_on_https() {
        let base = "https://a.example.com/x/y.ics";
        assert_eq!(redirect(base, "/z").as_deref(), Some("https://a.example.com/z"));
        assert_eq!(redirect(base, "//b.example.com/z").as_deref(), Some("https://b.example.com/z"));
        assert_eq!(redirect(base, "https://b.example.com/z").as_deref(), Some("https://b.example.com/z"));
        for bad in ["http://b.example.com/z", "z.ics", "file:///c:/x", ""] {
            assert_eq!(redirect(base, bad), None, "{bad}");
        }
    }

    #[test]
    fn backs_off() {
        assert_eq!([0, 1, 2, 3, 20].map(wait_after), [1800, 300, 600, 1200, 21600]);
    }
}
