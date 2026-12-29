//! What the same tokens would cost through the providers' own APIs: the list
//! prices, in one dated table. It is an estimate next to the plan the person
//! pays for, never a bill. A model that isn't here has no price: its tokens
//! count, and the tab says the estimate is partial.
//!
//! Read on [`AS_OF`] from the providers' own pages:
//! - Anthropic: <https://platform.claude.com/docs/en/about-claude/pricing>
//! - OpenAI: <https://developers.openai.com/api/docs/pricing> (standard tier;
//!   cache writes at the 30-minute price, as Codex's logs don't say which)

/// When the table was read.
pub const AS_OF: &str = "2026-12-29";

/// One answer's tokens, each kind apart (none is part of another).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Tokens {
    /// New input, neither read from the cache nor written to it.
    pub input: u64,
    /// Written to the cache for a short time (5 minutes, OpenAI's 30).
    pub write: u64,
    /// Written to the cache for an hour.
    pub write_1h: u64,
    pub read: u64,
    pub output: u64,
}

impl Tokens {
    /// Everything but what was read back from the cache.
    pub fn fresh(&self) -> u64 {
        self.input + self.write + self.write_1h + self.output
    }

    pub fn total(&self) -> u64 {
        self.fresh() + self.read
    }

    /// The whole prompt, which the long-context prices go by.
    fn prompt(&self) -> u64 {
        self.input + self.write + self.write_1h + self.read
    }
}

/// How an answer was asked for, where that changes its price.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct How {
    /// Claude's fast mode.
    pub fast: bool,
    /// Kept to servers in the US.
    pub us: bool,
}

/// Dollars per million tokens.
#[derive(Clone, Copy)]
struct Rate {
    input: f64,
    write: f64,
    write_1h: f64,
    read: f64,
    output: f64,
}

struct Price {
    model: &'static str,
    rate: Rate,
    /// Past this many prompt tokens the whole request costs this.
    long: Option<(u64, Rate)>,
    /// Fast mode has a price: twice the usual, the cache's included.
    fast: bool,
    /// US-only answers cost a tenth more.
    us: bool,
}

const fn rate(input: f64, write: f64, write_1h: f64, read: f64, output: f64) -> Rate {
    Rate { input, write, write_1h, read, output }
}

const fn claude(model: &'static str, r: Rate) -> Price {
    Price { model, rate: r, long: None, fast: false, us: false }
}

/// Claude 4.6 and later.
const fn newer(model: &'static str, r: Rate) -> Price {
    Price { model, rate: r, long: None, fast: false, us: true }
}

const fn fast(model: &'static str, r: Rate) -> Price {
    Price { model, rate: r, long: None, fast: true, us: true }
}

/// OpenAI's: input, cache write, cached input, output, and the same past
/// 272,000 input tokens.
const fn openai(model: &'static str, s: [f64; 4], l: [f64; 4]) -> Price {
    Price { model, rate: rate(s[0], s[1], s[1], s[2], s[3]), long: Some((272_000, rate(l[0], l[1], l[1], l[2], l[3]))), fast: false, us: false }
}

/// OpenAI's with one price whatever the length, and none listed for cache
/// writes (they cost what input does).
const fn openai_flat(model: &'static str, input: f64, read: f64, output: f64) -> Price {
    Price { model, rate: rate(input, input, input, read, output), long: None, fast: false, us: false }
}

