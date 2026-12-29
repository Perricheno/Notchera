use super::*;
use crate::agent_activity::{Follow, Status};
use std::io::Cursor;

// Every row here is made up: the shape is the tools', the words are not.
const T0: f64 = 1_798_502_400.0; // 2026-12-29T00:00:00Z
const BUSY: Live = Live::Own(Status::Busy);

fn stamp(s: f64) -> String {
    format!("2026-12-29T{:02}:{:02}:{:06.3}Z", (s / 3600.0) as u32, (s / 60.0) as u32 % 60, s % 60.0)
}
fn claude(s: f64, kind: &str, content: &str, extra: &str) -> String {
    format!("{{\"type\":\"{kind}\",\"timestamp\":\"{}\",\"cwd\":\"C:\\\\code\\\\kite\",\"message\":{{\"role\":\"{kind}\",\"content\":{content}}}{extra}}}\n", stamp(s))
}
fn prompt(s: f64) -> String {
    claude(s, "user", "\"SAMPLE PROMPT\"", "")
}
fn tool_use(s: f64, id: &str, name: &str, input: &str) -> String {
    claude(s, "assistant", &format!("[{{\"type\":\"tool_use\",\"id\":\"{id}\",\"name\":\"{name}\",\"input\":{input}}}]"), "")
}
fn result(s: f64, id: &str, error: bool, extra: &str) -> String {
    claude(s, "user", &format!("[{{\"type\":\"tool_result\",\"tool_use_id\":\"{id}\",\"is_error\":{error},\"content\":\"SAMPLE RESULT\"}}]"), extra)
}
fn block(s: f64, kind: &str) -> String {
    claude(s, "assistant", &format!("[{{\"type\":\"{kind}\",\"{kind}\":\"SAMPLE WORDS\"}}]"), "")
}
fn end(s: f64) -> String {
    format!("{{\"type\":\"assistant\",\"timestamp\":\"{}\",\"message\":{{\"stop_reason\":\"end_turn\",\"content\":[]}}}}\n", stamp(s))
}
fn codex(s: f64, row: &str, payload: &str) -> String {
    format!("{{\"timestamp\":\"{}\",\"type\":\"{row}\",\"payload\":{payload}}}\n", stamp(s))
}
fn follow(kind: Kind, log: &str) -> Follow {
    let mut f = Follow::new(kind);
    let mut c = Cursor::new(log.as_bytes());
    f.update(&mut c, log.len() as u64).unwrap();
    f.detail(&mut c).unwrap();
    f
}
/// What the panel says, as "+Reading a.rs" (now) and "-Read b.rs".
fn says(kind: Kind, log: &str) -> Vec<String> {
    let f = follow(kind, log);
    let (now, done) = steps(&f.track, f.feed.as_ref().unwrap(), Mood::Working);
    let one = |s: &Step| {
        let run = s.how == How::Running;
        let mark = match s.how {
            How::Running => "+",
            How::Done => "-",
            How::Failed => "!",
            How::Cut => "~",
        };
        let lines = s.lines.map_or(String::new(), |(p, m)| format!(" +{p} -{m}"));
        format!("{mark}{} {}{lines}", s.act.verb(run), s.what).trim_end().replace("  ", " ")
    };
    now.iter().chain(&done).map(one).collect()
}
fn said(name: &str, input: &str) -> String {
    says(Kind::Claude, &(prompt(0.0) + &tool_use(1.0, "a", name, input))).remove(0)
}

