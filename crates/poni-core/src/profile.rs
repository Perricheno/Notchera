//! The Profile page's card: who the person is and where to find them, as a
//! QR code each. What they type (a handle, `@handle`, a phone number or a
//! full link) becomes one `https`, `mailto` or vCard text; nothing else is
//! ever encoded. All of it stays in the settings file on this computer.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The longest name, extra line and typed link, in characters.
/// A Wi-Fi name and password, as the standard caps them.
pub const WIFI_NAME_MAX: usize = 32;
pub const WIFI_PASS_MAX: usize = 63;
pub const NAME_MAX: usize = 60;
pub const LINE_MAX: usize = 60;
pub const INPUT_MAX: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    /// Two short lines under the name: a role, a city.
    pub line1: String,
    pub line2: String,
    /// What was typed for each network, by [`Network::key`].
    pub links: BTreeMap<String, String>,
    /// The network whose code shows.
    pub selected: String,
    /// The guest Wi-Fi's name. Its password is never here: the app keeps it
    /// sealed in a file of its own.
    pub wifi_name: String,
}

/// Where a person can be found. `Contact` is the phone number, encoded as a
/// contact card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    Telegram,
    Whatsapp,
    Instagram,
    Website,
    Contact,
    Email,
    Github,
    Tiktok,
    Youtube,
    Vk,
}

/// What a network's code says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    /// Encoded in the QR code.
    pub payload: String,
    /// The short handle under it: "@name", "+7 700…", "example.com".
    pub handle: String,
    /// What Copy puts on the clipboard: the link, the address or the number.
    pub copy: String,
}

impl Network {
    pub const ALL: [Network; 10] = [
        Network::Telegram,
        Network::Whatsapp,
        Network::Instagram,
        Network::Website,
        Network::Contact,
        Network::Email,
        Network::Github,
        Network::Tiktok,
        Network::Youtube,
        Network::Vk,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Network::Telegram => "telegram",
            Network::Whatsapp => "whatsapp",
            Network::Instagram => "instagram",
            Network::Website => "website",
            Network::Contact => "phone",
            Network::Email => "email",
            Network::Github => "github",
            Network::Tiktok => "tiktok",
            Network::Youtube => "youtube",
            Network::Vk => "vk",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Network::Telegram => "Telegram",
            Network::Whatsapp => "WhatsApp",
            Network::Instagram => "Instagram",
            Network::Website => "Website",
            Network::Contact => "Contact",
            Network::Email => "Email",
            Network::Github => "GitHub",
            Network::Tiktok => "TikTok",
            Network::Youtube => "YouTube",
            Network::Vk => "VK",
        }
    }

    /// The empty field's hint.
    pub fn hint(self) -> &'static str {
        match self {
            Network::Telegram => "Telegram: @name or link",
            Network::Whatsapp => "WhatsApp: +number",
            Network::Instagram => "Instagram: @name",
            Network::Website => "Website: example.com",
            Network::Contact => "Phone: +number",
            Network::Email => "Email address",
            Network::Github => "GitHub: name",
            Network::Tiktok => "TikTok: @name",
            Network::Youtube => "YouTube: @name or link",
            Network::Vk => "VK: name or link",
        }
    }

    /// The hosts a full link of this network may point at, the first being
    /// the one handles are built on.
    fn hosts(self) -> &'static [&'static str] {
        match self {
            Network::Telegram => &["t.me", "telegram.me"],
            Network::Whatsapp => &["wa.me", "api.whatsapp.com", "chat.whatsapp.com"],
            Network::Instagram => &["instagram.com"],
            Network::Github => &["github.com"],
            Network::Tiktok => &["tiktok.com", "vm.tiktok.com"],
            Network::Youtube => &["youtube.com", "youtu.be", "m.youtube.com"],
            Network::Vk => &["vk.com", "vk.ru", "vk.me"],
            Network::Website | Network::Contact | Network::Email => &[],
        }
    }
}

