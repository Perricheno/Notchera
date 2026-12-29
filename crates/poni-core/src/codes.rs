//! Finds a one-time code (sign-in, verification, confirmation) in a message:
//! a mail or another app's notification. Pure, English and Russian wording.
//!
//! It would rather miss a code than take something else for one, so a number
//! counts only with wording about codes near it, and never when it reads as
//! an order or tracking number, a price, a date, a time, a year, a phone
//! number or the tail of a card.

/// The longest text looked through (characters).
const MAX_TEXT: usize = 20_000;
/// How far (characters) after the wording its code may stand, and before it.
const AFTER: usize = 90;
const BEFORE: usize = 45;

/// Wording that says a code is meant. Matched at the start of a word.
const WORDS: &[&str] = &[
    "code", "otp", "passcode", "one-time", "one time", "verification", "verify", "2fa", "pin", "authentication",
    "steam guard", "код", "пароль для входа", "одноразовый пароль", "пароль для подтверждения", "пароль подтверждения",
    "подтверждения", "проверочн", "одноразовый код",
];

/// "... code" that is something else.
const NOT_A_CODE_BEFORE: &[&str] = &[
    "promo", "discount", "coupon", "gift", "referral", "invite", "zip", "post", "postal", "error", "qr", "bar", "country",
    "area", "dress", "source", "tax", "swift", "sort", "status",
];
const NOT_A_CODE_AFTER: &[&str] = &["ошибки", "города", "страны", "товара", "региона", "подразделения", "скидк"];

/// A number right after one of these (or "... number", "... №") is not a code.
const NOT_CODES: &[&str] = &[
    "order", "invoice", "tracking", "track", "shipment", "parcel", "ticket", "booking", "reference", "ref", "account",
    "phone", "call", "tel", "card", "ending", "total", "amount", "price", "balance", "sum", "customer", "case", "promo",
    "заказ", "заказа", "заказу", "номер", "трек", "посылка", "посылки", "отправление", "отправления", "счет", "счёт",
    "карта", "карты", "карте", "карту", "сумма", "сумму", "баланс", "итого", "договор", "договора", "телефон", "тел",
    "звоните", "заявка", "заявки", "обращение", "обращения", "промокод", "артикул", "чек",
];

/// Currency words and units after a number.
const UNITS: &[&str] = &[
    "usd", "eur", "rub", "kzt", "gbp", "uah", "byn", "руб", "рублей", "рубля", "тг", "тенге", "грн", "dollars", "euros",
    "points", "баллов", "бонусов", "km", "км", "mb", "gb", "мб", "гб",
];

const MONTHS: &[&str] = &[
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec", "january", "february", "march",
    "april", "june", "july", "august", "september", "october", "november", "december", "января", "февраля", "марта",
    "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря",
];

/// Steam Guard's letters and digits: no vowels, so never a word.
const STEAM: &str = "23456789BCDFGHJKMNPQRTVWXY";

/// The one-time code in a message, without its spaces or dashes.
pub fn find_code(sender: &str, subject: &str, text: &str) -> Option<String> {
    let steam = [sender, subject].iter().any(|s| s.to_lowercase().contains("steam"));
    let subject = Page::new(subject);
    let body = Page::new(text);
    let worded = !subject.words.is_empty() || !body.words.is_empty();
    if !worded {
        return None;
    }
    // (how good: lower is better, the code)
    let mut best: Option<(usize, String)> = None;
    for (page, penalty) in [(&body, 0), (&subject, 1)] {
        for c in page.candidates(steam) {
            let Some(score) = page.score(&c) else { continue };
            let score = score * 2 + penalty;
            if best.as_ref().is_none_or(|b| score < b.0) {
                best = Some((score, c.code));
            }
        }
    }
    best.map(|b| b.1)
}

/// Whether `name` (a sender, a notification's title) spells the code out, so
/// that showing it would show the code too.
pub fn reveals(name: &str, code: &str) -> bool {
    let bare = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_uppercase).collect::<String>();
    bare(name).contains(&bare(code))
}

/// The code as the card shows it: digits in two groups from six up.
pub fn grouped(code: &str) -> String {
    let n = code.chars().count();
    if n < 6 || !code.chars().all(|c| c.is_ascii_digit()) {
        return code.to_string();
    }
    let head = n / 2;
    format!("{} {}", &code[..head], &code[head..])
}

struct Candidate {
    code: String,
    start: usize,
    end: usize,
}

