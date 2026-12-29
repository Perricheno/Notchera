//! Calendar links' commands and timing (`pages::calendars`,
//! `services::calendars`). A child of `app`.
//!
//! With no calendar added nothing here runs. With some, they are read every
//! half hour while someone is at the PC: the minute, power and unlock messages
//! the app already gets call [`App::calendars_tick`].

use super::App;
use crate::ui::{Input, KeyInput};
use windows::Win32::Foundation::{HWND, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_RETURN, VK_RIGHT, VK_V};
use windows::Win32::UI::WindowsAndMessaging::WM_CHAR;
use crate::pages::calendars::{CalRow, CalendarCmd};
use crate::services::{self, calendars};
use poni_core::agenda::Event;
use poni_core::callink::{self, Link};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct State {
    links: Vec<Link>,
    /// Next read (unix seconds) and failures in a row, per calendar.
    due: HashMap<u32, (i64, u32)>,
    busy: HashSet<u32>,
    events: HashMap<u32, Vec<Event>>,
    /// The day the events were worked out from.
    day: i64,
    /// The day of each calendar's last answer from its server.
    heard: HashMap<u32, i64>,
}

const NAME: &str = "Calendar";

fn today() -> i64 {
    let t = crate::clock::local_now();
    poni_core::datetime::days_from_civil(t.year, t.month, t.day)
}

/// A key for the name field with the cursor in it, in the Settings window.
pub(super) fn settings_key(input: &mut Input, hwnd: HWND, msg: u32, wp: WPARAM) {
    if msg == WM_CHAR {
        input.keys.extend(char::from_u32(wp.0 as u32).filter(|c| !c.is_control()).map(KeyInput::Char));
        return;
    }
    let key = match VIRTUAL_KEY(wp.0 as u16) {
        VK_BACK => KeyInput::Backspace,
        VK_DELETE => KeyInput::Delete,
        VK_RETURN => KeyInput::Enter,
        VK_ESCAPE => KeyInput::Escape,
        VK_LEFT => KeyInput::Left,
        VK_RIGHT => KeyInput::Right,
        VK_HOME => KeyInput::Home,
        VK_END => KeyInput::End,
        VK_V if unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 => {
            let text = services::clipboard::read_text(hwnd).unwrap_or_default();
            input.keys.extend(text.chars().filter(|c| !c.is_control()).take(60).map(KeyInput::Char));
            return;
        }
        _ => return,
    };
    // Enter and Escape leave the field; the next Escape closes the window.
    if matches!(key, KeyInput::Enter | KeyInput::Escape) {
        input.focused = None;
    } else {
        input.keys.push(key);
    }
}

impl App {
    pub(super) fn settings_dirty(&mut self) {
        if let Some(w) = self.settings_win.as_mut() {
            w.view.dirty = true;
        }
        self.request_frame();
    }
    /// At launch: the calendars show from the copies on disk at once, and are
    /// read again straight after.
    pub(super) fn calendars_start(&mut self) {
        self.calendars.links = calendars::load_links();
        self.calendars_rows();
        self.calendars.day = today();
        let links = self.calendars.links.clone();
        if !links.is_empty() {
            self.calendars_read(links.clone(), false);
            self.calendars_read(links, true);
        }
    }

    pub(super) fn calendars_tick(&mut self) {
        let c = &self.calendars;
        if c.links.is_empty() || self.selftest.is_some() || self.locked || self.display_off || self.st.power.saver {
            return;
        }
        if c.day != today() {
            self.calendars.day = today();
            self.calendars_read(self.calendars.links.clone(), false);
        }
        let now = crate::clock::unix_now();
        let c = &self.calendars;
        let due: Vec<Link> = c.links.iter().filter(|l| !c.busy.contains(&l.id) && c.due.get(&l.id).is_none_or(|(at, _)| *at <= now)).cloned().collect();
        if !due.is_empty() {
            self.calendars_read(due, true);
        }
    }

    fn calendars_read(&mut self, links: Vec<Link>, network: bool) {
        if network {
            self.calendars.busy.extend(links.iter().map(|l| l.id));
            for row in &mut self.st.calendars.rows {
                row.busy |= links.iter().any(|l| l.id == row.id);
            }
        }
        calendars::read(links, network, today(), self.sink.clone());
    }

    /// The rows Settings shows, keeping what is known about each.
    fn calendars_rows(&mut self) {
        let mut old: HashMap<u32, CalRow> = self.st.calendars.rows.drain(..).map(|r| (r.id, r)).collect();
        self.st.calendars.rows = self
            .calendars
            .links
            .iter()
            .map(|l| {
                let row = old.remove(&l.id).unwrap_or(CalRow { id: l.id, name: String::new(), colour: 0, masked: callink::mask(&l.url), updated: None, error: None, busy: false, events: 0 });
                CalRow { name: l.name.clone(), colour: l.colour, ..row }
            })
            .collect();
    }

    /// Every calendar's events in one list, for the Today page.
    fn calendars_merge(&mut self) {
        let mut all: Vec<Event> = self.calendars.links.iter().filter_map(|l| self.calendars.events.get(&l.id)).flatten().cloned().collect();
        all.sort_by(|a, b| a.start.cmp(&b.start));
        self.st.calendars.events = all.clone();
        // The Today page: its empty state while no calendar is linked.
        let linked = !self.calendars.links.is_empty();
        self.calendar_events(linked.then_some(all));
    }