/// Text from outside, safe to draw: one line, no control or direction marks,
/// not too long.
pub fn clean(s: &str, max: usize) -> String {
    let odd = |c: char| c.is_control() || matches!(c, '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
    s.chars().filter(|&c| !odd(c)).take(max).collect()
}

/// What `input` encodes for `net`, or why it can't, in words for the form.
pub fn code(net: Network, input: &str, profile: &Profile) -> Result<Code, &'static str> {
    let s = input.trim();
    if s.is_empty() {
        return Err("Nothing typed");
    }
    if s.chars().count() > INPUT_MAX {
        return Err("Too long");
    }
    match net {
        Network::Contact => contact(s, profile),
        Network::Email => email(s),
        Network::Website => website(s),
        _ => social(net, s),
    }
}

/// The networks that have a code to show, in the fixed order.
pub fn filled(profile: &Profile) -> Vec<(Network, Code)> {
    Network::ALL.into_iter().filter_map(|n| Some((n, code(n, profile.links.get(n.key())?, profile).ok()?))).collect()
}

/// "+7 (700) 123-45-67" → "+77001234567"; `None` for anything that isn't a
/// number.
fn number(s: &str) -> Option<String> {
    let plus = s.starts_with('+');
    let body = s.strip_prefix('+').unwrap_or(s);
    if !body.chars().all(|c| c.is_ascii_digit() || " -().".contains(c)) {
        return None;
    }
    let mut digits: String = body.chars().filter(char::is_ascii_digit).collect();
    let mut plus = plus;
    if !plus && digits.starts_with("00") {
        digits.drain(..2);
        plus = true;
    }
    (7..=15).contains(&digits.len()).then(|| if plus { format!("+{digits}") } else { digits })
}

/// A number with its country code, as digits.
fn international(s: &str) -> Result<String, &'static str> {
    let n = number(s).ok_or("Type a phone number with its country code")?;
    let digits = n.trim_start_matches('+');
    if digits.starts_with('0') || (!n.starts_with('+') && digits.len() == 11 && digits.starts_with('8')) {
        return Err("Start with the country code, like +7 or +44");
    }
    Ok(digits.to_string())
}

/// A link split into its host (lower case, without "www.") and the rest.
/// `None` unless it is a plain `http(s)` address: no sign-in part, no port
/// tricks, no characters a link doesn't carry.
fn split_link(s: &str) -> Option<(bool, String, String)> {
    let lower = s.to_ascii_lowercase();
    let (secure, rest) = match () {
        _ if lower.starts_with("https://") => (true, &s[8..]),
        _ if lower.starts_with("http://") => (false, &s[7..]),
        // "javascript:", "file://", "tel:" and the like.
        _ if s.split(['/', '?', '#']).next().is_some_and(|head| head.contains(':') && !head.rsplit_once(':').is_some_and(|p| p.1.chars().all(|c| c.is_ascii_digit()))) => return None,
        _ if s.contains("://") => return None,
        _ => (true, s),
    };
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, tail) = rest.split_at(cut);
    let (name, port) = host.split_once(':').unwrap_or((host, ""));
    let name = name.to_lowercase();
    let label = |l: &str| !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_alphanumeric() || c == '-');
    if !name.contains('.') || !name.split('.').all(label) || !port.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if tail.chars().any(|c| c.is_whitespace() || c.is_control() || "<>\"'`\\{}|^".contains(c)) {
        return None;
    }
    let host = if port.is_empty() { name } else { format!("{name}:{port}") };
    let tail = if tail == "/" { "" } else { tail };
    Some((secure, host, tail.to_string()))
}

fn website(s: &str) -> Result<Code, &'static str> {
    let (secure, host, tail) = split_link(s).ok_or("Type a web address, like example.com")?;
    let url = format!("{}://{host}{tail}", if secure { "https" } else { "http" });
    let handle = format!("{}{tail}", host.strip_prefix("www.").unwrap_or(&host));
    Ok(Code { payload: url.clone(), handle, copy: url })
}