const TABLE: &[Price] = &[
    // Anthropic: input, 5-minute write, 1-hour write, cache read, output.
    fast("claude-fable-5-2", rate(8.0, 10.0, 16.0, 0.20, 40.0)),
    fast("claude-mythos-5-2", rate(8.0, 10.0, 16.0, 0.20, 40.0)),
    newer("claude-fable-5-1", rate(10.0, 12.5, 20.0, 0.25, 50.0)),
    newer("claude-mythos-5-1", rate(10.0, 12.5, 20.0, 0.25, 50.0)),
    newer("claude-fable-5", rate(10.0, 12.5, 20.0, 1.0, 50.0)),
    newer("claude-mythos-5", rate(10.0, 12.5, 20.0, 1.0, 50.0)),
    fast("claude-opus-5-6", rate(4.0, 5.0, 8.0, 0.20, 20.0)),
    fast("claude-opus-5-5", rate(4.0, 5.0, 8.0, 0.20, 20.0)),
    fast("claude-opus-5", rate(5.0, 6.25, 10.0, 0.50, 25.0)),
    newer("claude-opus-4-8", rate(5.0, 6.25, 10.0, 0.50, 25.0)),
    newer("claude-opus-4-7", rate(5.0, 6.25, 10.0, 0.50, 25.0)),
    newer("claude-opus-4-6", rate(5.0, 6.25, 10.0, 0.50, 25.0)),
    claude("claude-opus-4-5", rate(5.0, 6.25, 10.0, 0.50, 25.0)),
    claude("claude-opus-4-1", rate(15.0, 18.75, 30.0, 1.50, 75.0)),
    claude("claude-opus-4", rate(15.0, 18.75, 30.0, 1.50, 75.0)),
    newer("claude-sonnet-5-6", rate(2.0, 2.5, 4.0, 0.10, 10.0)),
    newer("claude-sonnet-5-5", rate(2.0, 2.5, 4.0, 0.10, 10.0)),
    newer("claude-sonnet-5", rate(2.0, 2.5, 4.0, 0.20, 10.0)),
    newer("claude-sonnet-4-6", rate(3.0, 3.75, 6.0, 0.30, 15.0)),
    claude("claude-sonnet-4-5", rate(3.0, 3.75, 6.0, 0.30, 15.0)),
    claude("claude-sonnet-4", rate(3.0, 3.75, 6.0, 0.30, 15.0)),
    Price { model: "claude-haiku-5-5", rate: rate(0.10, 0.125, 0.20, 0.01, 0.50), long: Some((100_000, rate(0.50, 0.625, 1.0, 0.05, 2.50))), fast: false, us: true },
    claude("claude-haiku-4-5", rate(1.0, 1.25, 2.0, 0.10, 5.0)),
    // OpenAI: input, 30-minute write, cached input, output; then the same past 272K.
    openai("gpt-6.3-astra", [8.0, 10.0, 0.40, 40.0], [16.0, 20.0, 0.80, 60.0]),
    openai("gpt-6.2-astra", [8.0, 10.0, 0.40, 40.0], [16.0, 20.0, 0.80, 60.0]),
    openai("gpt-6-astra", [10.0, 12.5, 1.0, 50.0], [20.0, 25.0, 2.0, 75.0]),
    openai("gpt-6.2-sol", [2.0, 2.5, 0.10, 10.0], [4.0, 5.0, 0.20, 15.0]),
    openai("gpt-6.1-sol", [2.0, 2.5, 0.10, 10.0], [4.0, 5.0, 0.20, 15.0]),
    openai("gpt-6-sol", [2.0, 2.5, 0.20, 10.0], [4.0, 5.0, 0.40, 15.0]),
    openai("gpt-6.1-terra", [1.0, 1.25, 0.05, 5.0], [2.0, 2.5, 0.10, 7.5]),
    openai("gpt-6-luna", [0.10, 0.125, 0.01, 0.50], [0.20, 0.25, 0.02, 0.75]),
    openai("gpt-5.6-sol", [5.0, 6.25, 0.50, 30.0], [10.0, 12.5, 1.0, 45.0]),
    openai("gpt-5.6-terra", [2.0, 2.5, 0.20, 12.0], [4.0, 5.0, 0.40, 18.0]),
    openai("gpt-5.6-luna", [0.20, 0.25, 0.02, 1.20], [0.40, 0.50, 0.04, 1.80]),
    openai("gpt-5.5", [5.0, 5.0, 0.50, 30.0], [10.0, 10.0, 1.0, 45.0]),
    openai("gpt-5.4", [2.5, 2.5, 0.25, 15.0], [5.0, 5.0, 0.50, 22.5]),
    openai_flat("gpt-5.4-mini", 0.75, 0.075, 4.50),
    openai_flat("gpt-5.4-nano", 0.20, 0.02, 1.25),
    openai_flat("gpt-5.3-codex", 1.75, 0.175, 14.0),
    openai_flat("gpt-5.2", 1.75, 0.175, 14.0),
    openai_flat("gpt-5.1", 1.25, 0.125, 10.0),
];

/// The model's name without what doesn't change its price: a date at the
/// end ("-20250929", "-2025-09-29") and Claude Code's "[1m]".
pub fn plain(model: &str) -> &str {
    let m = model.trim();
    let m = m.split_once('[').map_or(m, |(a, _)| a);
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if let Some((a, d)) = m.rsplit_once('-') {
        if d.len() == 8 && digits(d) {
            return a;
        }
    }
    let n = m.len();
    if n > 11 && m.is_char_boundary(n - 11) {
        let (a, d) = m.split_at(n - 11);
        let b = d.as_bytes();
        if b[0] == b'-' && b[5] == b'-' && b[8] == b'-' && digits(&d[1..5]) && digits(&d[6..8]) && digits(&d[9..]) {
            return a;
        }
    }
    m
}

