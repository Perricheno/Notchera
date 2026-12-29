//! The log readers against made-up logs in the shape of real ones, on real
//! files in a temporary folder.

use super::*;
use std::cell::Cell;
use std::io::Write;

const HOME: &str = r"C:\Users\someone";
/// 2026-12-28T10:00:00Z.
const T0: i64 = 1_798_452_000;
const DAY0: i32 = (T0 / 86_400) as i32;

/// A folder of its own, gone when the test ends.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let p = std::env::temp_dir().join(format!("studio-usage-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(extended(&p));
        fs::create_dir_all(&p).unwrap();
        Temp(p)
    }

    fn write(&self, rel: &str, text: &str) -> PathBuf {
        let p = extended(&self.0.join(rel));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        p
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(extended(&self.0));
    }
}

fn append(p: &Path, text: &str) {
    fs::OpenOptions::new().append(true).open(p).unwrap().write_all(text.as_bytes()).unwrap();
}

fn stamp(at: i64) -> String {
    let (d, s) = (at.div_euclid(86_400), at.rem_euclid(86_400));
    // Only days of December 2026 are used here.
    let day = d - (T0 / 86_400) + 28;
    assert!((1..=31).contains(&day));
    format!("2026-12-{day:02}T{:02}:{:02}:{:02}.000Z", s / 3600, s / 60 % 60, s % 60)
}

fn look_on(b: &mut Books, tool: ProviderId, t: &Temp, today: i32) -> Looked {
    let cx = Cx { home: HOME, today, now_ms: i64::from(today) * 86_400_000, day_of: &|t| t.div_euclid(86_400) as i32, stop: &|| false };
    b.look(tool, std::slice::from_ref(&t.0), &cx)
}

fn look(b: &mut Books, tool: ProviderId, t: &Temp) -> Looked {
    look_on(b, tool, t, DAY0)
}

/// A Claude Code answer: input 10, 5-minute write 20, 1-hour write 30, read
/// 1000, output as given.
fn claude(id: &str, session: &str, at: i64, output: u64) -> String {
    format!(
        concat!(
            r#"{{"parentUuid":null,"isSidechain":false,"type":"assistant","timestamp":"{at}","sessionId":"{s}","requestId":"req_{id}","cwd":"C:\\Users\\someone\\code\\lantern","unheard_of":[1,{{}}],"#,
            r#""message":{{"id":"msg_{id}","role":"assistant","model":"claude-opus-5-6","content":[{{"type":"text","text":"made up"}}],"#,
            r#""usage":{{"input_tokens":10,"cache_creation_input_tokens":50,"cache_creation":{{"ephemeral_5m_input_tokens":20,"ephemeral_1h_input_tokens":30}},"#,
            r#""cache_read_input_tokens":1000,"output_tokens":{out},"speed":"standard","inference_geo":"global","iterations":[{{"type":"message","input_tokens":10,"output_tokens":{out}}}]}}}}}}"#,
            "\n"
        ),
        at = stamp(at),
        s = session,
        id = id,
        out = output
    )
}

fn meta(id: &str, at: i64, more: &str) -> String {
    format!("{{\"timestamp\":\"{}\",\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"C:\\\\code\\\\kite\",\"source\":\"cli\"{more}}}}}\n", stamp(at))
}

fn turn(model: &str, at: i64) -> String {
    format!("{{\"timestamp\":\"{}\",\"type\":\"turn_context\",\"payload\":{{\"cwd\":\"C:\\\\code\\\\kite\",\"model\":\"{model}\"}}}}\n", stamp(at))
}

fn counts([i, c, o]: [u64; 3]) -> String {
    format!("{{\"input_tokens\":{i},\"cached_input_tokens\":{c},\"output_tokens\":{o},\"reasoning_output_tokens\":1,\"total_tokens\":{}}}", i + o)
}

fn total(at: i64, total: [u64; 3], last: [u64; 3]) -> String {
    format!(
        "{{\"timestamp\":\"{}\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\",\"info\":{{\"total_token_usage\":{},\"last_token_usage\":{}}},\"rate_limits\":null}}}}\n",
        stamp(at),
        counts(total),
        counts(last)
    )
}