fn social(net: Network, s: &str) -> Result<Code, &'static str> {
    let hosts = net.hosts();
    let link = |host: &str, tail: &str, handle: String| {
        let url = format!("https://{host}{tail}");
        Ok(Code { payload: url.clone(), handle, copy: url })
    };
    // A full link, or one without its "https://".
    let looks_like_link = s.contains("://") || s.split('/').next().is_some_and(|h| hosts.contains(&h.to_ascii_lowercase().trim_start_matches("www.")));
    if looks_like_link {
        let (_, host, tail) = split_link(s).ok_or("That link can't be used")?;
        let bare = host.strip_prefix("www.").unwrap_or(&host);
        if !hosts.contains(&bare) || tail.is_empty() {
            return Err("The link is for another site");
        }
        let short = tail.trim_start_matches('/').split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
        let handle = match net {
            Network::Whatsapp if bare == "wa.me" && !short.is_empty() && short.chars().all(|c| c.is_ascii_digit()) => format!("+{short}"),
            _ if short.is_empty() || short.contains('/') || short == "send" => format!("{bare}{tail}"),
            _ if short.starts_with('+') || short.starts_with('@') => short.to_string(),
            _ => format!("@{short}"),
        };
        return link(&host, &tail, handle);
    }
    if matches!(net, Network::Whatsapp) {
        let digits = international(s)?;
        return link("wa.me", &format!("/{digits}"), format!("+{digits}"));
    }
    if net == Network::Telegram && (s.starts_with('+') || s.starts_with(|c: char| c.is_ascii_digit())) {
        let digits = international(s)?;
        return link("t.me", &format!("/+{digits}"), format!("+{digits}"));
    }
    let name = s.strip_prefix('@').unwrap_or(s);
    let (extra, max) = match net {
        Network::Telegram => ("_", 32),
        Network::Instagram => ("._", 30),
        Network::Github => ("-", 39),
        Network::Tiktok => ("._", 24),
        Network::Youtube => ("._-", 30),
        _ => ("._", 32),
    };
    if name.is_empty() || name.len() > max || !name.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c)) {
        return Err("Latin letters and digits, without spaces");
    }
    let prefix = match net {
        Network::Tiktok | Network::Youtube => "/@",
        _ => "/",
    };
    link(hosts[0], &format!("{prefix}{name}"), format!("@{name}"))
}

fn email(s: &str) -> Result<Code, &'static str> {
    let s = if s.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("mailto:")) { &s[7..] } else { s };
    let bad = "Type an address, like name@example.com";
    let (local, domain) = s.split_once('@').ok_or(bad)?;
    let local_ok = !local.is_empty() && local.len() <= 64 && local.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c));
    let domain_ok = domain.contains('.') && domain.split('.').all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-'));
    if !local_ok || !domain_ok {
        return Err(bad);
    }
    Ok(Code { payload: format!("mailto:{s}"), handle: s.to_string(), copy: s.to_string() })
}

/// A vCard value: its separators and line breaks escaped.
fn vcard_text(s: &str) -> String {
    s.replace('\\', "\\\\").replace(';', "\\;").replace(',', "\\,").replace(['\r', '\n'], " ")
}

/// The contact card: the name, this number, and the email address and
/// website when they are filled in.
fn contact(s: &str, profile: &Profile) -> Result<Code, &'static str> {
    let phone = number(s).ok_or("Type a phone number, like +7 700 123 45 67")?;
    let name = vcard_text(clean(profile.name.trim(), NAME_MAX).as_str());
    let name = if name.is_empty() { phone.clone() } else { name };
    let mut card = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nN:{name};;;;\r\nFN:{name}\r\nTEL;TYPE=CELL:{phone}\r\n");
    let other = |net: Network| profile.links.get(net.key()).and_then(|v| code(net, v, profile).ok());
    if let Some(c) = other(Network::Email) {
        card.push_str(&format!("EMAIL:{}\r\n", c.copy));
    }
    if let Some(c) = other(Network::Website) {
        card.push_str(&format!("URL:{}\r\n", c.copy));
    }
    card.push_str("END:VCARD\r\n");
    Ok(Code { payload: card, handle: phone.clone(), copy: phone })
}