#[test]
fn a_call_is_said_in_plain_words() {
    for (name, input, want) in [
        ("Read", r#"{"file_path":"C:\\code\\kite\\mail.rs","limit":5}"#, "+Reading mail.rs"),
        ("Write", r#"{"file_path":"/a/new.md","content":"SAMPLE"}"#, "+Writing new.md"),
        ("Edit", r#"{"file_path":"/a/app.rs","old_string":"a\nb\nc","new_string":"a\nx\ny\nc"}"#, "+Editing app.rs +2 -1"),
        ("Edit", r#"{"file_path":"/a/app.rs","old_string":"a","new_string":"b","replace_all":true}"#, "+Editing app.rs"),
        ("MultiEdit", r#"{"file_path":"/a/app.rs","edits":[{"old_string":"a","new_string":"b"},{"old_string":"c","new_string":"c\nd"}]}"#, "+Editing app.rs +2 -1"),
        ("Bash", r#"{"command":"cargo test --all"}"#, "+Running cargo test"),
        ("PowerShell", r#"{"command":"cargo test","description":"Run the tests"}"#, "+ Run the tests"),
        ("Grep", r#"{"pattern":"fn main","path":"src"}"#, "+Searching “fn main”"),
        ("Grep", r#"{"pattern":"password=abc"}"#, "+Searching “password=•••”"),
        ("Glob", r#"{"pattern":"**/*.rs"}"#, "+Searching “**/*.rs”"),
        ("WebSearch", r#"{"query":"SAMPLE"}"#, "+Searching the web"),
        ("WebFetch", r#"{"url":"https://u:p@docs.example/a?key=1","prompt":"SAMPLE"}"#, "+Fetching docs.example"),
        ("Agent", r#"{"description":"Check the parser","subagent_type":"Explore","prompt":"SAMPLE"}"#, "+Started subagent Check the parser"),
        ("Task", r#"{"subagent_type":"Explore"}"#, "+Started subagent Explore"),
        ("mcp__docs__search_pages", r#"{"query":"SAMPLE"}"#, "+Calling Docs: search pages"),
        ("AskUserQuestion", r#"{"questions":[{"question":"SAMPLE"}]}"#, "+Asking you"),
        ("Skill", r#"{"skill":"pdf","args":"SAMPLE"}"#, "+Using skill pdf"),
        ("SomethingNew", r#"{"text":"SAMPLE"}"#, "+Using Something new"),
        // Fields that changed their type cost only themselves.
        ("Read", r#"{"file_path":{"a":[1]}}"#, "+Reading"),
        ("Bash", r#"[1,2]"#, "+Running a script"),
    ] {
        assert_eq!(said(name, input), want, "{name}");
    }
}

#[test]
fn calls_side_by_side_all_show_and_a_failed_one_says_so() {
    let mut log = prompt(0.0) + &tool_use(1.0, "a", "Read", r#"{"file_path":"/a.rs"}"#) + &tool_use(2.0, "b", "Bash", r#"{"command":"cargo test"}"#);
    assert_eq!(says(Kind::Claude, &log), ["+Running cargo test", "+Reading a.rs"]);
    log += &result(3.0, "b", true, "");
    assert_eq!(says(Kind::Claude, &log), ["+Reading a.rs", "!Ran cargo test"]);
    log += &result(4.0, "a", false, "");
    assert_eq!(says(Kind::Claude, &log), ["+Thinking", "-Read a.rs", "!Ran cargo test"]);
    log += &block(9.0, "text");
    assert_eq!(says(Kind::Claude, &log)[0], "+Writing the answer");
    // Thinking began when the last call ended, not when its row was written.
    let f = follow(Kind::Claude, &log[..log.len() - block(9.0, "text").len()]);
    assert_eq!(steps(&f.track, f.feed.as_ref().unwrap(), Mood::Working).0[0].began, T0 + 4.0);
}

#[test]
fn the_real_count_of_changed_lines_wins() {
    let patch = r#","toolUseResult":{"originalFile":"SAMPLE","structuredPatch":[{"lines":[" a","-b","+c","+d"]},{"lines":["+e"]}]}"#;
    let log = prompt(0.0) + &tool_use(1.0, "a", "Edit", r#"{"file_path":"/a.rs","old_string":"b","new_string":"c","replace_all":true}"#) + &result(2.0, "a", false, patch);
    assert_eq!(says(Kind::Claude, &log)[1], "-Edited a.rs +3 -1");
}

#[test]
fn a_call_told_twice_is_one() {
    let started = format!("{{\"type\":\"call-started\",\"timestamp\":\"{}\",\"toolUseId\":\"a\",\"name\":\"Read\",\"input\":{{\"file_path\":\"/a.rs\"}}}}\n", stamp(1.0));
    let row = tool_use(2.0, "a", "Read", r#"{"file_path":"/a.rs"}"#);
    for log in [prompt(0.0) + &started + &row, prompt(0.0) + &row + &started] {
        assert_eq!(says(Kind::Claude, &log), ["+Reading a.rs"]);
        assert_eq!(says(Kind::Claude, &(log + &result(3.0, "a", false, "") + &started)), ["+Thinking", "-Read a.rs"]);
    }
}

#[test]
fn an_interrupted_turn_leaves_nothing_running() {
    let log = prompt(0.0) + &tool_use(1.0, "a", "Bash", r#"{"command":"make"}"#) + &claude(5.0, "user", "[{\"type\":\"text\",\"text\":\"[Request interrupted by user]\"}]", "");
    let f = follow(Kind::Claude, &log);
    let feed = f.feed.as_ref().unwrap();
    let (m, next) = mood(&f.track, feed, false, Live::Own(Status::Idle), false, T0 + 60.0);
    assert_eq!((m, next), (Some(Mood::Stopped(T0 + 5.0)), Some(T0 + 5.0 + DONE_S)));
    let (now, done) = steps(&f.track, feed, m.unwrap());
    assert!(now.is_empty() && done[0].how == How::Cut && done[0].ended == Some(T0 + 5.0));
    assert_eq!(mood(&f.track, feed, false, Live::Own(Status::Idle), false, T0 + 5.0 + DONE_S).0, None);
}

#[test]
fn moods_follow_the_turn_its_program_and_its_own_file() {
    let open = follow(Kind::Claude, &(prompt(0.0) + &tool_use(1.0, "a", "Bash", r#"{"command":"make"}"#)));
    let feed = open.feed.as_ref().unwrap();
    let at = |live, sub, finished| mood(&open.track, feed, sub, live, finished, T0 + 60.0).0;
    assert_eq!(at(BUSY, false, false), Some(Mood::Working));
    assert_eq!(at(Live::Own(Status::Waiting), false, false), Some(Mood::Waiting));
    // Closed or crashed in the middle.
    assert_eq!(at(Live::Gone, false, false), Some(Mood::Stopped(T0 + 1.0)));
    // A subagent goes on behind an idle session, unless its file says it ended.
    assert_eq!(at(Live::Own(Status::Idle), true, false), Some(Mood::Working));
    assert_eq!(at(Live::Own(Status::Idle), true, true), Some(Mood::Finished(T0 + 1.0)));
    let over = follow(Kind::Claude, &(prompt(0.0) + &end(30.0)));
    assert_eq!(mood(&over.track, over.feed.as_ref().unwrap(), false, Live::Own(Status::Idle), false, T0 + 60.0).0, Some(Mood::Finished(T0 + 30.0)));
}

#[test]
fn the_turns_start_is_known_or_said_to_be_earlier() {
    let f = follow(Kind::Claude, &(prompt(3.0) + &block(4.0, "thinking")));
    assert_eq!(f.track.began(), Some((T0 + 3.0, true)));
    let f = follow(Kind::Claude, &block(4.0, "thinking"));
    assert_eq!(f.track.began(), Some((T0 + 4.0, false)));
    let f = follow(Kind::Claude, &(prompt(3.0) + &end(5.0)));
    assert_eq!(f.track.began(), None);
}

#[test]
fn only_the_last_actions_are_kept_and_just_enough_is_read_back() {
    // A long log: each result carries 40 KB of text.
    let mut log = prompt(0.0);
    let pad = format!(",\"toolUseResult\":\"{}\"", "x".repeat(40_000));
    for i in 0..60 {
        log += &tool_use(i as f64 * 2.0, &format!("c{i}"), "Read", &format!("{{\"file_path\":\"/f{i}.rs\"}}"));
        log += &result(i as f64 * 2.0 + 1.0, &format!("c{i}"), false, &pad);
    }
    let got = says(Kind::Claude, &log);
    assert_eq!(got.len(), KEPT + 1);
    assert_eq!((got[1].as_str(), got[KEPT].as_str()), ("-Read f59.rs", "-Read f54.rs"));
    // Then only what is added, and the state is as if nothing was read back.
    let mut f = follow(Kind::Claude, &log);
    let before = f.track.clone();
    log += &tool_use(200.0, "z", "Read", r#"{"file_path":"/z.rs"}"#);
    let mut c = Cursor::new(log.as_bytes());
    f.update(&mut c, log.len() as u64).unwrap();
    assert_eq!(steps(&f.track, f.feed.as_ref().unwrap(), Mood::Working).0[0].what, "z.rs");
    assert!(before.last() < f.track.last() && f.track.began() == before.began());
    // Without the page, no actions are kept at all.
    let mut quiet = Follow::new(Kind::Claude);
    quiet.update(&mut c, log.len() as u64).unwrap();
    assert!(quiet.feed.is_none() && quiet.track == f.track);
}

#[test]
fn a_compacted_conversation_goes_on() {
    let compact = format!("{{\"type\":\"system\",\"subtype\":\"compact_boundary\",\"timestamp\":\"{}\",\"content\":\"SAMPLE\"}}\n", stamp(3.0));
    let log = prompt(0.0) + &tool_use(1.0, "a", "Read", r#"{"file_path":"/a.rs"}"#) + &result(2.0, "a", false, "") + &compact + &claude(3.0, "user", "\"SAMPLE SUMMARY\"", ",\"isCompactSummary\":true");
    assert_eq!(says(Kind::Claude, &log), ["+Thinking", "-Shortened its memory", "-Read a.rs"]);
}

#[test]
fn codexs_calls_and_what_it_says_it_did() {
    let shell = |cmd: &str| format!(r#"{{"type":"function_call","name":"shell","call_id":"a","arguments":"{{\"command\":[\"bash\",\"-lc\",\"{cmd}\"]}}"}}"#);
    let start = codex(0.0, "event_msg", r#"{"type":"task_started"}"#);
    assert_eq!(says(Kind::Codex, &(start.clone() + &codex(1.0, "response_item", &shell("cargo build --all")))), ["+Running cargo build"]);
    let patch = r#"{"type":"custom_tool_call","name":"apply_patch","call_id":"p","input":"*** Begin Patch\n*** Update File: src/a.rs\n@@\n-x\n+y\n+z\n*** Add File: src/b.rs\n+n\n*** End Patch"}"#;
    assert_eq!(says(Kind::Codex, &(start.clone() + &codex(1.0, "response_item", patch))), ["+Editing a.rs and 1 more +3 -1"]);
    // A script: only the one tool it names; what it did comes as items.
    let script = |code: &str| codex(1.0, "response_item", &format!(r#"{{"type":"custom_tool_call","name":"exec","call_id":"s","input":"{code}"}}"#));
    assert_eq!(says(Kind::Codex, &(start.clone() + &script("await tools.web__run({q:'SAMPLE'})"))), ["+Searching the web"]);
    let mut log = start + &script("await run(load('SAMPLE'))('SAMPLE')");
    assert_eq!(says(Kind::Codex, &log), ["+Running a script"]);
    log += &codex(4.0, "event_msg", &format!(r#"{{"type":"item_completed","started_at_ms":{},"item":{{"type":"CommandExecution","id":"i1","command":["powershell.exe","-NoProfile","-Command","git status"],"parsed_cmd":[{{"type":"unknown","cmd":"SAMPLE"}}],"aggregated_output":"SAMPLE","exit_code":1,"status":"completed"}}}}"#, (T0 + 2.0) * 1000.0));
    log += &codex(5.0, "event_msg", r#"{"type":"item_completed","item":{"type":"FileChange","id":"i2","status":"completed","changes":{"C:\\code\\a.rs":{"type":"update","unified_diff":"@@ -1 +1,2 @@\n-x\n+y\n+z"}}}}"#);
    log += &codex(6.0, "response_item", r#"{"type":"custom_tool_call_output","call_id":"s","output":"SAMPLE"}"#);
    assert_eq!(says(Kind::Codex, &log), ["+Thinking", "-Edited a.rs +2 -1", "!Ran git status"]);
    log += &codex(7.0, "response_item", r#"{"type":"message","role":"assistant","content":[{"text":"SAMPLE"}]}"#);
    assert_eq!(says(Kind::Codex, &log)[0], "+Writing the answer");
}

#[test]
fn no_text_of_the_conversation_is_kept() {
    let log = prompt(0.0)
        + &block(1.0, "thinking")
        + &block(2.0, "text")
        + &tool_use(3.0, "a", "Write", r#"{"file_path":"/a.rs","content":"SAMPLE"}"#)
        + &result(4.0, "a", false, ",\"toolUseResult\":{\"originalFile\":\"SAMPLE\"}")
        + &tool_use(5.0, "b", "Bash", r#"{"command":"deploy --name SAMPLE 'SAMPLE' && echo SAMPLE"}"#)
        + &tool_use(6.0, "c", "Edit", r#"{"file_path":"/b.rs","old_string":"SAMPLE","new_string":"SAMPLE\nSAMPLE"}"#)
        + &tool_use(7.0, "d", "mcp__mail__send", r#"{"body":"SAMPLE"}"#);
    let f = follow(Kind::Claude, &log);
    assert!(!format!("{:?}", f.feed).contains("SAMPLE"), "{:?}", f.feed);
}

#[test]
fn subagents_have_names() {
    let who = claude_sub(br#"{"agentType":"plugin:code-reviewer","description":"Check the token=abc parser","finished":true}"#).unwrap();
    assert_eq!(who, Who { kind: "Code reviewer".into(), about: "Check the token=••• parser".into(), finished: true });
    assert_eq!(claude_folder(&[b"{\"type\":\"mode\"}\nnot a row\n".as_slice(), prompt(0.0).as_bytes()].concat()).as_deref(), Some("C:\\code\\kite"));
    assert_eq!(claude_sub(br#"{"agentType":"general-purpose"}"#).unwrap(), Who::default());
    let (cwd, who) = codex_who(br#"{"type":"session_meta","payload":{"id":"a","cwd":"/code/kite","source":{"subagent":{"thread_spawn":{"agent_role":"explorer","agent_nickname":"Ada"}}},"base_instructions":{"text":"SAMPLE"}}}"#).unwrap();
    assert_eq!((cwd.as_str(), who.kind.as_str(), who.about.as_str()), ("/code/kite", "Explorer", "Ada"));
    assert_eq!(codex_who(br#"{"payload":{"cwd":"/x","source":{"subagent":{"other":"guardian"}}}}"#).unwrap().1.kind, "Approval check");
    assert_eq!(codex_who(br#"{"payload":{"cwd":"/x","source":"cli"}}"#).unwrap().1, Who::default());
}

#[test]
fn lines_are_compared_not_just_counted() {
    assert_eq!(changed("a\nb\nc", "a\nb\nc"), (0, 0));
    assert_eq!(changed("", "a\nb"), (2, 0));
    assert_eq!(changed("a\nb\nc\nd", "b\nx\nd\ne"), (2, 2));
}
