//! Touch on the island window: tap, long press (a right click), swipe across
//! the open page to the next one, swipe up and down to scroll, swipe down on
//! the closed island to open it and up on the header to close it.
//!
//! The pointer messages of a finger are taken here and not passed on, so
//! Windows makes no mouse messages of them and a tap clicks exactly once.
//! When a finger lifts, Windows reports the pointer gone; an island opened or
//! used by touch therefore stays open on its own until a press elsewhere, a
//! swipe up, or [`HOLD_S`] without touch.

use super::*;
use crate::state::Swipe;
use poni_core::fling::{land, Fling, Tracker};
use std::sync::atomic::{AtomicIsize, Ordering};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::Pointer::GetPointerType;

pub(super) const TIMER_TOUCH: usize = 12;
/// A press outside the island while it is held open by touch.
const WM_APP_OUTSIDE: u32 = WM_APP + 9;
const WM_POINTERACTIVATE_: u32 = 0x024B;
const PA_ACTIVATE_: isize = 1;
const PA_NOACTIVATE_: isize = 3;

/// How long a touched island stays open without another touch.
const HOLD_S: u32 = 12;
/// A finger this far (DIPs) from where it landed is moving, not tapping.
const SLOP: f32 = 10.0;
/// Held this long without moving: a right click.
const LONG_PRESS_S: f64 = 0.5;
/// Swipes to open (down, closed island) and close (up, header).
const OPEN_DIP: f32 = 18.0;
const CLOSE_DIP: f32 = 28.0;
/// With no other page to go to, the page gives this much of the finger's way.
const RESIST: f32 = 0.3;
/// A finger resting this long stops the frames until it moves again.
const RESTING_S: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gesture {
    /// Not moved yet: a tap, so far.
    Undecided,
    /// Dragging a slider or a row.
    Widget,
    PageSwipe,
    Scroll,
    /// Up from the header.
    Close,
    /// Down on the closed island.
    Open,
    /// Nothing more comes of this finger.
    Done,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Finger {
    id: u32,
    start: Point,
    last: Point,
    /// Where the pan or the swipe was last counted from.
    from: Point,
    began: f64,
    moved_at: f64,
    track: Tracker,
    /// It landed to stop a glide: lifting clicks nothing.
    stopped: bool,
    gesture: Gesture,
    hit: Option<crate::ui::WidgetId>,
    on_header: bool,
}

#[derive(Default)]
pub(super) struct Touch {
    finger: Option<Finger>,
    /// The open island stays open: it was opened or used by touch.
    held: bool,
    /// Watches for a press elsewhere, only while `held`.
    hook: Option<HHOOK>,
    /// Where the mouse cursor was when the last finger lifted: a real mouse
    /// moving from there takes over.
    cursor: POINT,
    /// The lifted finger's place goes once the frame has seen the tap.
    lifted: bool,
    /// The list gliding after a flick, and the page it was on.
    fling: Option<(Fling, PageKind)>,
    /// The gesture being timed for the log.
    motion: Option<MotionStats>,
    /// Lines logged so far.
    logged: u32,
    /// A finger on the Settings window, and the glide it left there (with
    /// where it began).
    win: Option<WinFinger>,
    win_fling: Option<(Fling, Point)>,
}

#[derive(Clone, Copy)]
struct WinFinger {
    id: u32,
    start: Point,
    from: f32,
    /// What has moved and not been drawn yet (DIPs down).
    pan: f32,
    moved_at: f64,
    track: Tracker,
    /// Undecided, Scroll, Widget (a slider) or Done.
    gesture: Gesture,
    stopped: bool,
}

/// The island window, for the mouse hook.
static ISLAND: AtomicIsize = AtomicIsize::new(0);

/// Installed only while the island is held open by touch: a button press on
/// any other window tells the island.
unsafe extern "system" fn outside_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wp.0 as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
        let at = (*(lp.0 as *const MSLLHOOKSTRUCT)).pt;
        let island = HWND(ISLAND.load(Ordering::Acquire) as *mut core::ffi::c_void);
        if WindowFromPoint(at) != island {
            let _ = PostMessageW(island, WM_APP_OUTSIDE, WPARAM(0), LPARAM(0));
        }
    }
    CallNextHookEx(HHOOK::default(), code, wp, lp)
}