/// The QR text a phone joins a Wi-Fi network from. An empty password means an
/// open network.
pub fn wifi_code(name: &str, password: &str) -> Result<String, &'static str> {
    if name.trim().is_empty() {
        return Err("Type the network's name");
    }
    if name.len() > WIFI_NAME_MAX {
        return Err("A network name has at most 32 bytes");
    }
    if name.chars().chain(password.chars()).any(char::is_control) {
        return Err("That has characters a network can't have");
    }
    let count = password.chars().count();
    if count > 0 && !(8..=WIFI_PASS_MAX).contains(&count) {
        return Err("A Wi-Fi password has 8 to 63 characters");
    }
    let escape = |s: &str| {
        s.chars().fold(String::new(), |mut out, c| {
            if "\\;,:\"".contains(c) {
                out.push('\\');
            }
            out.push(c);
            out
        })
    };
    Ok(match count {
        0 => format!("WIFI:T:nopass;S:{};;", escape(name)),
        _ => format!("WIFI:T:WPA;S:{};P:{};;", escape(name), escape(password)),
    })
}

impl Profile {
    /// Name, lines and contacts as plain text ("Copy all"). Never the Wi-Fi.
    pub fn as_text(&self) -> String {
        let mut out: Vec<String> = [&self.name, &self.line1, &self.line2].into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        for (net, c) in filled(self) {
            let title = if net == Network::Contact { "Phone" } else { net.title() };
            out.push(format!("{title}: {}", c.copy));
        }
        out.join("\r\n")
    }
    /// Nothing filled in: the page shows what it is for.
    pub fn is_empty(&self) -> bool {
        self.name.trim().is_empty() && self.wifi_name.trim().is_empty() && self.line1.trim().is_empty() && self.line2.trim().is_empty() && self.links.values().all(|v| v.trim().is_empty())
    }

