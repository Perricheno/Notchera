//! The pure half of codes from mail: reading IMAP's answers, decoding a
//! message's text (MIME), and the codes the island holds for a few minutes.
//! Everything a server sends is taken as hostile: every size is limited and
//! nothing here panics on broken input. No I/O (`poni::services::mail`).

use serde::{Deserialize, Serialize};

/// Settings, "Show codes".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CodeShow {
    #[default]
    On,
    /// Dots until the pointer is on it; a click copies either way.
    Hover,
    /// No codes: none are looked for and no mail is read.
    Off,
}

/// Where the mail connection stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MailStatus {
    /// No account.
    #[default]
    Off,
    Connecting,
    /// Signed in and waiting for new mail.
    Connected,
    /// The server can't be reached; trying again.
    Offline,
    /// The secure connection failed (the certificate, or TLS itself).
    Insecure,
    /// The server said no to the address or app password.
    Refused,
    /// An account, but resting: the PC is locked or asleep, or codes are off.
    Paused,
}

impl MailStatus {
    /// In plain words, for Settings.
    pub fn words(self) -> &'static str {
        match self {
            MailStatus::Off => "Not connected.",
            MailStatus::Connecting => "Connecting\u{2026}",
            MailStatus::Connected => "Connected. New codes show on the island.",
            MailStatus::Offline => "Can't reach the mail server. Trying again.",
            MailStatus::Insecure => "The secure connection failed, so nothing was sent. Trying again.",
            MailStatus::Refused => "Sign-in refused. Check the address and use an app password, not your usual one.",
            MailStatus::Paused => "Paused while locked, asleep or with codes off.",
        }
    }
}

// ---------------------------------------------------------------- codes held

/// How long the card stays up, and how long a code is kept at all.
pub const CARD_S: f64 = 20.0;
pub const KEEP_S: f64 = 300.0;
/// Codes held at once.
pub const MAX_CODES: usize = 3;

/// One code held in memory. Its digits are overwritten when it goes, and it
/// never prints them.
pub struct CodeEntry {
    pub id: u32,
    pub sender: String,
    code: String,
    pub at: f64,
    pub copied_at: Option<f64>,
}

impl CodeEntry {
    pub fn code(&self) -> &str {
        &self.code
    }
}

impl Drop for CodeEntry {
    fn drop(&mut self) {
        wipe(std::mem::take(&mut self.code));
    }
}

/// Overwrite a string's bytes before it is freed.
pub fn wipe(s: String) {
    let mut bytes = s.into_bytes();
    bytes.fill(0);
    std::hint::black_box(&bytes);
}

impl std::fmt::Debug for CodeEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CodeEntry(#{})", self.id)
    }
}

#[derive(Debug, Default)]
pub struct Codes {
    /// Newest first.
    list: Vec<CodeEntry>,
    next: u32,
}

impl Codes {
    /// Holds a new code; None for one already held (the same code from the
    /// mail and from a notification).
    pub fn add(&mut self, sender: &str, code: String, now: f64) -> Option<u32> {
        self.prune(now);
        if self.list.iter().any(|c| c.code == code) {
            wipe(code);
            return None;
        }
        self.next = self.next.wrapping_add(1);
        let sender: String = sender.chars().filter(|c| !c.is_control()).take(48).collect();
        self.list.insert(0, CodeEntry { id: self.next, sender, code, at: now, copied_at: None });
        self.list.truncate(MAX_CODES);
        Some(self.next)
    }