/// A mouse message Windows made out of a finger.
fn from_touch() -> bool {
    let extra = unsafe { GetMessageExtraInfo() }.0 as usize;
    extra & 0xFFFF_FF00 == 0xFF51_5700 && extra & 0x80 != 0
}

impl App {
    /// A finger is on the island, or it stays open after one.
    pub(super) fn touch_holds(&self) -> bool {
        self.touch.held || self.touch.finger.is_some()
    }

    pub(super) fn touch_message(&mut self, msg: u32, wp: WPARAM, lp: LPARAM, deferred: &mut Vec<Deferred>) -> Option<Option<LRESULT>> {
        let handled = Some(Some(LRESULT(0)));
        match msg {
            WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP => {
                let id = (wp.0 & 0xffff) as u32;
                let mut kind = POINTER_INPUT_TYPE::default();
                if unsafe { GetPointerType(id, &mut kind) }.is_err() || kind != PT_TOUCH {
                    // A pen works as the mouse.
                    return None;
                }
                let p = self.pointer_dip(lp);
                match msg {
                    WM_POINTERDOWN => self.finger_down(id, p),
                    WM_POINTERUPDATE => self.finger_moved(id, p),
                    _ => self.finger_up(id, p, deferred),
                }
                handled
            }
            WM_POINTERCAPTURECHANGED => {
                if self.touch.finger.is_some_and(|f| f.id == (wp.0 & 0xffff) as u32) {
                    self.finger_cancelled();
                }
                None
            }
            // Taps don't take the focus from the app in use, except to type.
            WM_POINTERACTIVATE_ => Some(Some(LRESULT(if self.text_focus { PA_ACTIVATE_ } else { PA_NOACTIVATE_ }))),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MOUSEMOVE if from_touch() => handled,
            WM_APP_OUTSIDE => {
                self.pressed_outside();
                handled
            }
            _ => None,
        }
    }