    /// A hand-edited file's text, cut to what the page draws.
    pub fn sanitize(&mut self) {
        self.name = clean(&self.name, NAME_MAX);
        self.line1 = clean(&self.line1, LINE_MAX);
        self.line2 = clean(&self.line2, LINE_MAX);
        self.wifi_name = clean(&self.wifi_name, WIFI_NAME_MAX);
        for v in self.links.values_mut() {
            *v = clean(v, INPUT_MAX);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(net: Network, s: &str) -> Result<String, &'static str> {
        code(net, s, &Profile::default()).map(|c| c.payload)
    }

    #[test]
    fn handles_numbers_and_links_become_one_https_link() {
        use Network::*;
        for s in ["sample_user", "@sample_user", "t.me/sample_user", "https://t.me/sample_user", "http://t.me/sample_user"] {
            assert_eq!(link(Telegram, s).as_deref(), Ok("https://t.me/sample_user"), "{s}");
        }
        assert_eq!(link(Telegram, "+44 20 7946 0958").as_deref(), Ok("https://t.me/+442079460958"));
        for s in ["+7 (700) 000-00-00", "77000000000", "0077000000000", "https://wa.me/77000000000"] {
            assert_eq!(link(Whatsapp, s).as_deref(), Ok("https://wa.me/77000000000"), "{s}");
        }
        assert_eq!(code(Whatsapp, "+77000000000", &Profile::default()).unwrap().handle, "+77000000000");
        assert!(link(Whatsapp, "87000000000").is_err(), "no country code");
        assert_eq!(link(Instagram, "@sample.user").as_deref(), Ok("https://instagram.com/sample.user"));
        assert_eq!(link(Instagram, "https://www.instagram.com/sample.user/").as_deref(), Ok("https://www.instagram.com/sample.user/"));
        assert_eq!(link(Github, "sample-user").as_deref(), Ok("https://github.com/sample-user"));
        assert_eq!(link(Tiktok, "sample").as_deref(), Ok("https://tiktok.com/@sample"));
        assert_eq!(link(Youtube, "@sample").as_deref(), Ok("https://youtube.com/@sample"));
        assert_eq!(link(Vk, "vk.com/sample").as_deref(), Ok("https://vk.com/sample"));
        assert_eq!(link(Website, "Example.com").as_deref(), Ok("https://example.com"));
        assert_eq!(link(Website, "http://example.com:8080/a?b=1").as_deref(), Ok("http://example.com:8080/a?b=1"));
        assert_eq!(link(Email, "name@example.com").as_deref(), Ok("mailto:name@example.com"));
    }

    #[test]
    fn nothing_but_web_mail_and_contact_cards_is_encoded() {
        let bad = [
            "javascript:alert(1)",
            "file:///C:/Windows",
            "ftp://example.com",
            "data:text/html,x",
            "tel:+77000000000",
            "intent://scan/#Intent;end",
            "https://user:pass@example.com",
            "https://example.com/a b",
            "https://",
            "ex ample.com",
        ];
        for s in bad {
            for net in Network::ALL {
                if let Ok(out) = link(net, s) {
                    panic!("{net:?} took {s}: {out}");
                }
            }
        }
        // A link of one network isn't another's.
        assert!(link(Network::Telegram, "https://example.com/sample").is_err());
        assert!(link(Network::Instagram, "https://instagram.com.example.com/x").is_err());
        assert!(link(Network::Email, "a@b.com?subject=x").is_err());
        assert!(link(Network::Website, &"a".repeat(300)).is_err());
    }

    #[test]
    fn the_contact_card_escapes_and_carries_the_other_fields() {
        let mut p = Profile { name: "Sample; Person, Jr\nX".into(), ..Profile::default() };
        p.links.insert("email".into(), "name@example.com".into());
        p.links.insert("website".into(), "example.com".into());
        let c = code(Network::Contact, "+44 20 7946 0958", &p).unwrap();
        assert!(c.payload.starts_with("BEGIN:VCARD\r\nVERSION:3.0\r\n") && c.payload.ends_with("END:VCARD\r\n"));
        assert!(c.payload.contains("FN:Sample\\; Person\\, JrX\r\n"), "{}", c.payload);
        assert!(c.payload.contains("TEL;TYPE=CELL:+442079460958\r\nEMAIL:name@example.com\r\nURL:https://example.com\r\n"));
        assert_eq!(c.copy, "+442079460958");
        // The longest card still fits a QR code.
        p.name = "\u{416}".repeat(NAME_MAX);
        p.links.insert("website".into(), format!("example.com/{}", "a".repeat(180)));
        let c = code(Network::Contact, "+442079460958", &p).unwrap();
        assert!(crate::phonedrop::QrMatrix::encode(&c.payload).is_some());
    }

    #[test]
    fn the_wifi_code_escapes_its_separators() {
        assert_eq!(wifi_code("Guest", "sample-pass").as_deref(), Ok("WIFI:T:WPA;S:Guest;P:sample-pass;;"));
        assert_eq!(wifi_code(r#"a;b,c:d"e\f"#, r"pa;ss\word").as_deref(), Ok(r#"WIFI:T:WPA;S:a\;b\,c\:d\"e\\f;P:pa\;ss\\word;;"#));
        assert_eq!(wifi_code("Open cafe", "").as_deref(), Ok("WIFI:T:nopass;S:Open cafe;;"));
        assert!(wifi_code("", "sample-pass").is_err());
        assert!(wifi_code("Guest", "short").is_err());
        assert!(wifi_code("Guest", &"x".repeat(64)).is_err());
        assert!(wifi_code(&"n".repeat(33), "").is_err());
        assert!(wifi_code("Gu\nest", "").is_err());
    }

    #[test]
    fn copy_all_has_the_contacts_and_never_the_wifi() {
        let mut p = Profile { name: "Sample".into(), line2: "London".into(), wifi_name: "SecretNet".into(), ..Profile::default() };
        p.links.insert("phone".into(), "+44 20 7946 0958".into());
        p.links.insert("telegram".into(), "sample".into());
        assert_eq!(p.as_text(), "Sample\r\nLondon\r\nTelegram: https://t.me/sample\r\nPhone: +442079460958");
    }

    #[test]
    fn only_filled_networks_show() {
        let mut p = Profile::default();
        assert!(p.is_empty() && filled(&p).is_empty());
        p.links.insert("vk".into(), "sample".into());
        p.links.insert("telegram".into(), "sample".into());
        p.links.insert("instagram".into(), "not a name".into());
        assert_eq!(filled(&p).iter().map(|f| f.0).collect::<Vec<_>>(), [Network::Telegram, Network::Vk]);
        assert!(!p.is_empty());
    }
}