/// One request's list price in billionths of a dollar; None for a model (or
/// a way of asking) the table doesn't have.
pub fn cost(model: &str, t: &Tokens, how: How) -> Option<i64> {
    let m = plain(model);
    let p = TABLE.iter().find(|p| p.model == m)?;
    if how.fast && !p.fast {
        return None;
    }
    let r = match &p.long {
        Some((over, long)) if t.prompt() > *over => long,
        _ => &p.rate,
    };
    let sum = t.input as f64 * r.input + t.write as f64 * r.write + t.write_1h as f64 * r.write_1h + t.read as f64 * r.read + t.output as f64 * r.output;
    let times = if how.fast { 2.0 } else { 1.0 } * if how.us && p.us { 1.1 } else { 1.0 };
    // A dollar per million tokens is a thousand billionths per token.
    Some((sum * times * 1000.0).round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: u64 = 1_000_000;

    #[test]
    fn a_million_of_each_costs_the_listed_price() {
        let each = |f: fn(&mut Tokens)| {
            let mut t = Tokens::default();
            f(&mut t);
            t
        };
        let usd = |m: &str, t: Tokens| cost(m, &t, How::default()).map(|n| n as f64 / 1e9);
        assert_eq!(usd("claude-opus-5-6", each(|t| t.input = M)), Some(4.0));
        assert_eq!(usd("claude-opus-5-6", each(|t| t.write = M)), Some(5.0));
        assert_eq!(usd("claude-opus-5-6", each(|t| t.write_1h = M)), Some(8.0));
        assert_eq!(usd("claude-opus-5-6", each(|t| t.read = M)), Some(0.2));
        assert_eq!(usd("claude-opus-5-6", each(|t| t.output = M)), Some(20.0));
        assert_eq!(usd("gpt-6.3-astra", each(|t| t.output = M)), Some(40.0));
    }

    #[test]
    fn a_long_prompt_costs_the_long_price_as_a_whole() {
        // The cached part counts toward the length.
        let t = Tokens { input: 1_000, read: 271_000, output: 1_000, ..Tokens::default() };
        assert_eq!(cost("gpt-6.1-terra", &t, How::default()), Some(1_000_000 + 13_550_000 + 5_000_000));
        let t = Tokens { read: 271_001, ..t };
        assert_eq!(cost("gpt-6.1-terra", &t, How::default()), Some(2_000_000 + 27_100_100 + 7_500_000));
        let t = Tokens { input: 100_001, ..Tokens::default() };
        assert_eq!(cost("claude-haiku-5-5", &t, How::default()), Some(50_000_500));
    }

    #[test]
    fn fast_and_us_answers_cost_more_where_listed() {
        let t = Tokens { input: 1_000, ..Tokens::default() };
        assert_eq!(cost("claude-opus-5-6", &t, How { fast: true, us: false }), Some(8_000_000));
        assert_eq!(cost("claude-opus-5-6", &t, How { fast: false, us: true }), Some(4_400_000));
        assert_eq!(cost("claude-sonnet-5-6", &t, How { fast: true, us: false }), None, "no listed price");
        assert_eq!(cost("claude-sonnet-4-5", &t, How { fast: false, us: true }), Some(3_000_000));
    }

    #[test]
    fn names_lose_their_dates_and_unknown_ones_have_no_price() {
        assert_eq!(plain("claude-sonnet-4-5-20250929"), "claude-sonnet-4-5");
        assert_eq!(plain("gpt-5.1-2025-11-13"), "gpt-5.1");
        assert_eq!(plain("claude-opus-4-6[1m]"), "claude-opus-4-6");
        assert_eq!(plain("gpt-6-luna"), "gpt-6-luna");
        for unknown in ["codex-auto-review", "claude-opus-9", "", "gpt-6.3-astra-law"] {
            assert_eq!(cost(unknown, &Tokens { input: 5, ..Tokens::default() }, How::default()), None, "{unknown}");
        }
    }

    #[test]
    fn no_model_is_listed_twice() {
        for (i, p) in TABLE.iter().enumerate() {
            assert!(TABLE[i + 1..].iter().all(|q| q.model != p.model), "{}", p.model);
            assert_eq!(plain(p.model), p.model);
        }
    }
}
