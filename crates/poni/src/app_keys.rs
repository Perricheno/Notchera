//! The island's keyboard beyond text fields: the Terminal page's keys, Left
//! and Right to step through pages, and the small services that follow what
//! the island shows.

use super::*;

/// Hotkey ids on the helper window (1 and 2 are the peek and script keys).
const HOTKEY_PREV: i32 = 3;
const HOTKEY_NEXT: i32 = 4;

impl App {
    /// The terminal has the keyboard.
    fn term_focused(&self) -> bool {
        terminal_keys(self.expanded, self.st.page, self.input.focused == Some(wid(pages::terminal::VIEW_ID)))
    }

    /// A UTF-16 unit of `WM_CHAR` as a character, once it has both halves.
    pub(super) fn decode_char(&mut self, u: u32) -> Option<char> {
        if (0xD800..0xDC00).contains(&u) {
            self.high_surrogate = Some(u as u16);
            None
        } else if (0xDC00..0xE000).contains(&u) {
            self.high_surrogate.take().and_then(|h| char::decode_utf16([h, u as u16]).next().and_then(|r| r.ok()))
        } else {
            self.high_surrogate = None;
            char::from_u32(u)
        }
    }

    /// Keys while the terminal has the keyboard: all of them are its own
    /// (Esc, Tab, arrows, Ctrl+C), except Alt+F4. `Some` = handled here
    /// (`Some(None)`: by Windows' default).
    pub(super) fn terminal_message(&mut self, msg: u32, wp: WPARAM) -> Option<Option<LRESULT>> {
        if !matches!(msg, WM_CHAR | WM_KEYDOWN | WM_SYSKEYDOWN | WM_SYSCHAR | WM_SYSCOMMAND) || !self.term_focused() {
            return None;
        }
        match msg {
            WM_CHAR => {
                if let Some(c) = self.decode_char(wp.0 as u32) {
                    services::terminal::on_char(c);
                    self.request_frame();
                }
            }
            // Alt+letter the terminal didn't take: no menu, no beep.
            WM_SYSCHAR => {}
            // Alt or F10 alone would put the window into its (absent) menu.
            WM_SYSCOMMAND if (wp.0 & 0xFFF0) == SC_KEYMENU as usize => {}
            WM_SYSCOMMAND => return None,
            _ => {
                let held = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
                let (vk, ctrl, shift, alt) = (wp.0 as u16, held(VK_CONTROL), held(VK_SHIFT), held(VK_MENU));
                if alt && vk == VK_F4.0 {
                    return Some(None);
                }
                if services::terminal::on_key(vk, ctrl, shift, alt) {
                    // The character this key also made is already queued
                    // (TranslateMessage ran first): it was dealt with.
                    let mut m = MSG::default();
                    let ch = if msg == WM_SYSKEYDOWN { WM_SYSCHAR } else { WM_CHAR };
                    while unsafe { PeekMessageW(&mut m, self.hwnd, ch, ch, PM_REMOVE) }.as_bool() {}
                }
                self.request_frame();
            }
        }
        Some(Some(LRESULT(0)))
    }

    /// Left and Right are Poni's only while the island is open under the
    /// pointer (or in use by touch) and nothing on it takes the keyboard. The
    /// island never has the keyboard focus otherwise, so these are global
    /// shortcuts, given back the moment any of that ends.
    fn arrows_wanted(&self) -> bool {
        self.selftest.is_none()
            && self.expanded
            && (self.hovering || self.touch_holds())
            && !self.menu_open
            && !self.text_focus
            && self.input.focused.is_none()
            && !self.locked
            && !self.display_off
            && !self.fullscreen_hidden
    }

    pub(super) fn set_arrows(&mut self, on: bool) {
        if on == self.arrows {
            return;
        }
        self.arrows = on;
        for (id, vk) in [(HOTKEY_PREV, VK_LEFT), (HOTKEY_NEXT, VK_RIGHT)] {
            unsafe {
                if on {
                    if let Err(e) = RegisterHotKey(self.helper, id, MOD_NOREPEAT, u32::from(vk.0)) {
                        pwarn!("arrow keys are taken ({e})");
                    }
                } else {
                    let _ = UnregisterHotKey(self.helper, id);
                }
            }
        }
    }

    /// `WM_HOTKEY`: true when it was one of the arrows.
    pub(super) fn arrow_hotkey(&mut self, id: usize) -> bool {
        let forward = match id as i32 {
            HOTKEY_PREV => false,
            HOTKEY_NEXT => true,
            _ => return false,
        };
        // A press already queued when the arrows were given back does nothing.
        if self.arrows_wanted() {
            self.set_page(pages::step_tab(self.st.page, &self.st, forward));
            self.request_frame();
        }
        true
    }

    /// After every message: the arrows, the Control page's worker and the
    /// screen time follow what the island shows and whether anyone is there.
    /// Only comparisons, unless something changed.
    pub(super) fn after_message(&mut self) {
        // Some things change the page by themselves (a transfer, a notice):
        // a terminal no longer on screen lets go of the keyboard.
        if self.input.focused == Some(wid(pages::terminal::VIEW_ID)) && !self.term_focused() {
            self.blur_text();
        }
        let wanted = self.arrows_wanted();
        self.set_arrows(wanted);
        if self.selftest.is_some() {
            return;
        }
        let away = self.locked || self.display_off || self.st.power.saver;
        if away != self.away {
            self.away = away;
            services::screentime::set_away(away);
        }
        let quick = self.mode == Mode::Expanded(PageKind::Control) && self.expanded && !away && !self.fullscreen_hidden;
        if quick != self.quick_open {
            self.quick_open = quick;
            if quick {
                services::quick::opened();
            } else {
                services::quick::closed();
            }
        }
    }

    /// The app is closing (or Windows is signing out).
    pub(super) fn stop_helpers(&mut self) {
        if self.selftest.is_some() {
            return;
        }
        self.quick_open = false;
        // Ends the Control page's worker and lets go of "keep awake".
        services::quick::shutdown();
        services::terminal::shutdown();
        services::screentime::stop();
        services::cliphistory::stop();
    }
}

/// Keys go to the shell only while its page is what the island shows.
fn terminal_keys(expanded: bool, page: PageKind, focused: bool) -> bool {
    focused && expanded && page == PageKind::Terminal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_terminal_off_screen_gets_no_keys() {
        assert!(terminal_keys(true, PageKind::Terminal, true));
        assert!(!terminal_keys(true, PageKind::Shelf, true), "a transfer switched the page");
        assert!(!terminal_keys(false, PageKind::Terminal, true), "the island closed");
        assert!(!terminal_keys(true, PageKind::Terminal, false));
    }
}
