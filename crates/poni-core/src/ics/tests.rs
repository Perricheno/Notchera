//! Invented calendars only.

use super::*;

/// A PC in Astana: five hours east, no summer time.
struct Pc(i32);

impl Zones for Pc {
    fn pc_offset(&self, _utc: i64) -> i32 {
        self.0 * 3600
    }
    fn named_to_utc(&self, name: &str, wall: i64) -> Option<i64> {
        (name == "W. Europe Standard Time").then_some(wall - 3600)
    }
}

const UTC: Pc = Pc(0);

fn day(s: &str) -> i64 {
    crate::agenda::day_num(s).expect("a date")
}

fn file(body: &str) -> Vec<u8> {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}\r\nEND:VCALENDAR\r\n", body.trim().replace('\n', "\r\n")).into_bytes()
}

fn vevent(lines: &str) -> String {
    format!("BEGIN:VEVENT\nUID:u1\nSUMMARY:Sync\n{}\nEND:VEVENT", lines.trim())
}

fn run(body: &str, from: &str, to: &str, z: &dyn Zones) -> Vec<Event> {
    parse(&file(body)).expect("a calendar").events(day(from), day(to), z)
}

fn starts(body: &str, from: &str, to: &str) -> Vec<String> {
    run(body, from, to, &UTC).into_iter().map(|e| e.start).collect()
}

/// The dates of a 09:00 UTC event with these extra lines.
fn dates(first: &str, lines: &str, from: &str, to: &str) -> Vec<String> {
    starts(&vevent(&format!("DTSTART:{first}T090000Z\nDTEND:{first}T100000Z\n{lines}")), from, to).iter().map(|s| s[..10].to_string()).collect()
}

const BERLIN: &str = "BEGIN:VTIMEZONE
TZID:Europe/Berlin
BEGIN:DAYLIGHT
TZOFFSETFROM:+0100
TZOFFSETTO:+0200
DTSTART:19700329T020000
RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU
END:DAYLIGHT
BEGIN:STANDARD
TZOFFSETFROM:+0200
TZOFFSETTO:+0100
DTSTART:19701025T030000
RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU
END:STANDARD
END:VTIMEZONE";

#[test]
fn folded_lines_escapes_and_alarms() {
    let body = "X-WR-CALNAME:Work\\, home\nBEGIN:VEVENT\nUID:a\nSUMMARY:Plan\\, review\\; part\\\\two\\nnow and a very long ta\n il that was folded\nDTSTART:20261229T090000Z\nDTEND:20261229T093000Z\nBEGIN:VALARM\nSUMMARY:not the title\nDESCRIPTION:https://zoom.us/j/999\nEND:VALARM\nEND:VEVENT";
    let cal = parse(&file(body)).unwrap();
    assert_eq!(cal.name.as_deref(), Some("Work, home"));
    let e = &cal.events(day("2026-12-29"), day("2026-12-30"), &UTC)[0];
    assert_eq!(e.title, "Plan, review; part\\two now and a very long tail that was folded");
    assert_eq!((e.start.as_str(), e.end.as_str()), ("2026-12-29 09:00", "2026-12-29 09:30"));
    assert_eq!(e.join, None);
}