    fn calendars_save(&mut self) {
        if let Err(e) = calendars::save_links(&self.calendars.links) {
            crate::pwarn!("calendars: could not save ({e})");
            self.st.calendars.note = Some("Windows couldn't save the calendar list.".into());
        }
    }

    pub(super) fn calendar_cmd(&mut self, cmd: CalendarCmd) {
        self.st.calendars.note = None;
        match cmd {
            CalendarCmd::Paste => self.calendar_add(),
            CalendarCmd::Remove(id) => {
                self.calendars.links.retain(|l| l.id != id);
                self.calendars.events.remove(&id);
                self.calendars.due.remove(&id);
                calendars::forget(id);
                self.calendars_save();
                self.calendars_rows();
                self.calendars_merge();
            }
            CalendarCmd::Refresh => {
                let links: Vec<Link> = self.calendars.links.iter().filter(|l| !self.calendars.busy.contains(&l.id)).cloned().collect();
                if !links.is_empty() {
                    self.calendars_read(links, true);
                }
            }
            CalendarCmd::Rename(id, name) => {
                if let Some(l) = self.calendars.links.iter_mut().find(|l| l.id == id) {
                    l.name = name;
                    self.calendars_save();
                }
            }
            CalendarCmd::Recolour(id) => {
                if let Some(l) = self.calendars.links.iter_mut().find(|l| l.id == id) {
                    l.colour = (l.colour + 1) % crate::pages::calendars::COLOURS.len() as u8;
                    self.calendars_save();
                    self.calendars_rows();
                }
            }
        }
        self.settings_dirty();
    }

    fn calendar_add(&mut self) {
        // A private address: whoever has it can read the calendar.
        let url = match services::clipboard::paste_secret(self.hwnd, callink::normalize) {
            Ok(url) => url,
            Err(why) => {
                self.st.calendars.note = Some(why.into());
                return;
            }
        };
        if self.calendars.links.iter().any(|l| l.url == url) {
            self.st.calendars.note = Some("That calendar is already added.".into());
            return;
        }
        if self.calendars.links.len() >= callink::MAX_LINKS {
            self.st.calendars.note = Some("Twelve calendars are the most. Remove one first.".into());
            return;
        }
        // Never a number used before: a removed calendar's late answer must
        // not land on a new one.
        let mut id = crate::clock::unix_now() as u32;
        while self.calendars.links.iter().any(|l| l.id == id) {
            id = id.wrapping_add(1);
        }
        let link = Link { id, name: NAME.into(), colour: (self.calendars.links.len() % crate::pages::calendars::COLOURS.len()) as u8, url };
        self.calendars.links.push(link.clone());
        self.calendars_save();
        self.calendars_rows();
        self.calendars_read(vec![link], true);
    }

    pub(super) fn calendar_done(&mut self, mut done: calendars::Done) {
        let id = done.id;
        if overtaken(done.day, done.asked, self.calendars.heard.get(&id).copied(), self.calendars.day) {
            (done.events, done.updated) = (None, None);
        } else if done.asked {
            self.calendars.heard.insert(id, done.day);
        }
        if done.asked {
            self.calendars.busy.remove(&id);
        }
        if !self.calendars.links.iter().any(|l| l.id == id) {
            calendars::forget(id);
            return;
        }
        if done.asked {
            let fails = if done.error.is_some() { self.calendars.due.get(&id).map_or(0, |(_, f)| *f) + 1 } else { 0 };
            self.calendars.due.insert(id, (crate::clock::unix_now() + callink::wait_after(fails), fails));
        }
        // The calendar's own name, until the person gives one.
        if let Some(l) = self.calendars.links.iter_mut().find(|l| l.id == id && l.name == NAME) {
            if let Some(name) = done.name {
                l.name = name.chars().take(60).collect();
                self.calendars_save();
            }
        }
        let count = done.events.as_ref().map(Vec::len);
        if let Some(events) = done.events {
            self.calendars.events.insert(id, events);
        }
        self.calendars_rows();
        if let Some(row) = self.st.calendars.rows.iter_mut().find(|r| r.id == id) {
            row.busy = self.calendars.busy.contains(&id);
            row.updated = done.updated.or(row.updated);
            if done.asked {
                row.error = done.error;
            }
            row.events = count.unwrap_or(row.events);
        }
        self.calendars_merge();
        self.settings_dirty();
        self.request_frame();
    }
}

/// Whether an answer brings events older than what is shown: of a day gone
/// by, or the copy on disk (read on a thread of its own) arriving after the
/// server's answer.
fn overtaken(day: i64, asked: bool, heard: Option<i64>, today: i64) -> bool {
    day < today || (!asked && heard == Some(day))
}

#[cfg(test)]
mod overtaken_tests {
    use super::overtaken;

    #[test]
    fn the_copy_on_disk_never_replaces_the_servers_answer() {
        assert!(!overtaken(10, false, None, 10), "the copy first");
        assert!(!overtaken(10, true, None, 10), "then the server");
        assert!(overtaken(10, false, Some(10), 10), "the copy came last");
        assert!(!overtaken(11, false, Some(10), 11), "a new day is worked out from the copy");
        assert!(overtaken(10, true, Some(10), 11), "yesterday's answer");
        assert!(!overtaken(11, true, Some(10), 11));
    }
}