    /// A pointer message's place (screen pixels) in the window, DIPs.
    fn pointer_dip(&self, lp: LPARAM) -> Point {
        let mut pt = POINT { x: (lp.0 & 0xffff) as u16 as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as u16 as i16 as i32 };
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(self.hwnd, &mut pt);
        }
        let s = self.gfx.scale();
        Point::new(pt.x as f32 / s, pt.y as f32 / s)
    }

    fn finger_down(&mut self, id: u32, p: Point) {
        // One finger at a time; others are swallowed.
        if self.touch.finger.is_some() || self.over_shadow(p) {
            return;
        }
        let now = clock::mono();
        let hit = self.hit_at(p);
        let drags = self.expanded && hit.is_some_and(|h| h.drag);
        let on_header = self.expanded && p.y < self.island.body_rect_at(self.cx).y + pages::HEADER_H;
        self.cancel_hover();
        self.collapse_due = false;
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_COLLAPSE);
            let _ = KillTimer(self.hwnd, TIMER_TOUCH);
        }
        self.touch.lifted = false;
        // A touch stops a glide, and a landing page is caught where it is.
        let stopped = self.touch.fling.is_some();
        self.stop_pan();
        if let Some(s) = self.st.ui.swipe.as_mut() {
            s.vel = 0.0;
        }
        let mut track = Tracker::default();
        track.push(now, p.x, p.y);
        // Hover, so what's under the finger lights up.
        self.input.mouse = Some(p);
        if drags {
            self.input.down = true;
            self.input.just_pressed = true;
            self.input.press_pos = Some(p);
            self.input.pressed_id = hit.map(|h| h.id);
        }
        self.touch.finger = Some(Finger {
            id,
            start: p,
            last: p,
            from: p,
            began: now,
            moved_at: now,
            track,
            stopped,
            gesture: if drags { Gesture::Widget } else { Gesture::Undecided },
            hit: hit.map(|h| h.id),
            on_header,
        });
        self.request_frame();
    }

    fn finger_moved(&mut self, id: u32, p: Point) {
        let Some(mut f) = self.touch.finger.filter(|f| f.id == id) else { return };
        let now = clock::mono();
        if p != f.last {
            f.moved_at = now;
            f.last = p;
        }
        f.track.push(now, p.x, p.y);
        let (dx, dy) = (p.x - f.start.x, p.y - f.start.y);
        if f.gesture == Gesture::Undecided && dx.hypot(dy) > SLOP {
            let across = dx.abs() > dy.abs() * 1.2;
            f.gesture = match (self.expanded, across) {
                (true, true) => Gesture::PageSwipe,
                (true, false) if f.on_header && dy < 0.0 => Gesture::Close,
                (true, false) if !f.on_header => Gesture::Scroll,
                (false, false) if dy > 0.0 => Gesture::Open,
                _ => Gesture::Done,
            };
            // A scroll stays where it began (`Ui::wheel_in`), wherever the
            // finger goes; nothing else lights up under a moving finger.
            self.input.mouse = None;
            // From where the slop ends, so nothing jumps.
            f.from = Point::new(f.start.x + dx.clamp(-SLOP, SLOP), f.start.y + dy.clamp(-SLOP, SLOP));
        }
        match f.gesture {
            Gesture::Widget => self.input.mouse = Some(p),
            Gesture::PageSwipe => {
                self.drag_page(p.x - f.from.x);
                f.from = p;
            }
            Gesture::Scroll => {
                // One for one; the next frame applies what has gathered.
                self.input.pan += p.y - f.from.y;
                self.input.pan_at = Some(f.start);
                f.from = p;
            }
            Gesture::Close if -dy > CLOSE_DIP => {
                f.gesture = Gesture::Done;
                self.blur_text();
                self.collapse();
            }
            Gesture::Open if dy > OPEN_DIP => {
                f.gesture = Gesture::Done;
                self.open_from_press();
            }
            _ => {}
        }
        self.touch.finger = Some(f);
        self.request_frame();
    }

    fn finger_up(&mut self, id: u32, p: Point, deferred: &mut Vec<Deferred>) {
        self.finger_moved(id, p);
        let Some(f) = self.touch.finger.filter(|f| f.id == id) else { return };
        self.touch.finger = None;
        let now = clock::mono();
        match f.gesture {
            Gesture::Undecided if f.stopped => {}
            Gesture::Undecided => self.finger_tapped(&f, p, now - f.began >= LONG_PRESS_S, deferred),
            Gesture::Widget => {
                self.input.mouse = Some(p);
                if let Some(pid) = self.input.pressed_id {
                    self.input.released = Some((pid, p));
                    if self.hit_at(p).map(|h| h.id) == Some(pid) {
                        self.input.clicked = Some((pid, MouseButton::Left));
                    }
                }
                self.input.down = false;
                self.input.pressed_id = None;
            }
            Gesture::PageSwipe => {
                let (vx, _) = f.track.velocity(now);
                self.release_page(p.x - f.start.x, p.y - f.start.y, vx);
            }
            Gesture::Scroll => {
                let (_, vy) = f.track.velocity(now);
                match Fling::new(vy).filter(|_| !self.animations_off) {
                    Some(fling) => self.touch.fling = Some((fling, self.st.page)),
                    // What the last move brought is still to be drawn.
                    None => self.input.gliding = false,
                }
            }
            _ => {}
        }
        self.finger_gone();
    }

    fn finger_tapped(&mut self, f: &Finger, p: Point, long: bool, deferred: &mut Vec<Deferred>) {
        self.input.mouse = Some(p);
        let hit = self.hit_at(p).map(|h| h.id).filter(|h| Some(*h) == f.hit);
        let menu = |deferred: &mut Vec<Deferred>| {
            let mut pt = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut pt);
            }
            deferred.push(Deferred::Menu(pt));
        };
        if !self.expanded {
            let inline = self.st.notice.as_ref().and_then(|n| n.inline).filter(|_| hit == Some(wid("notice.act")));
            if long {
                menu(deferred);
            } else if let Some(a) = inline {
                self.run_inline_action(a);

            } else {
                self.open_from_press();
            }
            return;
        }
        if self.text_focus && hit != self.input.focused {
            self.blur_text();
        }
        match hit {
            Some(h) => self.input.clicked = Some((h, if long { MouseButton::Right } else { MouseButton::Left })),
            None if long => menu(deferred),
            None => {}
        }
    }

    fn finger_cancelled(&mut self) {
        self.touch.finger = None;
        self.input.down = false;
        self.input.pressed_id = None;
        self.finger_gone();
    }

    /// No finger is left: the open island is held for [`HOLD_S`].
    fn finger_gone(&mut self) {
        self.hovering = false;
        self.touch.lifted = true;
        if self.expanded {
            self.touch.held = true;
            ISLAND.store(self.hwnd.0 as isize, Ordering::Release);
            unsafe {
                let _ = GetCursorPos(&mut self.touch.cursor);
                SetTimer(self.hwnd, TIMER_TOUCH, HOLD_S * 1000, None);
                if self.touch.hook.is_none() && !self.in_selftest {
                    let module = GetModuleHandleW(None).unwrap_or_default();
                    match SetWindowsHookExW(WH_MOUSE_LL, Some(outside_hook), module, 0) {
                        Ok(h) => self.touch.hook = Some(h),
                        Err(e) => pwarn!("touch: can't watch for a press elsewhere ({e})"),
                    }
                }
            }
        } else {
            self.end_touch_hold();
        }
        self.request_frame();
    }

    pub(super) fn end_touch_hold(&mut self) {
        self.touch.held = false;
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_TOUCH);
            if let Some(h) = self.touch.hook.take() {
                let _ = UnhookWindowsHookEx(h);
            }
        }
    }

    pub(super) fn touch_timed_out(&mut self) {
        if self.text_focus {
            // Typing: ask again later.
            unsafe {
                SetTimer(self.hwnd, TIMER_TOUCH, HOLD_S * 1000, None);
            }
            return;
        }
        self.end_touch_hold();
        self.maybe_schedule_collapse();
    }

    fn pressed_outside(&mut self) {
        // The right-click menu is its own window.
        if !self.touch.held || self.touch.finger.is_some() || self.menu_open {
            return;
        }
        self.end_touch_hold();
        if self.expanded && !self.hovering && !self.st.pinned && !self.drag_hover && !self.phone_holds() {
            self.blur_text();
            self.collapse();
        }
    }

    /// A mouse (not a finger) moved over the island: it decides from now on
    /// when the island closes.
    pub(super) fn real_mouse_moved(&mut self) {
        if !self.touch.held {
            return;
        }
        let mut now = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut now);
        }
        if (now.x - self.touch.cursor.x).abs() > 4 || (now.y - self.touch.cursor.y).abs() > 4 {
            self.end_touch_hold();
        }
    }

    /// The island's size on `page`, DIPs.
    fn page_height(&self, page: PageKind) -> f32 {
        activities::geom(&Mode::Expanded(page), &self.st).h
    }

    /// The finger moved `by` across with the pages under it.
    fn drag_page(&mut self, by: f32) {
        if !self.expanded {
            return;
        }
        let page = self.st.page;
        let dx = self.st.ui.swipe.filter(|s| s.page == page).map_or(0.0, |s| s.dx);
        let going = dx + by;
        let mut other = pages::swipe_neighbour(&self.st, page, going);
        let dx = if other == page { dx + by * RESIST } else { going };
        if dx == 0.0 {
            other = page;
        }
        let (h, other_h) = (self.page_height(page), self.page_height(other));
        self.st.ui.swipe = Some(Swipe { page, other, dx, vel: 0.0, h, other_h });
    }

    /// Lifted after going (`dx`, `dy`) at `vx` across: on to the page beside,
    /// or back.
    fn release_page(&mut self, dx: f32, dy: f32, vx: f32) {
        let Some(mut s) = self.st.ui.swipe.filter(|s| s.page == self.st.page) else { return };
        let stride = self.island.target().w;
        // Far, or flicked, and not on its way back.
        let forward = pages::swipe_step(dx, dy, vx).filter(|&forward| forward == (s.dx < 0.0) && s.other != s.page);
        if forward.is_some() {
            // The page beside becomes the one on screen, where it is.
            s = Swipe { page: s.other, other: s.page, dx: s.dx + if s.dx < 0.0 { stride } else { -stride }, vel: 0.0, h: s.other_h, other_h: s.h };
            self.set_page(s.page);
        }
        s.vel = vx;
        self.st.ui.swipe = (!self.animations_off).then_some(s);
        if self.animations_off {
            self.page_anim = None;
        }
    }

    fn stop_pan(&mut self) {
        self.touch.fling = None;
        self.input.pan = 0.0;
        self.input.pan_at = None;
        self.input.gliding = false;
        self.input.pan_done = false;
        self.input.pan_left = 0.0;
    }

    /// One frame's worth of a glide or a landing page. True while another
    /// frame is wanted for the finger's sake.
    pub(super) fn touch_step(&mut self, dt: f32, now: f64) -> bool {
        let finger = self.touch.finger.map(|f| (f.gesture, now - f.moved_at < RESTING_S));
        if let Some((mut fling, page)) = self.touch.fling {
            let on = self.expanded && self.st.page == page && !self.input.pan_done;
            match fling.step(dt).filter(|_| on) {
                Some(d) => {
                    self.input.pan += d;
                    self.input.gliding = true;
                    self.touch.fling = Some((fling, page));
                }
                None => self.stop_pan(),
            }
        } else if self.input.pan == 0.0 && finger.is_none_or(|f| f.0 != Gesture::Scroll) {
            self.stop_pan();
        }
        let held = finger.is_some_and(|f| matches!(f.0, Gesture::PageSwipe | Gesture::Undecided));
        if let Some(mut s) = self.st.ui.swipe {
            if !self.expanded || s.page != self.st.page {
                self.st.ui.swipe = None;
            } else if !held {
                (s.dx, s.vel) = land(s.dx, s.vel, dt);
                self.st.ui.swipe = (s.dx != 0.0).then_some(s);
                if s.dx == 0.0 {
                    // Landed: the switch's own slide must not play after it.
                    self.page_anim = None;
                }
            }
        }
        let dragging = finger.is_some_and(|f| matches!(f.0, Gesture::PageSwipe | Gesture::Scroll) && f.1);
        dragging || self.touch.fling.is_some() || self.st.ui.swipe.is_some() && !held
    }

    /// Time the finger's motions for the log, a frame at a time: "swipe" and
    /// "scroll", like the island's own.
    pub(super) fn note_touch_motion(&mut self, moving: bool, t: f64, period: f64, dt: f64) {
        let name = if self.st.ui.swipe.is_some() {
            Some("swipe")
        } else {
            self.input.pan_at.map(|_| "scroll")
        };
        match (name.filter(|_| moving), self.touch.motion.as_mut()) {
            (Some(_), Some(m)) => m.frame(t),
            (Some(n), None) => self.touch.motion = Some(MotionStats::begin(n, t, period, dt)),
            (None, Some(_)) => {
                let m = self.touch.motion.take().unwrap();
                if m.frames >= 4 && (self.touch.logged < 20 || m.hitches > 0 && self.touch.logged < 60) {
                    self.touch.logged += 1;
                    self.log_queue.push(format!("{} ({})", m.summary(), self.renderer_name()));
                }
            }
            (None, None) => {}
        }
    }
    /// The same on the Settings window: a tap clicks, a slider drags, and
    /// anything else scrolls the section one for one, then glides.
    pub(super) fn settings_touch(&mut self, msg: u32, wp: WPARAM, lp: LPARAM, deferred: &mut Vec<Deferred>) -> Option<Option<LRESULT>> {
        if !matches!(msg, WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERCAPTURECHANGED) {
            // The mouse messages Windows makes of a finger: it is handled above.
            return (matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_MOUSEMOVE) && from_touch()).then_some(Some(LRESULT(0)));
        }
        let id = (wp.0 & 0xffff) as u32;
        if msg == WM_POINTERCAPTURECHANGED {
            self.touch.win = self.touch.win.filter(|f| f.id != id);
            return None;
        }
        let mut kind = POINTER_INPUT_TYPE::default();
        if unsafe { GetPointerType(id, &mut kind) }.is_err() || kind != PT_TOUCH {
            return None;
        }
        let w = self.settings_win.as_mut()?;
        let (x, y) = ((lp.0 & 0xffff) as u16 as i16 as i32, ((lp.0 >> 16) & 0xffff) as u16 as i16 as i32);
        let p = w.mouse_dip(x - w.at.0, y - w.at.1);
        self.settings_finger(msg, id, p, deferred);
        Some(Some(LRESULT(0)))
    }

    fn settings_finger(&mut self, msg: u32, id: u32, p: Point, deferred: &mut Vec<Deferred>) {
        let now = clock::mono();
        if msg == WM_POINTERDOWN {
            if self.touch.win.is_some() {
                return;
            }
            let Some(w) = self.settings_win.as_mut() else { return };
            let drags = w.view.hit_at(p).is_some_and(|h| h.drag);
            if drags {
                w.view.press(p);
            }
            let stopped = self.touch.win_fling.take().is_some();
            let mut track = Tracker::default();
            track.push(now, p.x, p.y);
            let gesture = if drags { Gesture::Widget } else { Gesture::Undecided };
            self.touch.win = Some(WinFinger { id, start: p, from: p.y, pan: 0.0, moved_at: now, track, gesture, stopped });
            if drags {
                self.paint_settings(deferred);
            }
            return;
        }
        let Some(mut f) = self.touch.win.filter(|f| f.id == id) else { return };
        f.track.push(now, p.x, p.y);
        f.moved_at = now;
        let (dx, dy) = (p.x - f.start.x, p.y - f.start.y);
        if f.gesture == Gesture::Undecided && dx.hypot(dy) > SLOP {
            f.gesture = if dy.abs() >= dx.abs() { Gesture::Scroll } else { Gesture::Done };
            f.from = f.start.y + dy.clamp(-SLOP, SLOP);
        }
        if f.gesture == Gesture::Scroll {
            f.pan += p.y - f.from;
            f.from = p.y;
        }
        let up = msg == WM_POINTERUP;
        self.touch.win = (!up).then_some(f);
        if f.gesture == Gesture::Widget {
            if let Some(w) = self.settings_win.as_mut() {
                if up {
                    w.view.release(p);
                    w.view.leave();
                } else {
                    w.view.hover(p);
                }
                self.paint_settings(deferred);
            }
        }
        if up {
            match f.gesture {
                Gesture::Undecided if !f.stopped => {
                    if let Some(w) = self.settings_win.as_mut() {
                        w.view.press(p);
                        w.view.release(p);
                        self.paint_settings(deferred);
                    }
                    if let Some(w) = self.settings_win.as_mut() {
                        w.view.leave();
                    }
                    self.paint_settings(deferred);
                }
                Gesture::Scroll => {
                    self.settings_pan(f.start, f.pan, deferred);
                    let (_, vy) = f.track.velocity(now);
                    self.touch.win_fling = Fling::new(vy).filter(|_| !self.animations_off).map(|g| (g, f.start));
                }
                _ => {}
            }
        }
        self.request_frame();
    }

    fn settings_pan(&mut self, at: Point, by: f32, deferred: &mut Vec<Deferred>) {
        if by == 0.0 {
            return;
        }
        if let Some(w) = self.settings_win.as_mut() {
            w.view.scroll_by(at, by);
            w.view.leave();
            // scroll_by hovers where it is told: a finger hovers nothing.
            self.paint_settings(deferred);
        }
    }

    /// One frame of the finger on the Settings window: what gathered since
    /// the last one, or the glide's next step, drawn once.
    pub(super) fn settings_touch_step(&mut self, dt: f32, deferred: &mut Vec<Deferred>) {
        if self.settings_win.is_none() {
            (self.touch.win, self.touch.win_fling) = (None, None);
        }
        if let Some(mut f) = self.touch.win {
            let by = std::mem::take(&mut f.pan);
            self.touch.win = Some(f);
            self.settings_pan(f.start, by, deferred);
        } else if let Some((mut fling, at)) = self.touch.win_fling.take() {
            let Some(d) = fling.step(dt) else { return };
            let room = self.settings_win.as_ref().map_or(0.0, |w| w.view.room(d));
            if room < 0.5 {
                return;
            }
            let most = 0.18 * room + 0.4;
            self.touch.win_fling = Some((fling, at));
            self.settings_pan(at, d.clamp(-most, most), deferred);
        }
    }

    /// The finger still moves something on the Settings window.
    pub(super) fn settings_touch_busy(&self) -> bool {
        self.touch.win_fling.is_some() || self.touch.win.is_some_and(|f| f.pan != 0.0 || f.gesture == Gesture::Scroll && clock::mono() - f.moved_at < RESTING_S)
    }

    /// Self-test: a finger at 90 Hz scrolls the Tasks list, flicks it, and
    /// swipes to the next page, on a held clock. Each frame must move by what
    /// the finger did (or less and less, gliding) and be drawn in time.
    pub(super) fn selftest_touch_run(&mut self) -> Vec<(&'static str, bool, String)> {
        const HZ: f64 = 90.0;
        const BUDGET_MS: f64 = 1000.0 / HZ;
        let mut t = clock::mono() + 1.0;
        let step = |app: &mut App, t: &mut f64| {
            *t += 1.0 / HZ;
            clock::hold(Some(*t));
            app.frame(&mut Vec::new(), None);
            app.draw_ms
        };
        let stats = |ms: &mut Vec<f64>| {
            ms.sort_by(f64::total_cmp);
            (ms[ms.len() / 2], ms[ms.len() * 95 / 100])
        };
        clock::hold(Some(t));
        self.animations_off = false;
        for i in 0..40 {
            self.st.store.tasks.add(&format!("A task to scroll past, number {i}"), clock::unix_now());
        }
        self.st.settings.hidden_tabs.clear();
        self.st.page = PageKind::Tasks;
        self.expand();
        for _ in 0..120 {
            step(self, &mut t);
        }
        let body = self.island.body_rect_at(self.cx);
        let at = Point::new(body.center().x - 60.0, body.bottom() - 60.0);

        // Scroll: 5 DIPs up a frame.
        let (mut ms, mut moves) = (Vec::new(), Vec::new());
        let mut was = self.st.ui.task_scroll;
        self.finger_down(1, at);
        for k in 1..=24 {
            self.finger_moved(1, Point::new(at.x, at.y - 5.0 * k as f32));
            ms.push(step(self, &mut t));
            moves.push(self.st.ui.task_scroll - was);
            was = self.st.ui.task_scroll;
        }
        // Past the slop, exactly the finger's way.
        let held = &moves[3..];
        let jumpy = held.iter().filter(|d| (**d - 5.0).abs() > 0.05).count();
        let mut out = vec![("touch-scroll", jumpy == 0, format!("{} frames of a 5 DIP finger moved {:.2} to {:.2} DIP", held.len(), held.iter().copied().fold(f32::MAX, f32::min), held.iter().copied().fold(0.0f32, f32::max)))];
        self.finger_up(1, Point::new(at.x, at.y - 120.0), &mut Vec::new());
        let mut glide = Vec::new();
        for _ in 0..150 {
            ms.push(step(self, &mut t));
            glide.push(self.st.ui.task_scroll - was);
            was = self.st.ui.task_scroll;
        }
        let ran = glide.iter().filter(|d| **d > 0.0).count();
        let smooth = glide.windows(2).all(|w| w[1] <= w[0] + 0.05) && glide[0] <= 6.0;
        out.push(("touch-glide", smooth && ran > 20 && glide.last() == Some(&0.0), format!("glided {:.0} DIP over {ran} frames, first {:.2} DIP, smooth: {smooth}", glide.iter().sum::<f32>(), glide[0])));
        let (median, p95) = stats(&mut ms);
        out.push(("touch-scroll-time", median < BUDGET_MS, format!("median {median:.2} ms, p95 {p95:.2} ms a frame, budget {BUDGET_MS:.1}")));

        // Swipe: 10 DIPs left a frame, then let go.
        let from = self.st.page;
        let (mut ms, mut off, mut heights) = (Vec::new(), Vec::new(), Vec::new());
        self.finger_down(2, at);
        for k in 1..=20 {
            self.finger_moved(2, Point::new(at.x - 10.0 * k as f32, at.y));
            ms.push(step(self, &mut t));
            off.push(self.st.ui.swipe.map_or(0.0, |s| s.dx));
            heights.push(self.island.current().h);
        }
        let followed = off[2..].windows(2).all(|w| (w[0] - w[1] - 10.0).abs() < 0.05) && (off[19] + 190.0).abs() < 0.1;
        out.push(("touch-swipe", followed, format!("after 200 DIP of finger the page is at {:.1}", off[19])));
        self.finger_up(2, Point::new(at.x - 200.0, at.y), &mut Vec::new());
        let stride = self.island.target().w;
        let mut last = off[19] + stride;
        let (mut worst, mut back) = (0.0f32, false);
        for _ in 0..60 {
            ms.push(step(self, &mut t));
            let dx = self.st.ui.swipe.map_or(0.0, |s| s.dx);
            worst = worst.max((last - dx).abs());
            back |= dx > last + 0.01;
            last = dx;
        }
        let landed = self.st.page != from && self.st.ui.swipe.is_none() && self.page_anim.is_none();
        out.push(("touch-land", landed && !back && worst < stride * 0.3, format!("{} to {}, biggest step {worst:.0} of {stride:.0} DIP, heights {:.0} to {:.0}", from.key(), self.st.page.key(), heights[0], self.island.current().h)));
        let (median, p95) = stats(&mut ms);
        out.push(("touch-swipe-time", median < BUDGET_MS, format!("median {median:.2} ms, p95 {p95:.2} ms a frame, budget {BUDGET_MS:.1}")));
        // Profile beside the page under the finger asks for nothing; landed
        // on, it asks for its photo.
        self.st.settings.tab_order.clear();
        self.st.profile.photo = crate::pages::profile::Photo::Unread;
        self.st.page = PageKind::ScreenTime;
        self.st.ui.swipe = None;
        for _ in 0..60 {
            step(self, &mut t);
        }
        self.finger_down(3, at);
        for k in 1..=20 {
            self.finger_moved(3, Point::new(at.x - 10.0 * k as f32, at.y));
            step(self, &mut t);
        }
        let beside = self.st.ui.swipe.map(|s| s.other);
        let untouched = matches!(self.st.profile.photo, crate::pages::profile::Photo::Unread);
        self.finger_up(3, Point::new(at.x - 200.0, at.y), &mut Vec::new());
        for _ in 0..90 {
            step(self, &mut t);
        }
        let asked = !matches!(self.st.profile.photo, crate::pages::profile::Photo::Unread);
        out.push(("touch-preview", beside == Some(PageKind::Profile) && untouched && self.st.page == PageKind::Profile && asked, format!("beside {:?}, untouched {untouched}, on {}, asked {asked}", beside.map(|p| p.key()), self.st.page.key())));

        // Every tab hidden: swipes both ways go nowhere, from an open page and
        // from Settings.
        self.st.settings.hidden_tabs = PageKind::ALL.iter().map(|p| p.key().to_string()).collect();
        let mut stayed = true;
        for (n, page) in [PageKind::Shelf, PageKind::Settings].into_iter().enumerate() {
            self.st.page = page;
            for way in [-1.0f32, 1.0] {
                for _ in 0..60 {
                    step(self, &mut t);
                }
                let id = 4 + 2 * n as u32 + u32::from(way > 0.0);
                self.finger_down(id, at);
                for k in 1..=12 {
                    self.finger_moved(id, Point::new(at.x + way * 12.0 * k as f32, at.y));
                    step(self, &mut t);
                }
                self.finger_up(id, Point::new(at.x + way * 144.0, at.y), &mut Vec::new());
                for _ in 0..60 {
                    step(self, &mut t);
                }
                stayed &= self.st.page == page && self.st.ui.swipe.is_none();
            }
        }
        out.push(("touch-all-hidden", stayed, format!("stayed: {stayed}")));
        self.st.settings.hidden_tabs.clear();
        clock::hold(None);
        self.end_touch_hold();
        self.collapse();
        out
    }

    /// The frame has seen the tap: nothing is under a lifted finger. True
    /// when another frame should show that.
    pub(super) fn forget_lifted_finger(&mut self) -> bool {
        if !std::mem::take(&mut self.touch.lifted) || self.hovering {
            return false;
        }
        self.input.mouse = None;
        true
    }
}
