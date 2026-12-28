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
/// DIPs of a vertical pan that scroll like one wheel notch (about a row).
const PAN_NOTCH: f32 = 40.0;
/// Swipes to open (down, closed island) and close (up, header).
const OPEN_DIP: f32 = 18.0;
const CLOSE_DIP: f32 = 28.0;
/// The open page follows the finger this much, at most this far.
const FOLLOW: f32 = 0.35;
const FOLLOW_MAX: f32 = 48.0;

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
    /// Where the finger was when the pan was last counted.
    pan_from: f32,
    pan: f32,
    began: f64,
    moved_at: f64,
    /// Speed across, DIPs per second.
    vx: f32,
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
        self.st.ui.swipe_dx = 0.0;
        self.touch.lifted = false;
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
            pan_from: p.y,
            pan: 0.0,
            began: now,
            moved_at: now,
            vx: 0.0,
            gesture: if drags { Gesture::Widget } else { Gesture::Undecided },
            hit: hit.map(|h| h.id),
            on_header,
        });
        self.request_frame();
    }

    fn finger_moved(&mut self, id: u32, p: Point) {
        let Some(mut f) = self.touch.finger.filter(|f| f.id == id) else { return };
        let now = clock::mono();
        let dt = (now - f.moved_at) as f32;
        if dt > 0.001 && p != f.last {
            f.vx = 0.4 * f.vx + 0.6 * (p.x - f.last.x) / dt;
            f.moved_at = now;
            f.last = p;
        }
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
            self.input.mouse = (f.gesture == Gesture::Scroll).then_some(f.start);
            f.pan_from = p.y - dy.signum() * (dy.abs() - SLOP).max(0.0);
        }
        match f.gesture {
            Gesture::Widget => self.input.mouse = Some(p),
            Gesture::PageSwipe => self.st.ui.swipe_dx = (dx * FOLLOW).clamp(-FOLLOW_MAX, FOLLOW_MAX),
            Gesture::Scroll => {
                // The content follows the finger: up scrolls down (a wheel
                // turned towards the person, negative).
                f.pan += (p.y - f.pan_from) / PAN_NOTCH;
                f.pan_from = p.y;
                let step = (f.pan * 3.0).trunc() / 3.0;
                f.pan -= step;
                self.input.wheel += step;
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
                // A finger that stopped before lifting has no flick.
                let vx = if now - f.moved_at > 0.1 { 0.0 } else { f.vx };
                if let Some(forward) = pages::swipe_step(p.x - f.start.x, p.y - f.start.y, vx) {
                    if self.expanded {
                        self.set_page(pages::step_tab(self.st.page, &self.st, forward));
                    }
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
            } else if hit == Some(wid(activities::PRAYER_OK_ID)) {
                self.prayer_countdown_ok();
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
                if self.touch.hook.is_none() && self.selftest.is_none() {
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

    /// The page that followed the finger springs back. True while it moves.
    pub(super) fn spring_swipe(&mut self, dt: f32) -> bool {
        if self.st.ui.swipe_dx == 0.0 || self.touch.finger.is_some() {
            return false;
        }
        self.st.ui.swipe_dx *= (-dt / 0.06).exp();
        if self.st.ui.swipe_dx.abs() < 0.5 {
            self.st.ui.swipe_dx = 0.0;
        }
        true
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
