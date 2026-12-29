//! Reminders of the person's own calendar events (`poni_core::planner` says
//! when; a linked calendar's events get none). Looked at in every tick, like
//! Caffeine's (`last_call`).
//!
//! Costs at rest: nothing of its own. It rides each frame and the minute's
//! tick, and the app's next wake includes the next reminder's minute while it
//! is within a day ([`wake`]): no thread, timer or poll. One due while the
//! island is busy waits for it (`planner::Planner::due` says how long).

use crate::icons::Icon;
use crate::pages::calendars::COLOURS;
use crate::pages::PageKind;
use crate::state::{AppState, Notice, NoticeAction};
use poni_core::caffeine::local_minute;
use poni_core::planner::{self, OwnEvent};

/// How long the notice stays (seconds).
pub const NOTICE_S: f64 = 30.0;
/// The wake comes this long after the minute begins, so the clock it finds
/// already reads that minute.
const WAKE_AFTER_S: f64 = 0.05;
/// Further off than this, the minute's tick will ask again.
const WAKE_WITHIN_MIN: i64 = 24 * 60;

/// Puts a due reminder on the island while it is `free` (someone is at the
/// computer and the island is closed and on screen) and shows no other
/// notice, or only one that stays. True when it went up.
pub fn tick(st: &mut AppState, free: bool) -> bool {
    if st.store.planner.events.is_empty() || !free || st.notice.as_ref().is_some_and(|n| !n.stays()) {
        return false;
    }
    let now = local_minute(&st.local);
    let Some(id) = st.store.planner.due(now) else { return false };
    let Some(n) = st.store.planner.get(id).map(|e| notice(st, e, now)) else { return false };
    st.notice = Some(n);
    st.store.planner.told(id);
    st.chime();
    st.save();
    true
}

/// When the app wakes for the next reminder (mono seconds).
pub fn wake(st: &AppState) -> Option<f64> {
    let now = local_minute(&st.local);
    let at = st.store.planner.next_reminder(now).filter(|at| at - now <= WAKE_WITHIN_MIN)?;
    let secs = (at - now) as f64 * 60.0 - f64::from(st.local.second);
    (secs > 0.0).then_some(st.now + secs + WAKE_AFTER_S)
}

/// The reminder of `e` at the local minute `now`: its colour, its name, and
/// how soon; a click opens the calendar.
pub fn notice(st: &AppState, e: &OwnEvent, now: i64) -> Notice {
    let subtitle = match (e.day_num(), e.start) {
        (Some(day), Some(start)) => {
            let at = planner::clock(i32::from(start), st.settings.use_24h);
            match day * 1440 + i64::from(start) - now {
                left @ 1.. => format!("In {} \u{b7} {at}", planner::span(left as i32)),
                _ => format!("Now \u{b7} {at}"),
            }
        }
        _ => "Today".to_string(),
    };
    Notice {
        icon: Icon::Calendar,
        color: COLOURS[usize::from(e.colour) % COLOURS.len()],
        title: e.title.clone(),
        title_dim: String::new(),
        subtitle,
        until: st.now + NOTICE_S,
        action: Some(NoticeAction::OpenPage(PageKind::Today)),
        inline: None,
        reveal: None,
    }
}