    /// Wipes what is older than five minutes; true when something went.
    pub fn prune(&mut self, now: f64) -> bool {
        let n = self.list.len();
        self.list.retain(|c| now - c.at < KEEP_S);
        n != self.list.len()
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    pub fn get(&self, id: u32) -> Option<&CodeEntry> {
        self.list.iter().find(|c| c.id == id)
    }

    pub fn copied(&mut self, id: u32, now: f64) {
        if let Some(c) = self.list.iter_mut().find(|c| c.id == id) {
            c.copied_at = Some(now);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &CodeEntry> {
        self.list.iter()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// When the next code is due to be wiped.
    pub fn next_expiry(&self) -> Option<f64> {
        self.list.iter().map(|c| c.at + KEEP_S).reduce(f64::min)
    }
}

/// What the app shows of codes and the mail account.
#[derive(Default)]
pub struct MailView {
    pub status: MailStatus,
    /// The address connected or being connected.
    pub account: Option<String>,
    /// The Settings window's two fields.
    pub address: String,
    pub password: String,
    /// What went wrong with them.
    pub note: Option<&'static str>,
    pub codes: Codes,
}

// ---------------------------------------------------------------- IMAP values

/// One item of an IMAP answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Value {
    Atom(String),
    Str(Vec<u8>),
    List(Vec<Value>),
    Nil,
}

impl Value {
    pub fn list(&self) -> &[Value] {
        match self {
            Value::List(l) => l,
            _ => &[],
        }
    }

    /// The bytes of a string or atom.
    pub fn bytes(&self) -> &[u8] {
        match self {
            Value::Str(s) => s,
            Value::Atom(a) => a.as_bytes(),
            _ => &[],
        }
    }

    fn lower(&self) -> String {
        String::from_utf8_lossy(&self.bytes()[..self.bytes().len().min(128)]).to_ascii_lowercase()
    }
}

/// Lists nested deeper than this are refused.
const MAX_DEPTH: usize = 24;
const MAX_ITEMS: usize = 4_000;

/// The items of one response line, its literals (`{n}` CRLF and n bytes)
/// in place. A `[...]` stays part of its atom, spaces and all
/// (`BODY[HEADER.FIELDS (FROM SUBJECT)]`). None for what doesn't parse.
pub fn parse_values(line: &[u8]) -> Option<Vec<Value>> {
    let mut at = 0;
    let mut budget = MAX_ITEMS;
    parse_list(line, &mut at, 0, &mut budget)
}

fn parse_list(b: &[u8], at: &mut usize, depth: usize, budget: &mut usize) -> Option<Vec<Value>> {
    let mut out = Vec::new();
    loop {
        while matches!(b.get(*at), Some(b' ' | b'\r' | b'\n')) {
            *at += 1;
        }
        let Some(&c) = b.get(*at) else { return (depth == 0).then_some(out) };
        *budget = budget.checked_sub(1)?;
        match c {
            b')' => {
                *at += 1;
                return (depth > 0).then_some(out);
            }
            b'(' => {
                if depth >= MAX_DEPTH {
                    return None;
                }
                *at += 1;
                out.push(Value::List(parse_list(b, at, depth + 1, budget)?));
            }
            b'"' => {
                *at += 1;
                let mut s = Vec::new();
                loop {
                    match *b.get(*at)? {
                        b'"' => break,
                        b'\\' => {
                            *at += 1;
                            s.push(*b.get(*at)?);
                        }
                        x => s.push(x),
                    }
                    *at += 1;
                }
                *at += 1;
                out.push(Value::Str(s));
            }
            b'{' => {
                let close = *at + b[*at..].iter().position(|&x| x == b'}')?;
                let n: usize = std::str::from_utf8(&b[*at + 1..close]).ok()?.parse().ok()?;
                let from = close + 3;
                if b.get(close + 1..from) != Some(b"\r\n") {
                    return None;
                }
                let to = from.checked_add(n)?;
                out.push(Value::Str(b.get(from..to)?.to_vec()));
                *at = to;
            }
            _ => {
                let from = *at;
                let mut square = 0usize;
                while let Some(&x) = b.get(*at) {
                    match x {
                        b'[' => square += 1,
                        b']' => square = square.saturating_sub(1),
                        b' ' | b'(' | b')' | b'\r' | b'\n' if square == 0 => break,
                        b'\r' | b'\n' => break,
                        _ => {}
                    }
                    *at += 1;
                }
                let atom = String::from_utf8_lossy(&b[from..*at]).into_owned();
                out.push(if atom.eq_ignore_ascii_case("NIL") { Value::Nil } else { Value::Atom(atom) });
            }
        }
    }
}

/// The named item of a FETCH's list: the value after the atom starting with
/// `name` (upper case).
pub fn item<'a>(fetch: &'a [Value], name: &str) -> Option<&'a Value> {
    fetch.chunks(2).find_map(|p| match p {
        [Value::Atom(a), v] if a.to_ascii_uppercase().starts_with(name) => Some(v),
        _ => None,
    })
}

// ---------------------------------------------------------------- MIME

/// The one part of a message worth reading for a code.
#[derive(Debug, PartialEq, Eq)]
pub struct TextPart {
    /// IMAP's section number ("1", "2.1").
    pub section: String,
    pub html: bool,
    /// The transfer encoding, lower case.
    pub encoding: String,
    pub charset: String,
}

/// From a BODYSTRUCTURE: the first plain text part that isn't an attachment,
/// else the first HTML one.
pub fn text_part(structure: &Value) -> Option<TextPart> {
    let mut found: [Option<TextPart>; 2] = [None, None];
    walk(structure, "", 0, &mut found);
    let [plain, html] = found;
    plain.or(html)
}

fn walk(v: &Value, prefix: &str, depth: usize, found: &mut [Option<TextPart>; 2]) {
    let l = v.list();
    if depth > 8 || l.is_empty() {
        return;
    }
    if matches!(l[0], Value::List(_)) {
        // A multipart: its parts first, then its subtype.
        for (i, child) in l.iter().take_while(|c| matches!(c, Value::List(_))).take(24).enumerate() {
            let section = if prefix.is_empty() { format!("{}", i + 1) } else { format!("{prefix}.{}", i + 1) };
            walk(child, &section, depth + 1, found);
        }
        return;
    }
    if l.len() < 7 || l[0].lower() != "text" {
        return;
    }
    let html = match l[1].lower().as_str() {
        "plain" => false,
        "html" => true,
        _ => return,
    };
    // The disposition follows the line count and the MD5.
    if l.get(9).is_some_and(|d| d.list().first().is_some_and(|k| k.lower() == "attachment")) {
        return;
    }
    let charset = l[2].list().chunks(2).find_map(|p| match p {
        [k, v] if k.lower() == "charset" => Some(v.lower()),
        _ => None,
    });
    let slot = &mut found[usize::from(html)];
    if slot.is_none() {
        *slot = Some(TextPart {
            section: if prefix.is_empty() { "1".into() } else { prefix.into() },
            html,
            encoding: l[5].lower(),
            charset: charset.unwrap_or_default(),
        });
    }
}

/// A fetched part as plain text.
pub fn decode_part(part: &TextPart, bytes: &[u8]) -> String {
    let raw = match part.encoding.as_str() {
        "base64" => base64(bytes),
        "quoted-printable" => quoted_printable(bytes, false),
        _ => bytes.to_vec(),
    };
    let text = charset(&part.charset, &raw);
    if part.html {
        html_to_text(&text)
    } else {
        text
    }
}

/// Base64, skipping what isn't in its alphabet; a cut-off end is dropped.
pub fn base64(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for &c in bytes {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => {
                (acc, bits) = (0, 0);
                continue;
            }
            _ => continue,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    out
}

/// Quoted-printable; `word` for an encoded header word, where `_` is a space.
fn quoted_printable(bytes: &[u8], word: bool) -> Vec<u8> {
    let hex = |c: Option<&u8>| c.and_then(|&c| (c as char).to_digit(16));
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'=' => match (hex(bytes.get(i + 1)), hex(bytes.get(i + 2))) {
                (Some(a), Some(b)) => {
                    out.push((a * 16 + b) as u8);
                    i += 3;
                    continue;
                }
                // A soft line break.
                _ if bytes.get(i + 1) == Some(&b'\r') && bytes.get(i + 2) == Some(&b'\n') => {
                    i += 3;
                    continue;
                }
                _ if bytes.get(i + 1) == Some(&b'\n') => {
                    i += 2;
                    continue;
                }
                _ => out.push(b'='),
            },
            b'_' if word => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    out
}

/// KOI8-R from 0xC0 (small letters) and 0xE0 (capitals).
const KOI8: &str = "юабцдефгхийклмнопярстужвьызшэщчъЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЫЗШЭЩЧЪ";

/// Bytes in a named charset as text; an unknown one is read as UTF-8.
pub fn charset(name: &str, bytes: &[u8]) -> String {
    let name = name.to_ascii_lowercase();
    let single = |f: &dyn Fn(u8) -> char| bytes.iter().map(|&b| if b < 0x80 { b as char } else { f(b) }).collect();
    let cyrillic = |from: u32| char::from_u32(from).unwrap_or('\u{fffd}');
    match name.as_str() {
        "windows-1251" | "cp1251" => single(&|b| match b {
            0xC0..=0xFF => cyrillic(0x410 + u32::from(b - 0xC0)),
            0xA8 => 'Ё',
            0xB8 => 'ё',
            0xB9 => '№',
            0xA0 => ' ',
            0xAB => '«',
            0xBB => '»',
            0x96 => '–',
            0x97 => '—',
            0x85 => '…',
            0x93 => '“',
            0x94 => '”',
            0x88 => '€',
            _ => ' ',
        }),
        "koi8-r" | "koi8-u" | "koi8r" => {
            let table: Vec<char> = KOI8.chars().collect();
            single(&|b| match b {
                0xC0..=0xFF => table.get(usize::from(b - 0xC0)).copied().unwrap_or(' '),
                0xA3 => 'ё',
                0xB3 => 'Ё',
                _ => ' ',
            })
        }
        "cp866" | "ibm866" => single(&|b| match b {
            0x80..=0xAF => cyrillic(0x410 + u32::from(b - 0x80)),
            0xE0..=0xEF => cyrillic(0x440 + u32::from(b - 0xE0)),
            0xF0 => 'Ё',
            0xF1 => 'ё',
            _ => ' ',
        }),
        "iso-8859-5" => single(&|b| match b {
            0xB0..=0xEF => cyrillic(0x410 + u32::from(b - 0xB0)),
            0xA1 => 'Ё',
            0xF1 => 'ё',
            _ => ' ',
        }),
        // Mail that says Latin-1 is nearly always windows-1252.
        "iso-8859-1" | "windows-1252" | "latin1" => single(&|b| match b {
            0x80 => '€',
            0x96 => '–',
            0x97 => '—',
            0x92 => '’',
            0xA0..=0xFF => b as char,
            _ => ' ',
        }),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// A header's value with its encoded words (`=?utf-8?B?...?=`) read. Raw
/// bytes are taken as UTF-8.
pub fn header_words(value: &[u8]) -> String {
    let text = String::from_utf8_lossy(&value[..value.len().min(4096)]);
    let mut out = String::new();
    let mut rest: &str = &text;
    let mut after_word = false;
    while let Some(start) = rest.find("=?") {
        let Some((word, len)) = encoded_word(&rest[start..]) else {
            out.push_str(&rest[..start + 2]);
            rest = &rest[start + 2..];
            after_word = false;
            continue;
        };
        // Spaces between two encoded words are not part of the text.
        if !(after_word && rest[..start].chars().all(char::is_whitespace)) {
            out.push_str(&rest[..start]);
        }
        out.push_str(&word);
        rest = &rest[start + len..];
        after_word = true;
    }
    out.push_str(rest);
    out
}

/// `=?charset?B|Q?data?=` at the start of `s`: its text and length.
fn encoded_word(s: &str) -> Option<(String, usize)> {
    let mut parts = s.get(2..)?.splitn(3, '?');
    let set = parts.next()?;
    let kind = parts.next()?;
    let rest = parts.next()?;
    let end = rest.find("?=")?;
    let data = &rest.as_bytes()[..end];
    let bytes = match kind {
        "B" | "b" => base64(data),
        "Q" | "q" => quoted_printable(data, true),
        _ => return None,
    };
    let set_name = set.split('*').next().unwrap_or(set);
    Some((charset(set_name, &bytes), 2 + set.len() + 1 + kind.len() + 1 + end + 2))
}

/// Sender and subject out of fetched header lines.
pub fn from_and_subject(header: &[u8]) -> (String, String) {
    let mut lines: Vec<Vec<u8>> = Vec::new();
    for line in header.split(|&b| b == b'\n').take(200) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        match lines.last_mut() {
            // A folded line continues the one above.
            Some(last) if matches!(line.first(), Some(b' ' | b'\t')) => last.extend_from_slice(line),
            _ => lines.push(line.to_vec()),
        }
    }
    let value = |name: &str| {
        lines
            .iter()
            .find(|l| l.len() > name.len() && l[..name.len()].eq_ignore_ascii_case(name.as_bytes()))
            .map(|l| header_words(&l[name.len()..]).trim().to_string())
            .unwrap_or_default()
    };
    (sender_name(&value("from:")), value("subject:"))
}

/// The name a From line gives, else its domain's name ("Steampowered").
pub fn sender_name(from: &str) -> String {
    let (name, address) = match from.find('<') {
        Some(i) => (&from[..i], from[i + 1..].split('>').next().unwrap_or("")),
        None => ("", from),
    };
    let name = name.trim().trim_matches('"').trim();
    if !name.is_empty() {
        return name.to_string();
    }
    let domain = address.rsplit('@').next().unwrap_or("").trim();
    let mut labels: Vec<&str> = domain.split('.').filter(|l| !l.is_empty()).collect();
    labels.pop();
    // "example.co.uk".
    if labels.len() > 1 && labels.last().is_some_and(|l| l.len() <= 3) {
        labels.pop();
    }
    let label = labels.last().copied().unwrap_or(domain);
    let mut chars = label.chars();
    chars.next().map_or_else(|| "Mail".into(), |c| c.to_uppercase().chain(chars).collect())
}

/// HTML as the words a person would see. Tags go, styles and scripts go with
/// what is in them; nothing is followed or fetched.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut rest = html;
    // Inside <style>, <script>, <head>: its closing tag.
    let mut hidden: Option<String> = None;
    loop {
        let Some(open) = rest.find('<') else {
            if hidden.is_none() {
                entities(rest, &mut out);
            }
            break;
        };
        if hidden.is_none() {
            entities(&rest[..open], &mut out);
        }
        rest = &rest[open..];
        if let Some(body) = rest.strip_prefix("<!--") {
            let Some(end) = body.find("-->") else { break };
            rest = &body[end + 3..];
            continue;
        }
        let Some(close) = rest.find('>') else { break };
        let tag = &rest[1..close];
        rest = &rest[close + 1..];
        let end = tag.starts_with('/');
        let name: String = tag.trim_start_matches('/').chars().take_while(char::is_ascii_alphanumeric).take(10).collect::<String>().to_ascii_lowercase();
        if let Some(h) = &hidden {
            if end && name == *h {
                hidden = None;
            }
            continue;
        }
        match name.as_str() {
            "style" | "script" | "head" | "title" if !end && !tag.ends_with('/') => hidden = Some(name),
            "br" | "p" | "div" | "tr" | "li" | "table" | "h1" | "h2" | "h3" | "h4" | "center" => out.push('\n'),
            "td" | "th" => out.push(' '),
            // Spans and the like often split one code into digits.
            _ => {}
        }
    }
    out
}

fn entities(text: &str, out: &mut String) {
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let Some(semi) = rest.as_bytes().iter().take(12).position(|&b| b == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let name = &rest[1..semi];
        let c = match name {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" | "ensp" | "emsp" | "thinsp" => Some(' '),
            "mdash" => Some('—'),
            "ndash" => Some('–'),
            "zwnj" | "zwj" => Some('\u{200c}'),
            _ => name
                .strip_prefix('#')
                .and_then(|n| match n.strip_prefix(['x', 'X']) {
                    Some(h) => u32::from_str_radix(h, 16).ok(),
                    None => n.parse().ok(),
                })
                .and_then(char::from_u32),
        };
        out.push(c.unwrap_or(' '));
        rest = &rest[semi + 1..];
    }
    out.push_str(rest);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom(s: &str) -> Value {
        Value::Atom(s.into())
    }

    #[test]
    fn reads_an_answer_with_a_literal() {
        let line = b"* 3 FETCH (UID 9 BODY[HEADER.FIELDS (FROM SUBJECT)] {4}\r\na)b\" FLAGS (\\Seen) X NIL Y \"q\\\"\")\r\n";
        let v = parse_values(line).unwrap();
        assert_eq!(&v[..3], [atom("*"), atom("3"), atom("FETCH")]);
        let f = v[3].list();
        assert_eq!(item(f, "UID"), Some(&atom("9")));
        assert_eq!(item(f, "BODY[HEADER").map(Value::bytes), Some(&b"a)b\""[..]));
        assert_eq!(item(f, "X"), Some(&Value::Nil));
        assert_eq!(item(f, "Y").map(Value::bytes), Some(&b"q\""[..]));
    }

    #[test]
    fn broken_answers_are_refused_without_panic() {
        for bad in [&b"("[..], b")", b"\"abc", b"{9999999999}\r\nx", b"{3}x", b"{18446744073709551615}\r\n", b"\"\\"] {
            assert_eq!(parse_values(bad), None, "{bad:?}");
        }
        assert_eq!(parse_values(&vec![b'('; 100_000]), None);
        assert_eq!(parse_values("x ".repeat(100_000).as_bytes()), None, "too many items");
        for junk in [&b"[[[["[..], b"]]]]", b"\0\xff\xfe", b"* OK"] {
            let _ = parse_values(junk);
        }
    }

    fn structure(s: &str) -> Value {
        parse_values(s.as_bytes()).unwrap().remove(0)
    }

    #[test]
    fn picks_the_plain_part_else_html() {
        let one = structure("(\"TEXT\" \"PLAIN\" (\"CHARSET\" \"UTF-8\") NIL NIL \"7BIT\" 12 1)");
        assert_eq!(text_part(&one), Some(TextPart { section: "1".into(), html: false, encoding: "7bit".into(), charset: "utf-8".into() }));
        let alt = structure(
            "(((\"TEXT\" \"HTML\" (\"CHARSET\" \"KOI8-R\") NIL NIL \"BASE64\" 9 1)(\"TEXT\" \"PLAIN\" NIL NIL NIL \"QUOTED-PRINTABLE\" 9 1) \"ALTERNATIVE\")\
             (\"APPLICATION\" \"PDF\" NIL NIL NIL \"BASE64\" 999) \"MIXED\")",
        );
        assert_eq!(text_part(&alt).map(|p| (p.section, p.html)), Some(("1.2".into(), false)));
        let attached = structure(
            "((\"TEXT\" \"HTML\" NIL NIL NIL \"7BIT\" 9 1)(\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 9 1 NIL (\"ATTACHMENT\" NIL)) \"MIXED\")",
        );
        assert_eq!(text_part(&attached).map(|p| (p.section, p.html)), Some(("1".into(), true)));
        assert_eq!(text_part(&structure("(\"IMAGE\" \"PNG\" NIL NIL NIL \"BASE64\" 9)")), None);
        assert_eq!(text_part(&Value::Nil), None);
    }

    fn part(encoding: &str, set: &str, html: bool) -> TextPart {
        TextPart { section: "1".into(), html, encoding: encoding.into(), charset: set.into() }
    }

    #[test]
    fn decodes_encodings_and_cyrillic() {
        // "Код 4821" in three charsets.
        assert_eq!(decode_part(&part("base64", "utf-8", false), b"0JrQvtC0IDQ4MjE="), "Код 4821");
        assert_eq!(decode_part(&part("quoted-printable", "windows-1251", false), b"=CA=EE=E4 48=\r\n21"), "Код 4821");
        assert_eq!(decode_part(&part("8bit", "koi8-r", false), b"\xeb\xcf\xc4 4821"), "Код 4821");
        assert_eq!(charset("cp866", b"\x8a\xae\xa4"), "Код");
        assert_eq!(charset("iso-8859-5", b"\xba\xde\xd4"), "Код");
        // Broken input only gives odd text.
        assert_eq!(base64(b"!!!!=="), b"");
        assert_eq!(quoted_printable(b"a=Z=", false), b"a=Z=");
    }

    #[test]
    fn headers_and_senders() {
        let head = b"From: =?utf-8?B?0JHQsNC90Lo=?= <no-reply@example.com>\r\nSubject: =?utf-8?Q?Your_code?=\r\n =?utf-8?Q?_482913?=\r\n\r\n";
        assert_eq!(from_and_subject(head), ("Банк".into(), "Your code 482913".into()));
        assert_eq!(sender_name("\"Steam Support\" <noreply@steampowered.com>"), "Steam Support");
        assert_eq!(sender_name("noreply@mail.example.co.uk"), "Example");
        assert_eq!(sender_name(""), "Mail");
        assert_eq!(header_words(b"=?bad =?x?y?z?= ok"), "=?bad =?x?y?z?= ok");
    }

    #[test]
    fn html_becomes_text() {
        let html = "<html><head><style>.a{width:123456px}</style></head><body><!-- 999999 -->\
                    <p>Your code&nbsp;is</p><div><span>482</span><span>913</span></div><img src=\"http://example.com/x\"><a href='http://example.com/111111'>here</a></body>";
        let text = decode_part(&part("7bit", "utf-8", true), html.as_bytes());
        assert!(text.contains("Your code is") && text.contains("482913") && text.contains("here"), "{text:?}");
        assert!(!text.contains("123456") && !text.contains("999999") && !text.contains("111111"), "{text:?}");
        assert_eq!(html_to_text("a<b"), "a");
        assert_eq!(html_to_text("&#x41;&#66;&bogus;&"), "AB &");
    }

    #[test]
    fn codes_are_held_five_minutes() {
        let mut c = Codes::default();
        let id = c.add("Example", "482913".into(), 10.0).unwrap();
        assert_eq!(c.add("Phone", "482913".into(), 11.0), None, "the same code once");
        assert_eq!(c.get(id).map(CodeEntry::code), Some("482913"));
        assert!(!format!("{c:?}").contains("482913"), "never printed");
        assert_eq!(c.next_expiry(), Some(10.0 + KEEP_S));
        assert!(!c.prune(309.0));
        assert!(c.prune(310.0) && c.is_empty());
        for i in 0..5 {
            c.add("x", format!("{i}{i}{i}{i}"), 0.0);
        }
        assert_eq!(c.len(), MAX_CODES);
    }
}