struct Page {
    chars: Vec<char>,
    lower: Vec<char>,
    /// Where code wording starts and ends.
    words: Vec<(usize, usize)>,
    /// Where wording about another kind of code ends ("zip code").
    others: Vec<usize>,
}

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Page {
    fn new(text: &str) -> Self {
        let chars: Vec<char> = text
            .chars()
            .take(MAX_TEXT)
            // Invisible characters some senders put between digits.
            .filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{2064}' | '\u{feff}' | '\u{ad}' | '\u{34f}'))
            .map(|c| match c {
                '\n' => '\n',
                '\u{2010}'..='\u{2012}' => '-',
                c if c.is_whitespace() || c.is_control() => ' ',
                c => c,
            })
            .collect();
        let lower: Vec<char> = chars.iter().map(|&c| lower(c)).collect();
        let mut words = Vec::new();
        let mut others = Vec::new();
        for w in WORDS {
            let w: Vec<char> = w.chars().collect();
            for i in 0..lower.len().saturating_sub(w.len() - 1) {
                if lower[i..i + w.len()] != w[..] || (i > 0 && lower[i - 1].is_alphanumeric()) {
                    continue;
                }
                let end = i + w.len();
                // English words end here (bar a plural); Russian ones decline.
                if w[0].is_ascii() {
                    let after = &lower[end..lower.len().min(end + 2)];
                    let plural = after.first() == Some(&'s') && !after.get(1).is_some_and(|c| c.is_alphanumeric());
                    if !plural && after.first().is_some_and(|c| c.is_alphanumeric()) {
                        continue;
                    }
                }
                let prev = word_before(&lower, i);
                let next = word_after(&lower, end);
                if (w.first() == Some(&'c') && NOT_A_CODE_BEFORE.contains(&prev.as_str()))
                    || NOT_A_CODE_AFTER.iter().any(|n| next.starts_with(n))
                {
                    others.push(end);
                    continue;
                }
                words.push((i, end));
            }
        }
        Self { chars, lower, words, others }
    }

    /// Runs that have a code's shape and aren't plainly something else.
    fn candidates(&self, steam: bool) -> Vec<Candidate> {
        let c = &self.chars;
        let mut out = Vec::new();
        let mut i = 0;
        while i < c.len() {
            // A whole chunk between spaces: a link or an address holds no code.
            if c[i].is_whitespace() {
                i += 1;
                continue;
            }
            let chunk_end = (i..c.len()).find(|&j| c[j].is_whitespace()).unwrap_or(c.len());
            let chunk: String = c[i..chunk_end].iter().collect();
            if chunk.contains("://") || chunk.contains('@') || chunk.contains('/') || chunk.starts_with("www.") {
                i = chunk_end;
                continue;
            }
            let mut j = i;
            while j < chunk_end {
                if !c[j].is_alphanumeric() {
                    j += 1;
                    continue;
                }
                let end = (j..chunk_end).find(|&k| !c[k].is_alphanumeric()).unwrap_or(chunk_end);
                if let Some((code, start, stop)) = self.shaped(j, end, steam) {
                    if !self.something_else(&code, start, stop) {
                        out.push(Candidate { code, start, end: stop });
                    }
                    j = stop;
                } else {
                    j = end;
                }
            }
            i = chunk_end.max(i + 1);
        }
        out
    }

    /// The code the run `start..end` (letters and digits) begins, if any.
    fn shaped(&self, start: usize, end: usize, steam: bool) -> Option<(String, usize, usize)> {
        let c = &self.chars;
        let run: String = c[start..end].iter().collect();
        let n = end - start;
        let digits = run.chars().all(|d| d.is_ascii_digit());
        if digits {
            // "482 913" or "482-913".
            if (n == 3 || n == 4) && c.get(end).is_some_and(|&s| s == ' ' || s == '-') {
                let from = end + 1;
                let to = (from..c.len()).find(|&k| !c[k].is_alphanumeric()).unwrap_or(c.len());
                if to - from == n && c[from..to].iter().all(|d| d.is_ascii_digit()) {
                    return Some((format!("{run}{}", c[from..to].iter().collect::<String>()), start, to));
                }
            }
            return (4..=8).contains(&n).then_some((run, start, end));
        }
        // Letters and digits, in capitals.
        let shape = (5..=8).contains(&n)
            && run.chars().all(|d| d.is_ascii_uppercase() || d.is_ascii_digit())
            && run.chars().any(|d| d.is_ascii_digit())
            && run.chars().any(|d| d.is_ascii_uppercase());
        let steam_code = steam && n == 5 && run.chars().all(|d| STEAM.contains(d));
        (shape || steam_code).then_some((run, start, end))
    }

    /// Whether what surrounds a number says it is not a code.
    fn something_else(&self, code: &str, start: usize, end: usize) -> bool {
        let c = &self.chars;
        let at = |i: isize| usize::try_from(i).ok().and_then(|i| c.get(i)).copied().unwrap_or(' ');
        let (s, e) = (start as isize, end as isize);
        let (p1, p2) = (at(s - 1), at(s - 2));
        let (n1, n2) = (at(e), at(e + 1));
        // Money, phone numbers, masked cards, order signs.
        if matches!(p1, '$' | '€' | '£' | '₽' | '₸' | '+' | '#' | '№' | '*' | '•' | '·' | '_' | '=' | '&' | '?')
            || matches!(n1, '$' | '€' | '£' | '₽' | '₸' | '%' | '*' | '_' | '=')
            || (p1 == ' ' && matches!(p2, '$' | '€' | '£' | '₽' | '₸' | '+' | '#' | '№' | '*'))
            || (n1 == ' ' && matches!(n2, '$' | '€' | '£' | '₽' | '₸' | '%'))
        {
            return true;
        }
        // Part of a longer number, a date, a time or a decimal.
        let joint = |x: char| matches!(x, '.' | ',' | ':' | '-' | '(' | ')');
        if (joint(p1) && p2.is_ascii_digit()) || (joint(n1) && n2.is_ascii_digit()) {
            return true;
        }
        // "8 (495)" is a phone number; "482913 (expires soon)" is not.
        if (p1 == ' ' && (p2.is_ascii_digit() || p2 == ')')) || (n1 == ' ' && (n2.is_ascii_digit() || (n2 == '(' && at(e + 2).is_ascii_digit()))) {
            return true;
        }
        // "G-482913" is Google's; other letters glued on by a dash are a reference.
        if p1 == '-' && p2.is_alphanumeric() && !(p2 == 'G' && !at(s - 3).is_alphanumeric()) {
            return true;
        }
        if n1 == '-' && n2.is_alphanumeric() {
            return true;
        }
        // "Zip code 100200", "код ошибки: 5012".
        if self.others.iter().any(|&o| start >= o && start - o <= 14) {
            return true;
        }
        let prev = word_before(&self.lower, start);
        let next = word_after(&self.lower, end);
        if NOT_CODES.contains(&prev.as_str()) || UNITS.contains(&next.as_str()) || next == "р" {
            return true;
        }
        // "order number 12345", "номер заказа 12345".
        if matches!(prev.as_str(), "number" | "no" | "id" | "num" | "in") {
            let before = word_before(&self.lower, self.word_start_before(start));
            if NOT_CODES.contains(&before.as_str()) {
                return true;
            }
        }
        if code.len() <= 4 && (MONTHS.contains(&prev.as_str()) || MONTHS.contains(&next.as_str())) {
            return true;
        }
        false
    }

    fn word_start_before(&self, at: usize) -> usize {
        let l = &self.lower;
        let mut i = at;
        while i > 0 && !l[i - 1].is_alphabetic() {
            i -= 1;
        }
        while i > 0 && l[i - 1].is_alphabetic() {
            i -= 1;
        }
        i
    }

    /// How far a candidate stands from the wording (None: too far to be its
    /// code). In the subject's page or the body's.
    fn score(&self, c: &Candidate) -> Option<usize> {
        let year = c.code.len() == 4 && c.code.parse::<u32>().is_ok_and(|y| (1900..=2099).contains(&y));
        let mut best: Option<usize> = None;
        for &(from, to) in &self.words {
            let d = if c.start >= to {
                let d = c.start - to;
                (d <= AFTER).then_some(d)
            } else if from >= c.end {
                let d = from - c.end;
                // Behind its code the wording is further off in meaning.
                (d <= BEFORE).then_some(d + 10)
            } else {
                None
            };
            let Some(d) = d else { continue };
            // A year counts only tied to the wording: "code: 2024",
            // "2024 is your code".
            if year && !self.tied(c, from, to) {
                continue;
            }
            best = Some(best.map_or(d, |b| b.min(d)));
        }
        // Alone on its line, in a message that talks of codes elsewhere (a
        // big code in the middle of a mail).
        if best.is_none() && !year && self.alone(c) {
            best = Some(AFTER + 20);
        }
        best
    }

    fn tied(&self, c: &Candidate, from: usize, to: usize) -> bool {
        let between: String = if c.start >= to {
            self.lower[to..c.start].iter().collect()
        } else {
            self.lower[c.end..from].iter().collect()
        };
        between
            .split(|ch: char| !ch.is_alphabetic())
            .all(|w| matches!(w, "" | "is" | "your" | "the" | "ваш" | "это" | "для" | "входа" | "подтверждения"))
            && between.chars().count() <= 30
            // Not across a sentence's end.
            && !between.contains('.')
    }

    fn alone(&self, c: &Candidate) -> bool {
        let blank = |x: &char| *x == ' ' || *x == '.';
        let before = self.chars[..c.start].iter().rev().find(|x| !blank(x));
        let after = self.chars[c.end..].iter().find(|x| !blank(x));
        before.is_none_or(|&x| x == '\n') && after.is_none_or(|&x| x == '\n')
    }
}