fn record(at: i64, id: &str, used: [u64; 3]) -> String {
    format!("{{\"timestamp\":\"{}\",\"type\":\"token_usage_record\",\"payload\":{{\"response_id\":\"{id}\",\"model\":\"gpt-6-luna\",\"usage\":{}}}}}\n", stamp(at), counts(used))
}

/// Input, write, read, output, sessions of a day.
fn day(b: &Books, tool: ProviderId, d: i32) -> [u64; 5] {
    b.used(tool).days.get(&d).map_or([0; 5], |d| [d.input, d.write, d.read, d.output, u64::from(d.sessions)])
}

#[test]
fn an_answer_over_several_lines_counts_once() {
    let t = Temp::new("lines");
    let one = claude("a", "s1", T0, 7);
    t.write("p/s1.jsonl", &format!("{{\"type\":\"user\",\"message\":{{}}}}\n{one}{one}{one}{}", claude("b", "s1", T0 + 60, 3)));
    let mut b = Books::default();
    look(&mut b, ProviderId::Claude, &t);
    assert_eq!(day(&b, ProviderId::Claude, DAY0), [20, 100, 2000, 10, 1]);
    let u = b.used(ProviderId::Claude);
    assert_eq!((u.days[&DAY0].fresh(), u.days[&DAY0].processed()), (130, 2130));
    // Input 4, writes 5 and 8, read 0.20, output 20 dollars a million.
    assert_eq!((u.days[&DAY0].cost, u.days[&DAY0].unpriced), (2 * (40 + 100 + 240 + 200) * 1000 + 10 * 20_000, 0));
    let last = u.last.unwrap();
    assert_eq!((last.at, model_name(&last.model).as_str(), last.project.as_deref()), (T0 + 60, "Opus 5.6", Some("lantern")));
}

#[test]
fn an_answer_still_being_written_grows() {
    let t = Temp::new("grows");
    let p = t.write("s1.jsonl", &claude("a", "s1", T0, 1));
    let mut b = Books::default();
    look(&mut b, ProviderId::Claude, &t);
    // Kept and opened again in between.
    let mut b = Books::from_json(&b.to_json()).unwrap();
    append(&p, &claude("a", "s1", T0 + 2, 90));
    look(&mut b, ProviderId::Claude, &t);
    assert_eq!(day(&b, ProviderId::Claude, DAY0), [10, 50, 1000, 90, 1]);
    assert_eq!(b.used(ProviderId::Claude).days[&DAY0].cost, 580_000 + 90 * 20_000);
}

#[test]
fn a_resumed_session_does_not_count_its_copies() {
    let t = Temp::new("resumed");
    let old = claude("a", "s1", T0, 5);
    t.write("s1.jsonl", &old);
    // The copy carries the new session's id, the answer's own time and ids.
    t.write("s2.jsonl", &format!("{}{}", old.replace("\"s1\"", "\"s2\""), claude("b", "s2", T0 + 9, 5)));
    let mut b = Books::default();
    look(&mut b, ProviderId::Claude, &t);
    assert_eq!(day(&b, ProviderId::Claude, DAY0)[..4], [20, 100, 2000, 10]);
}