#[test]
fn a_fold_inside_a_letter() {
    let mut data = b"BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nSUMMARY:\xd0".to_vec();
    data.extend_from_slice(b"\r\n \x9a\r\nDTSTART:20261229T090000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
    assert_eq!(parse(&data).unwrap().events(day("2026-12-29"), day("2026-12-30"), &UTC)[0].title, "\u{41a}");
}

#[test]
fn all_day_multi_day_and_duration() {
    let body = format!(
        "{}\n{}\n{}",
        vevent("DTSTART;VALUE=DATE:20261230\nDTEND;VALUE=DATE:20270102"),
        vevent("DTSTART;VALUE=DATE:20261229"),
        vevent("DTSTART:20261228T220000Z\nDURATION:P1DT2H30M"),
    );
    let e = run(&body, "2026-12-29", "2027-01-05", &UTC);
    let got: Vec<_> = e.iter().map(|e| (e.start.as_str(), e.end.as_str(), e.all_day)).collect();
    assert_eq!(got, vec![("2026-12-28 22:00", "2026-12-30 00:30", false), ("2026-12-29", "2026-12-30", true), ("2026-12-30", "2027-01-02", true)]);
    // A long one that began before the window is still in it.
    assert_eq!(starts(&vevent("DTSTART;VALUE=DATE:20261201\nDTEND;VALUE=DATE:20270201"), "2026-12-29", "2026-12-30"), vec!["2026-12-01"]);
    // One that ended at the window's first midnight is not.
    assert!(starts(&vevent("DTSTART:20261228T230000Z\nDTEND:20261229T000000Z"), "2026-12-29", "2026-12-30").is_empty());
}

#[test]
fn zones_utc_floating_named_and_windows() {
    let astana = Pc(5);
    let at = |line: &str| run(&vevent(line), "2026-12-28", "2027-01-05", &astana)[0].start.clone();
    assert_eq!(at("DTSTART:20261229T090000Z"), "2026-12-29 14:00");
    assert_eq!(at("DTSTART:20261229T090000"), "2026-12-29 09:00");
    assert_eq!(at("DTSTART;TZID=UTC:20261229T090000"), "2026-12-29 14:00");
    assert_eq!(at("DTSTART;TZID=W. Europe Standard Time:20261229T090000"), "2026-12-29 13:00");
    // A zone nobody knows reads as the PC's own.
    assert_eq!(at("DTSTART;TZID=Mars/Olympus:20261229T090000"), "2026-12-29 09:00");
    let outlook = format!(
        "BEGIN:VTIMEZONE\nTZID:\"Custom\"\nBEGIN:STANDARD\nDTSTART:16010101T000000\nTZOFFSETFROM:+0300\nTZOFFSETTO:+0300\nEND:STANDARD\nEND:VTIMEZONE\n{}",
        vevent("DTSTART;TZID=\"Custom\":20261229T090000")
    );
    // The quotes belong to the parameter, not the name.
    assert_eq!(run(&outlook.replace("TZID:\"Custom\"", "TZID:Custom"), "2026-12-29", "2026-12-30", &UTC)[0].start, "2026-12-29 06:00");
}

#[test]
fn daylight_saving_keeps_the_wall_time() {
    // Weekly 09:00 Berlin across the change on 28 March 2027.
    let body = format!("{BERLIN}\n{}", vevent("DTSTART;TZID=Europe/Berlin:20270322T090000\nDTEND;TZID=Europe/Berlin:20270322T100000\nRRULE:FREQ=WEEKLY;COUNT=3"));
    assert_eq!(starts(&body, "2027-03-01", "2027-05-01"), vec!["2027-03-22 08:00", "2027-03-29 07:00", "2027-04-05 07:00"]);
    // 02:30 doesn't exist that night: the offset from before the jump.
    let gap = format!("{BERLIN}\n{}", vevent("DTSTART;TZID=Europe/Berlin:20270328T023000"));
    assert_eq!(starts(&gap, "2027-03-28", "2027-03-29"), vec!["2027-03-28 01:30"]);
    // 02:30 happens twice on 31 October: the first time.
    let twice = format!("{BERLIN}\n{}", vevent("DTSTART;TZID=Europe/Berlin:20271031T023000"));
    assert_eq!(starts(&twice, "2027-10-31", "2027-11-01"), vec!["2027-10-31 00:30"]);
}

#[test]
fn a_zone_that_stopped_changing_keeps_its_last_offset() {
    let body = format!(
        "BEGIN:VTIMEZONE\nTZID:Old\nBEGIN:STANDARD\nDTSTART:19701025T030000\nTZOFFSETFROM:+0400\nTZOFFSETTO:+0300\nRRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU;UNTIL=20101031T000000Z\nEND:STANDARD\nBEGIN:DAYLIGHT\nDTSTART:19700329T020000\nTZOFFSETFROM:+0300\nTZOFFSETTO:+0400\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU;UNTIL=20100328T000000Z\nEND:DAYLIGHT\nEND:VTIMEZONE\n{}",
        vevent("DTSTART;TZID=Old:20261229T090000")
    );
    assert_eq!(starts(&body, "2026-12-29", "2026-12-30"), vec!["2026-12-29 06:00"]);
}

#[test]
fn daily_and_weekly() {
    assert_eq!(dates("20261229", "RRULE:FREQ=DAILY;INTERVAL=3;COUNT=3", "2026-12-01", "2027-02-01"), ["2026-12-29", "2027-01-01", "2027-01-04"]);
    assert_eq!(dates("20261229", "RRULE:FREQ=DAILY;UNTIL=20261231T090000Z", "2026-12-01", "2027-02-01"), ["2026-12-29", "2026-12-30", "2026-12-31"]);
    assert_eq!(dates("20261229", "RRULE:FREQ=WEEKLY;BYDAY=TU,TH;COUNT=4", "2026-12-01", "2027-02-01"), ["2026-12-29", "2026-12-31", "2027-01-05", "2027-01-07"]);
    // RFC 5545's WKST example.
    assert_eq!(dates("19970805", "RRULE:FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO", "1997-08-01", "1997-10-01"), ["1997-08-05", "1997-08-10", "1997-08-19", "1997-08-24"]);
    assert_eq!(dates("19970805", "RRULE:FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU", "1997-08-01", "1997-10-01"), ["1997-08-05", "1997-08-17", "1997-08-19", "1997-08-31"]);
    // Started years ago, no end: only the window is made.
    assert_eq!(dates("20100105", "RRULE:FREQ=WEEKLY;BYDAY=TU", "2026-12-29", "2027-01-06"), ["2026-12-29", "2027-01-05"]);
    // A COUNT that ran out long ago leaves nothing.
    assert!(dates("20100105", "RRULE:FREQ=DAILY;COUNT=10", "2026-12-29", "2027-01-06").is_empty());
}

#[test]
fn monthly() {
    let year = |first: &str, rule: &str| dates(first, rule, "2026-12-01", "2027-07-01");
    // The 31st only where there is one.
    assert_eq!(year("20261231", "RRULE:FREQ=MONTHLY;COUNT=3"), ["2026-12-31", "2027-01-31", "2027-03-31"]);
    assert_eq!(year("20261231", "RRULE:FREQ=MONTHLY;BYMONTHDAY=-1;COUNT=3"), ["2026-12-31", "2027-01-31", "2027-02-28"]);
    assert_eq!(year("20261208", "RRULE:FREQ=MONTHLY;BYDAY=2TU;COUNT=3"), ["2026-12-08", "2027-01-12", "2027-02-09"]);
    assert_eq!(year("20261225", "RRULE:FREQ=MONTHLY;BYDAY=-1FR;COUNT=3"), ["2026-12-25", "2027-01-29", "2027-02-26"]);
    // Last weekday of the month.
    assert_eq!(year("20261231", "RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=3"), ["2026-12-31", "2027-01-29", "2027-02-26"]);
    // Friday the 13th.
    assert_eq!(dates("20261113", "RRULE:FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13", "2027-01-01", "2028-01-01"), ["2027-08-13"]);
    assert_eq!(year("20261215", "RRULE:FREQ=MONTHLY;INTERVAL=3;BYMONTHDAY=15"), ["2026-12-15", "2027-03-15", "2027-06-15"]);
}

#[test]
fn an_ordinal_weekday_holds_beside_a_day_of_the_month() {
    // The 1st of the month, when it is the month's first Monday: not the 15th,
    // the third.
    let got = dates("20270201", "RRULE:FREQ=MONTHLY;BYDAY=1MO;BYMONTHDAY=1,15;COUNT=3", "2027-02-01", "2027-12-31");
    assert_eq!(got, ["2027-02-01", "2027-03-01", "2027-11-01"]);
}

#[test]
fn yearly() {
    let long = |first: &str, rule: &str| dates(first, rule, "2024-01-01", "2033-01-01");
    assert_eq!(long("20240229", "RRULE:FREQ=YEARLY"), ["2024-02-29", "2028-02-29", "2032-02-29"]);
    assert_eq!(long("20241128", "RRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=4TH;COUNT=3"), ["2024-11-28", "2025-11-27", "2026-11-26"]);
    assert_eq!(long("20240310", "RRULE:FREQ=YEARLY;INTERVAL=4;BYMONTH=3;BYMONTHDAY=10"), ["2024-03-10", "2028-03-10", "2032-03-10"]);
    assert_eq!(dates("19700101", "RRULE:FREQ=YEARLY", "2026-12-29", "2027-01-06"), ["2027-01-01"]);
}

#[test]
fn rules_not_expanded_show_once_and_never_hang() {
    assert_eq!(dates("20261229", "RRULE:FREQ=HOURLY", "2026-12-01", "2027-02-01"), ["2026-12-29"]);
    assert_eq!(dates("20261229", "RRULE:FREQ=YEARLY;BYWEEKNO=3", "2026-12-01", "2027-02-01"), ["2026-12-29"]);
    assert_eq!(dates("20261229", "RRULE:FREQ=DAILY;INTERVAL=0", "2026-12-01", "2027-02-01"), ["2026-12-29"]);
    // A date that never comes, with a count to make it walk.
    assert_eq!(dates("20261229", "RRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30;COUNT=5", "2026-12-01", "2027-02-01"), ["2026-12-29"]);
    assert_eq!(dates("20261229", "RRULE:FREQ=MONTHLY;BYDAY=é;COUNT=5", "2026-12-01", "2027-02-01"), ["2026-12-29"]);
}

#[test]
fn exdates_rdates_changes_and_cancellations() {
    let series = "BEGIN:VEVENT\nUID:s\nSUMMARY:Standup\nDTSTART:20261229T090000Z\nDTEND:20261229T091500Z\nRRULE:FREQ=DAILY;COUNT=5\nEXDATE:20261230T090000Z\nRDATE:20270110T090000Z\nEND:VEVENT";
    let moved = "BEGIN:VEVENT\nUID:s\nSUMMARY:Standup (late)\nRECURRENCE-ID:20261231T090000Z\nDTSTART:20261231T110000Z\nDTEND:20261231T111500Z\nEND:VEVENT";
    let gone = "BEGIN:VEVENT\nUID:s\nRECURRENCE-ID:20270101T090000Z\nSTATUS:CANCELLED\nEND:VEVENT";
    let other = "BEGIN:VEVENT\nUID:x\nSTATUS:CANCELLED\nDTSTART:20261229T120000Z\nEND:VEVENT";
    let e = run(&[series, moved, gone, other].join("\n"), "2026-12-29", "2027-02-01", &UTC);
    let got: Vec<_> = e.iter().map(|e| (e.start.as_str(), e.title.as_str())).collect();
    assert_eq!(got, vec![("2026-12-29 09:00", "Standup"), ("2026-12-31 11:00", "Standup (late)"), ("2027-01-02 09:00", "Standup"), ("2027-01-10 09:00", "Standup")]);
    // Outlook writes some exclusions as bare dates.
    assert_eq!(dates("20261229", "RRULE:FREQ=DAILY;COUNT=3\nEXDATE;VALUE=DATE:20261230", "2026-12-01", "2027-02-01"), ["2026-12-29", "2026-12-31"]);
    // All-day series with an exclusion.
    let all = vevent("DTSTART;VALUE=DATE:20261229\nRRULE:FREQ=WEEKLY;COUNT=3\nEXDATE;VALUE=DATE:20270105");
    assert_eq!(starts(&all, "2026-12-01", "2027-02-01"), ["2026-12-29", "2027-01-12"]);
}

#[test]
fn only_meeting_links_get_through() {
    let e = |lines: &str| run(&vevent(&format!("DTSTART:20261229T090000Z\n{lines}")), "2026-12-29", "2026-12-30", &UTC)[0].clone();
    let got = e("LOCATION:Room 4\nDESCRIPTION:Docs https://example.test/x then <https://meet.google.com/abc-defg>.");
    assert_eq!((got.place.as_deref(), got.join.as_deref()), (Some("Room 4"), Some("https://meet.google.com/abc-defg")));
    let got = e("DESCRIPTION:https://zoom.us/j/1\nX-GOOGLE-CONFERENCE:https://meet.google.com/x\nURL:https://example.test/e");
    assert_eq!((got.join.as_deref(), got.link), (Some("https://meet.google.com/x"), None));
    let got = e("LOCATION:https://acme.zoom.us/j/5");
    assert_eq!((got.place, got.join.as_deref()), (None, Some("https://acme.zoom.us/j/5")));
    assert_eq!(e("DESCRIPTION:javascript:alert(1) file:///c:/x http://zoom.us/j/1").join, None);
}

#[test]
fn hostile_files() {
    assert!(parse(b"<html>Sign in</html>").is_none());
    assert!(parse(b"").is_none());
    // Unbalanced, truncated and nonsense values.
    let junk = "BEGIN:VEVENT\nDTSTART:99999999T999999Z\nEND:VEVENT\nEND:VALARM\nBEGIN:VEVENT\nDTSTART:20261301\nEND:VEVENT\nBEGIN:VEVENT\nDTSTART;TZID=:20261229T090000\nDURATION:P99999999999999999999D\nRRULE:FREQ=DAILY;INTERVAL=99999999999\nEND:VEVENT\nBEGIN:VEVENT";
    assert_eq!(starts(junk, "2026-12-29", "2026-12-30"), ["2026-12-29 09:00"]);
    // Direction overrides and control characters leave the title.
    let e = run(&vevent("DTSTART:20261229T090000Z\nSUMMARY:a\u{202e}b\u{7}c"), "2026-12-29", "2026-12-30", &UTC);
    assert_eq!(e[0].title, "ab c");
    // Many endless series: the result is capped.
    let many: Vec<String> = (0..200).map(|i| format!("BEGIN:VEVENT\nUID:{i}\nDTSTART:20000101T090000Z\nRRULE:FREQ=DAILY\nEND:VEVENT")).collect();
    assert_eq!(starts(&many.join("\n"), "2026-12-01", "2027-02-01").len(), MAX_OUT);
}

#[test]
fn what_the_today_page_makes_of_it() {
    let body = vevent("DTSTART:20261229T100000Z\nDTEND:20261229T110000Z\nX-GOOGLE-CONFERENCE:https://meet.google.com/abc");
    let events = run(&body, "2026-12-29", "2027-02-02", &UTC);
    let items = crate::planner::day_items(&events, &[], day("2026-12-29"));
    assert!(crate::planner::focus(&items, 10 * 60 + 15).is_some_and(|(_, on, _)| on));
    assert_eq!((items[0].title.as_str(), items[0].join.as_deref()), ("Sync", Some("https://meet.google.com/abc")));
}

#[test]
fn notes_are_plain_lines() {
    let e = |lines: &str| run(&vevent(&format!("DTSTART:20261229T090000Z\n{lines}")), "2026-12-29", "2026-12-30", &UTC)[0].clone();
    let got = e("DESCRIPTION:<p>Bring the <b>mock-ups</b>.</p><br>\\nRoom &amp\\; coffee\\, 2 < 3");
    assert_eq!(got.description.as_deref(), Some("Bring the mock-ups.\nRoom & coffee, 2 < 3"));
    assert_eq!(e("SUMMARY:x").description, None);
    let long = format!("DESCRIPTION:{}", "a ".repeat(3000));
    assert_eq!(e(&long).description.map(|d| d.chars().count()), Some(super::MAX_NOTES));
}