/// The word just before `at`, past spaces and punctuation on the same line.
fn word_before(lower: &[char], at: usize) -> String {
    let mut i = at;
    while i > 0 && !lower[i - 1].is_alphabetic() {
        if lower[i - 1] == '\n' || lower[i - 1].is_ascii_digit() || at - i > 6 {
            return String::new();
        }
        i -= 1;
    }
    let end = i;
    while i > 0 && lower[i - 1].is_alphabetic() {
        i -= 1;
    }
    lower[i..end].iter().collect()
}

fn word_after(lower: &[char], at: usize) -> String {
    let mut i = at;
    while i < lower.len() && !lower[i].is_alphabetic() {
        if lower[i] == '\n' || lower[i].is_ascii_digit() || i - at > 3 {
            return String::new();
        }
        i += 1;
    }
    lower[i..].iter().take_while(|c| c.is_alphabetic()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(text: &str) -> Option<String> {
        find_code("Example", "", text)
    }

    #[test]
    fn english_wordings() {
        for (text, code) in [
            ("Your verification code is 482913.", "482913"),
            ("482913 is your Example verification code. Don't share it.", "482913"),
            ("Use code 4821 to sign in", "4821"),
            ("Your OTP: 90817263", "90817263"),
            ("G-482913 is your Google verification code.", "482913"),
            ("Your one-time passcode\n\n  731 902  \n\nIt expires in 10 minutes.", "731902"),
            ("Security code: 731-902", "731902"),
            ("Enter the following code to continue:\n\n55012\n", "55012"),
            ("Your login code: 12345", "12345"),
            ("Your PIN is 7788", "7788"),
            ("Your code is 2024.", "2024"),
            ("Code: 1987", "1987"),
            ("Verification code: AB12CD", "AB12CD"),
            ("Your code is 4821 9375", "48219375"),
        ] {
            assert_eq!(body(text).as_deref(), Some(code), "{text}");
        }
    }

    #[test]
    fn russian_wordings() {
        for (text, code) in [
            ("Ваш код: 4821", "4821"),
            ("Код подтверждения: 482 913. Никому его не сообщайте.", "482913"),
            ("482913 — ваш код для входа", "482913"),
            ("Пароль для входа: 736451", "736451"),
            ("Никому не говорите код 90817. Вход в приложение", "90817"),
            ("Для подтверждения введите 551200", "551200"),
            ("Ваш одноразовый пароль 112233", "112233"),
            ("Проверочный код\n\n774411", "774411"),
        ] {
            assert_eq!(body(text).as_deref(), Some(code), "{text}");
        }
    }

    #[test]
    fn steam_guard() {
        let mail = "Dear sample_user,\n\nHere is the Steam Guard code you need to login:\n\nR7K2M\n\nThe Steam Team";
        assert_eq!(find_code("Steam Support", "Your Steam account: Access from new computer", mail).as_deref(), Some("R7K2M"));
        let letters = "Your Steam Guard code is\nVKMNQ\n";
        assert_eq!(find_code("Steam", "", letters).as_deref(), Some("VKMNQ"));
        assert_eq!(find_code("Example", "", "Your code is below\nHELLO\n"), None);
    }

    #[test]
    fn subject_and_body_together() {
        assert_eq!(find_code("Ex", "482913 is your sign-in code", "Hello!").as_deref(), Some("482913"));
        assert_eq!(find_code("Ex", "Your sign-in code", "Hi,\n\nType this to go on:\n\n604 118\n\nBye").as_deref(), Some("604118"));
        let far = "Your verification is nearly done. Please read the whole of this message carefully before you go on, it matters a lot.\n\n  928374\n";
        assert_eq!(body(far).as_deref(), Some("928374"), "alone on its line");
    }

    #[test]
    fn never_other_numbers() {
        for text in [
            // no code wording at all
            "See you at 1830, bring 4 chairs. 482913",
            // orders, tracking, invoices
            "Your order #482913 has shipped. Use the code at the door.",
            "Order number 4829137 is confirmed. Verify your address.",
            "Track your parcel: tracking number 12345678. Verification pending.",
            "Tracking RR123456789KZ, verify delivery",
            "Ваш заказ 482913 передан в доставку. Код не требуется.",
            "Номер заказа: 4829137. Подтверждения не требуется.",
            "Трек 80012345 — подтвердите получение кодом из приложения",
            // prices
            "Verify your payment of $4829 today",
            "Verification fee: 4829 USD",
            "Подтверждение: списано 12 500 ₸ с карты *4821",
            "Код не нужен: оплата 4500 руб.",
            "Total 1499.00, verify your receipt",
            // dates, times, years
            "Verify your account before 12.05.2026.",
            "Your code expires on 2026-12-29.",
            "Verification window: 10:00-11:00, May 2026",
            "Copyright 2026. Verification emails are automatic.",
            "Код действует до 31 декабря 2026 года",
            // phones
            "Verification problems? Call +7 701 555 0142.",
            "Код не пришел? Телефон 8 (800) 555-35-35",
            "For a code, call 8-800-555-35-35",
            "Verify by phone: 555-0142",
            // other codes
            "Use promo code SAVE20 for 1000 off",
            "Your discount code: 48291",
            "Промокод 7788 даёт скидку. Код товара: 123456",
            "Zip code 100200, verify your address",
            "Error code 5012 during verification",
            "Card ending in 4821 needs verification",
            // links and addresses
            "Verify here: https://example.com/code/482913",
            "Your code is in the app, write to help482913@example.com",
            // too long or too short
            "Your code: 123456789012",
            "Your code: 123",
        ] {
            assert_eq!(body(text), None, "{text}");
        }
    }

    #[test]
    fn the_code_beats_other_numbers_beside_it() {
        let text = "Order 778899: your pickup verification code is 4417. Total 2500 ₸, 29.12.2026.";
        assert_eq!(body(text).as_deref(), Some("4417"));
        let ru = "Код 3391. Оплата 1500 ₽ в EXAMPLE, карта *9911";
        assert_eq!(body(ru).as_deref(), Some("3391"));
    }

    #[test]
    fn hostile_input_is_only_text() {
        for text in ["", "code", "code ", "код:", "\0\0\0", "code\u{202e}\u{200b}", "code 4", "9999999999999999"] {
            let _ = body(text);
        }
        assert_eq!(body(&"code ".repeat(100_000)), None);
        assert_eq!(body("Your code: 48\u{200b}29\u{ad}13").as_deref(), Some("482913"));
    }

    #[test]
    fn grouping() {
        assert_eq!(grouped("482913"), "482 913");
        assert_eq!(grouped("48291375"), "4829 1375");
        assert_eq!(grouped("4829137"), "482 9137");
        assert_eq!(grouped("4829"), "4829");
        assert_eq!(grouped("R7K2MX"), "R7K2MX");
    }
}

#[cfg(test)]
mod shown_tests {
    use super::*;

    #[test]
    fn a_bracket_after_the_code_is_only_a_phone_number_before_digits() {
        assert_eq!(find_code("Acme", "Sign in", "Your verification code is 482913 (expires in 5 minutes)").as_deref(), Some("482913"));
        assert_eq!(find_code("Acme", "Code", "Your code: call 8 (495) 123-45-67"), None);
    }

    #[test]
    fn a_name_that_holds_the_code_says_so() {
        assert!(reveals("Your code is 482913", "482913"));
        assert!(reveals("482 913 is your code", "482913"));
        assert!(reveals("G-482-913", "482913"));
        assert!(reveals("steam r7k2m", "R7K2M"));
        assert!(!reveals("Bank 24", "482913"));
    }
}