#[test]
fn an_advisor_counts_under_its_own_model() {
    let line = claude("a", "s", T0, 5).replace(r#""iterations":["#, r#""iterations":[{"type":"advisor_message","model":"claude-fable-5-2","input_tokens":100,"output_tokens":40},"#);
    let mut v = Vec::new();
    claude_line(line.trim(), HOME, &mut v);
    let rows: Vec<_> = v.iter().map(|a| (a.model.as_str(), a.tokens.input, a.tokens.output, a.side)).collect();
    assert_eq!(rows, vec![("claude-fable-5-2", 100, 40, true), ("claude-opus-5-6", 10, 5, false)]);
    assert_ne!(v[0].id, v[1].id);
}

#[test]
fn lines_that_are_not_answers_say_nothing() {
    let mut v = Vec::new();
    for l in ["", "{", r#"{"type":"assistant","usage":1}"#, r#"{"type":"user","timestamp":"2026-12-28T10:00:00Z","message":{"id":"m","usage":{"input_tokens":4},"x":"assistant"}}"#, r#"{"type":"assistant","timestamp":7,"message":{"id":"m","usage":{"input_tokens":4}}}"#] {
        claude_line(l, HOME, &mut v);
        assert_eq!(codex_line(l, HOME, &mut Thread::default()), None);
    }
    assert!(v.is_empty());
    // One Claude Code made up itself used nothing.
    let t = Temp::new("synthetic");
    t.write("s.jsonl", "{\"type\":\"assistant\",\"timestamp\":\"2026-12-28T10:00:00Z\",\"message\":{\"id\":\"m\",\"model\":\"<synthetic>\",\"usage\":{\"input_tokens\":0,\"output_tokens\":0}}}\n");
    let mut b = Books::default();
    look(&mut b, ProviderId::Claude, &t);
    assert_eq!(b.used(ProviderId::Claude), Used::default());
}

#[test]
fn only_what_a_file_gained_is_read() {
    let t = Temp::new("gained");
    let p = t.write("s1.jsonl", &claude("a", "s1", T0, 1));
    let mut b = Books::default();
    assert_eq!(look(&mut b, ProviderId::Claude, &t).read, 1);
    let again = look(&mut b, ProviderId::Claude, &t);
    assert_eq!((again.read, again.bytes, again.changed, again.files), (0, 0, false, 1));
    // Half a line waits for its other half.
    let more = claude("b", "s1", T0 + 5, 1);
    let (x, y) = more.split_at(200);
    append(&p, x);
    let l = look(&mut b, ProviderId::Claude, &t);
    assert_eq!((l.bytes, day(&b, ProviderId::Claude, DAY0)[3]), (200, 1));
    append(&p, y);
    let l = look(&mut b, ProviderId::Claude, &t);
    assert_eq!((l.bytes, day(&b, ProviderId::Claude, DAY0)[3]), (more.len() as u64, 2));
}

#[test]
fn a_cut_or_replaced_file_is_read_anew_without_doubles() {
    let t = Temp::new("replaced");
    let p = t.write("s1.jsonl", &format!("{}{}", claude("a", "s1", T0, 1), claude("b", "s1", T0 + 1, 1)));
    let mut b = Books::default();
    look(&mut b, ProviderId::Claude, &t);
    // Cut to its first answer, then a third.
    fs::write(&p, format!("{}{}", claude("a", "s1", T0, 1), claude("c", "s1", T0 + 2, 1))).unwrap();
    append(&p, " \n");
    look(&mut b, ProviderId::Claude, &t);
    assert_eq!(day(&b, ProviderId::Claude, DAY0)[3], 3);
    // Another file in its place, longer than what was read.
    fs::write(&p, (0..9).map(|i| claude(&format!("n{i}"), "s9", T0 + i, 1)).collect::<String>()).unwrap();
    look(&mut b, ProviderId::Claude, &t);
    assert_eq!(day(&b, ProviderId::Claude, DAY0)[3..], [12, 2]);
}

#[test]
fn a_restart_counts_nothing_twice_and_deleted_logs_stay_counted() {
    let t = Temp::new("restart");
    let p = t.write("s1.jsonl", &claude("a", "s1", T0, 4));
    let mut b = Books::default();
    look(&mut b, ProviderId::Claude, &t);
    let mut b2 = Books::from_json(&b.to_json()).unwrap();
    assert_eq!(b2, b);
    assert_eq!(look(&mut b2, ProviderId::Claude, &t).read, 0);
    // Moved: a new path, the same answers.
    let moved = t.write("archive/s1.jsonl", &fs::read_to_string(&p).unwrap());
    fs::remove_file(&p).unwrap();
    look(&mut b2, ProviderId::Claude, &t);
    assert_eq!(day(&b2, ProviderId::Claude, DAY0), [10, 50, 1000, 4, 1]);
    fs::remove_file(moved).unwrap();
    assert!(look(&mut b2, ProviderId::Claude, &t).changed);
    assert_eq!(day(&b2, ProviderId::Claude, DAY0), [10, 50, 1000, 4, 1]);
    assert!(Books::from_json("{\"version\":0}").is_none());
    assert!(Books::from_json("half a fi").is_none());
}

#[test]
fn closed_days_keep_their_totals_and_take_no_more() {
    let t = Temp::new("closed");
    t.write("s1.jsonl", &claude("a", "s1", T0, 4));
    let mut b = Books::default();
    look(&mut b, ProviderId::Claude, &t);
    look_on(&mut b, ProviderId::Claude, &t, DAY0 + KEEP_DAYS + 1);
    assert!(b.claude.ids.is_empty() && b.claude.days[&DAY0].seen.is_empty());
    // The same answer turns up in a new file, its id long forgotten.
    t.write("s2.jsonl", &claude("a", "s1", T0, 4));
    let mut b = Books::from_json(&b.to_json()).unwrap();
    look_on(&mut b, ProviderId::Claude, &t, DAY0 + KEEP_DAYS + 1);
    assert_eq!(day(&b, ProviderId::Claude, DAY0), [10, 50, 1000, 4, 1]);
}

#[test]
fn days_are_the_persons_own() {
    let t = Temp::new("local");
    t.write("s1.jsonl", &claude("a", "s1", T0 + 10 * 3600, 4));
    let mut b = Books::default();
    // Five hours ahead: 20:00 UTC is the next day's 01:00.
    let cx = Cx { home: HOME, today: DAY0, now_ms: 0, day_of: &|t| (t + 5 * 3600).div_euclid(86_400) as i32, stop: &|| false };
    b.look(ProviderId::Claude, std::slice::from_ref(&t.0), &cx);
    assert_eq!(b.used(ProviderId::Claude).days.keys().copied().collect::<Vec<_>>(), vec![DAY0 + 1]);
}

#[test]
fn logs_past_260_characters_are_found() {
    let t = Temp::new("long");
    let deep = format!("{}/{}/subagents/agent-1.jsonl", "p".repeat(120), "q".repeat(120));
    let p = t.write(&deep, &claude("a", "s1", T0, 4));
    assert!(p.as_os_str().len() > 260);
    let mut b = Books::default();
    let l = look(&mut b, ProviderId::Claude, &t);
    assert_eq!((l.files, l.read), (1, 1));
    assert_eq!(day(&b, ProviderId::Claude, DAY0)[3], 4);
}

#[cfg(windows)]
#[test]
fn paths_take_windows_long_form() {
    assert_eq!(extended(Path::new("C:/a/./b")), PathBuf::from(r"\\?\C:\a\b"));
    assert_eq!(extended(Path::new(r"\\pc\share\x\y")), PathBuf::from(r"\\?\UNC\pc\share\x\y"));
    assert_eq!(extended(Path::new(r"\\?\C:\a")), PathBuf::from(r"\\?\C:\a"));
    assert_eq!(extended(Path::new(r"a\b")), PathBuf::from(r"a\b"));
}

#[test]
fn a_look_stops_when_told_and_goes_on_later() {
    let t = Temp::new("stop");
    for i in 0..4 {
        t.write(&format!("s{i}.jsonl"), &claude(&format!("a{i}"), "s", T0, 1));
    }
    let asked = Cell::new(0);
    let stop = || {
        asked.set(asked.get() + 1);
        asked.get() > 4
    };
    let mut b = Books::default();
    let cx = Cx { home: HOME, today: DAY0, now_ms: 0, day_of: &|t| t.div_euclid(86_400) as i32, stop: &stop };
    assert!(!b.look(ProviderId::Claude, std::slice::from_ref(&t.0), &cx).whole);
    assert!(look(&mut b, ProviderId::Claude, &t).whole);
    assert_eq!(day(&b, ProviderId::Claude, DAY0)[3], 4);
}

#[test]
fn codex_running_totals_count_by_their_growth() {
    let t = Temp::new("totals");
    t.write(
        "rollout-1.jsonl",
        &[
            meta("t1", T0, ""),
            turn("gpt-6-luna", T0),
            total(T0 + 10, [100, 60, 5], [100, 60, 5]),
            // The same total again, with newer limits.
            total(T0 + 11, [100, 60, 5], [100, 60, 5]),
            total(T0 + 20, [250, 160, 15], [150, 100, 10]),
            // A compaction starts the total over.
            total(T0 + 30, [40, 0, 2], [40, 0, 2]),
            total(T0 + 40, [90, 30, 4], [50, 30, 2]),
        ]
        .concat(),
    );
    let mut b = Books::default();
    look(&mut b, ProviderId::Codex, &t);
    // Input without its cached part.
    assert_eq!(day(&b, ProviderId::Codex, DAY0), [250 - 160 + 90 - 30, 0, 160 + 30, 19, 1]);
    let last = b.used(ProviderId::Codex).last.unwrap();
    assert_eq!((last.at, last.model.as_str(), last.project.as_deref()), (T0 + 40, "gpt-6-luna", Some("kite")));
}

#[test]
fn codex_totals_go_on_after_a_restart() {
    let t = Temp::new("goes-on");
    let p = t.write("rollout-1.jsonl", &[meta("t1", T0, ""), turn("gpt-6-luna", T0), total(T0 + 10, [100, 60, 5], [100, 60, 5])].concat());
    let mut b = Books::default();
    look(&mut b, ProviderId::Codex, &t);
    let mut b = Books::from_json(&b.to_json()).unwrap();
    append(&p, &total(T0 + 20, [250, 160, 15], [150, 100, 10]));
    look(&mut b, ProviderId::Codex, &t);
    // And moved to the archive.
    let text = fs::read_to_string(&p).unwrap();
    fs::remove_file(&p).unwrap();
    t.write("archived_sessions/rollout-1.jsonl", &text);
    look(&mut b, ProviderId::Codex, &t);
    assert_eq!(day(&b, ProviderId::Codex, DAY0), [90, 0, 160, 15, 1]);
}

#[test]
fn a_codex_fork_does_not_count_its_parents_history() {
    let t = Temp::new("fork");
    t.write("rollout-1.jsonl", &[meta("t1", T0, ""), turn("gpt-6-luna", T0), total(T0 + 10, [100, 60, 5], [100, 60, 5])].concat());
    // The history is written over again as the fork starts.
    t.write(
        "rollout-2.jsonl",
        &[
            meta("t2", T0 + 100, r#","forked_from_id":"t1""#),
            meta("t1", T0 + 100, ""),
            turn("gpt-6-luna", T0 + 100),
            total(T0 + 100, [100, 60, 5], [100, 60, 5]),
            total(T0 + 130, [180, 130, 9], [80, 70, 4]),
        ]
        .concat(),
    );
    // A subagent, whose first total is all its parent's.
    t.write(
        "rollout-3.jsonl",
        &[
            meta("t3", T0 + 200, r#","session_id":"t1","parent_thread_id":"t1","subagent_history_start_ordinal":5"#),
            total(T0 + 200, [100, 60, 5], [100, 60, 5]),
            turn("codex-auto-review", T0 + 200),
            total(T0 + 210, [130, 60, 6], [30, 0, 1]),
        ]
        .concat(),
    );
    let mut b = Books::default();
    look(&mut b, ProviderId::Codex, &t);
    assert_eq!(day(&b, ProviderId::Codex, DAY0), [40 + 10 + 30, 0, 60 + 70, 5 + 4 + 1, 2]);
    let u = b.used(ProviderId::Codex);
    // Its model has no listed price, and the person didn't ask it.
    assert_eq!((u.days[&DAY0].unpriced, u.last.unwrap().at), (31, T0 + 130));
}

#[test]
fn codex_records_take_the_place_of_totals() {
    let t = Temp::new("records");
    t.write(
        "rollout-1.jsonl",
        &[
            meta("t1", T0, ""),
            turn("gpt-6-luna", T0),
            record(T0 + 10, "r1", [100, 60, 5]),
            total(T0 + 10, [100, 60, 5], [100, 60, 5]),
            // A compaction's own call is only in the records.
            record(T0 + 20, "r2", [500, 0, 50]),
            record(T0 + 30, "r3", [150, 100, 10]),
            total(T0 + 30, [250, 160, 15], [150, 100, 10]),
        ]
        .concat(),
    );
    let mut b = Books::default();
    look(&mut b, ProviderId::Codex, &t);
    assert_eq!(day(&b, ProviderId::Codex, DAY0), [590, 0, 160, 65, 1]);
    let d = &b.used(ProviderId::Codex).days[&DAY0];
    assert_eq!((d.cost, d.unpriced), (590 * 100 + 160 * 10 + 65 * 500, 0));
}

#[test]
fn projects_are_folder_names_and_never_the_persons_own() {
    for (cwd, want) in [
        (r"C:\code\kite", Some("kite")),
        (r"C:\code\kite\", Some("kite")),
        ("/Users/u/code/kite", Some("kite")),
        (r"C:\Users\Someone\", None),
        (r"C:\", None),
        ("/", None),
        ("", None),
    ] {
        assert_eq!(project(cwd, HOME).as_deref(), want, "{cwd}");
    }
}

#[test]
fn models_read_as_people_say_them() {
    for (id, want) in [
        ("claude-opus-5-6", "Opus 5.6"),
        ("claude-sonnet-4-20250514", "Sonnet 4"),
        ("claude-haiku-4-5-20251001", "Haiku 4.5"),
        ("claude-opus-4-6[1m]", "Opus 4.6"),
        ("gpt-6.3-astra", "gpt-6.3-astra"),
        ("claude-next", "claude-next"),
        ("", ""),
    ] {
        assert_eq!(model_name(id), want);
    }
}

#[test]
fn both_the_usual_folder_and_the_named_one_are_read() {
    let mut d = Dirs::sample(crate::Os::Windows);
    let home = d.home.clone();
    assert_eq!(roots(ProviderId::Claude, &d).len(), 1);
    d.env = vec![("CLAUDE_CONFIG_DIR".into(), home.join(".CLAUDE").to_string_lossy().into_owned()), ("CODEX_HOME".into(), std::env::temp_dir().to_string_lossy().into_owned())];
    assert_eq!(roots(ProviderId::Claude, &d).len(), if cfg!(windows) { 1 } else { roots(ProviderId::Claude, &d).len() });
    assert_eq!(roots(ProviderId::Codex, &d).len(), 4);
    assert!(roots(ProviderId::Kimi, &d).is_empty());
}

/// The real logs of this computer: `STUDIO_USAGE_REAL=1 cargo test -p
/// studio-usage --release real_logs -- --ignored --nocapture`. Prints counts
/// and times only. `STUDIO_USAGE_ROOTS` ("claude folder|codex folder") reads
/// a copy instead, `STUDIO_USAGE_OFFSET` is the local offset in seconds.
#[test]
#[ignore = "reads this computer's own logs"]
fn real_logs() {
    let text = |k: &str| std::env::var(k).unwrap_or_default();
    let named = text("STUDIO_USAGE_ROOTS");
    let named: Vec<&str> = named.split('|').collect();
    let offset: i64 = text("STUDIO_USAGE_OFFSET").parse().unwrap_or(0);
    let now = std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let day_of = |t: i64| (t + offset).div_euclid(86_400) as i32;
    let today = day_of(now.as_secs() as i64);
    let home = text("USERPROFILE");
    let cx = Cx { home: &home, today, now_ms: now.as_millis() as i64, day_of: &day_of, stop: &|| false };
    let mut b = Books::default();
    for pass in ["first", "second"] {
        for (i, tool) in TOOLS.into_iter().enumerate() {
            let root = named.get(i).filter(|s| !s.is_empty()).map(PathBuf::from).expect("STUDIO_USAGE_ROOTS");
            let t = std::time::Instant::now();
            let l = b.look(tool, &[root], &cx);
            println!("{pass} {}: {:.1} ms, {} files, {} read, {} bytes", tool.key(), t.elapsed().as_secs_f64() * 1000.0, l.files, l.read, l.bytes);
        }
    }
    let kept = b.to_json();
    println!("kept: {} bytes", kept.len());
    assert_eq!(Books::from_json(&kept).unwrap(), b);
    for tool in TOOLS {
        for (d, x) in &b.used(tool).days {
            println!("DAY {} {} {} {} {} {} {}", tool.key(), d - today, x.input, x.write, x.read, x.output, x.sessions);
        }
    }
}
