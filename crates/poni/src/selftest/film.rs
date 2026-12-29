//! The README's moving pictures (`PONI_SELFTEST_REEL`): short films of the
//! real island on invented data, one per tab and a few of the closed island.
//!
//! A film is a script: the pointer moves, clicks, scrolls and types, or news
//! arrives, on a clock the film steps itself. Every picture is the app's own
//! frame, laid on a plain card with a drawn pointer. Nothing shows on the
//! desktop, no service runs, and nothing of this PC is read into a picture.
//!
//! `<dir>/<film>/NNN.png` at [`FPS`], and `first.txt`: the frame the GIF
//! starts on (the open page, for whoever sees it still). `tools/media` turns
//! the folders into GIFs.

use super::*;
use crate::ui::{KeyInput, WidgetId};
use poni_core::agent_live::{Act, How, Step};
use poni_core::code_today::{Lines, News, Today, What};
use std::collections::HashMap;

const FPS: usize = 25;
/// The clock's step, and how many make a frame of the film.
const STEP: f64 = 0.01;
const PER_FRAME: usize = 4;
/// Every film's size in pixels.
const W: usize = 996;
const H: usize = 576;
/// The closed island's films: closer, on a strip.
const STRIP_H: usize = 216;
/// The card behind the island: reads on a white page and on a dark one.
const CARD: [u8; 3] = [0x8B, 0x97, 0xAB];
const CARD_R: f32 = 18.0;
/// The invented moment: Thursday, 29 October 2026, 10:24.
const AT: LocalDateTime = LocalDateTime { year: 2026, month: 10, day: 29, hour: 10, minute: 24, second: 0 };
/// The weather's own: Tuesday, 15 June 2027, 14:30, as its scene has it.
const SUMMER: LocalDateTime = LocalDateTime { year: 2027, month: 6, day: 15, hour: 14, minute: 30, second: 0 };

const FILMS: [(&str, fn(&mut Film)); 19] = [
    ("hero", hero),
    ("media", media),
    ("player", player_page),
    ("control", control),
    ("terminal", terminal),
    ("today", today),
    ("shelf", shelf),
    ("clipboard", clipboard),
    ("tasks", tasks),
    ("focus", focus),
    ("screentime", screentime),
    ("profile", profile),
    ("ai", ai),
    ("weather", weather),
    ("system", system),
    ("voice", voice),
    ("code-today", code_today),
    ("mini-notices", mini_notices),
    ("agents", agents),
];

/// Take the films `want` names (commas between, or "all"). The exit code.
pub(super) fn run(t: &SelfTest, app: &mut App, want: &str) -> i32 {
    let mut code = 0;
    for name in want.split(',').map(str::trim).filter(|n| *n != "all") {
        if !FILMS.iter().any(|f| f.0 == name) {
            crate::pwarn!("selftest: no film '{name}'");
            code = 1;
        }
    }
    for (name, script) in FILMS {
        if !want.split(',').any(|w| w.trim() == "all" || w.trim() == name) {
            continue;
        }
        let mut f = Film::new(t, app, name);
        script(&mut f);
        if let Err(e) = f.finish() {
            crate::pwarn!("selftest: film {name}: {e}");
            code = 1;
        }
    }
    clock::hold(None);
    clock::hold_local(None);
    clock::hold_unix(None);
    code
}

struct Film<'a> {
    /// The invented moment it begins at.
    at: LocalDateTime,
    t: &'a SelfTest,
    app: &'a mut App,
    dir: PathBuf,
    /// The clock when the film began, and the steps since.
    start: f64,
    steps: usize,
    unix: i64,
    rolling: bool,
    frames: usize,
    first: usize,
    /// The pointer, DIPs from the middle of the screen's top edge.
    pointer: Point,
    pointer_alpha: f32,
    /// A file dragged along with it.
    carries: bool,
    size: (usize, usize),
    /// What goes on by itself: called on every step with the film's time.
    goes_on: Option<fn(&mut App, f64)>,
    writes: Vec<JoinHandle<Result<(), String>>>,
    error: Option<String>,
}

impl<'a> Film<'a> {
    fn new(t: &'a SelfTest, app: &'a mut App, name: &str) -> Self {
        let size = match name {
            "code-today" | "mini-notices" | "agents" => (W, STRIP_H),
            _ => (W, H),
        };
        // The page and the card's edge fit the same picture at every width.
        app.selftest_set_dpi(match name {
            "code-today" | "mini-notices" | "agents" => 240,
            "terminal" => 106,
            "ai" => 128,
            _ => 144,
        });
        let start = clock::mono() + 1.0;
        clock::hold(Some(start));
        let at = if name == "weather" { SUMMER } else { AT };
        clock::hold_local(Some(at));
        let (real, local) = (clock::unix_now(), clock::local_now());
        let secs = |l: &LocalDateTime| days_from_civil(l.year, l.month, l.day) * 86_400 + i64::from(l.hour) * 3600 + i64::from(l.minute) * 60 + i64::from(l.second);
        let unix = secs(&at) - (secs(&local) - real);
        clock::hold_unix(Some(unix));
        let mut f = Film {
            dir: t.dir.join(name),
            at,
            t,
            app,
            start,
            steps: 0,
            unix,
            rolling: false,
            frames: 0,
            first: 0,
            pointer: Point::new(0.0, 0.0),
            pointer_alpha: 0.0,
            carries: false,
            size,
            goes_on: None,
            writes: Vec::new(),
            error: fs::create_dir_all(t.dir.join(name)).err().map(|e| e.to_string()),
        };
        f.seed(matches!(name, "media" | "hero"));
        f
    }

    fn st(&mut self) -> &mut AppState {
        &mut self.app.st
    }

    /// Seconds since the film began.
    fn now(&self) -> f64 {
        self.steps as f64 * STEP
    }

    /// Every tab on, each with its invented data; the island closed.
    fn seed(&mut self, music: bool) {
        let now = self.start;
        (self.app.st.now, self.app.st.unix, self.app.st.local) = (now, self.unix, self.at);
        self.t.apply(self.app, if music { Scene::Media } else { Scene::IdleClock });
        let st = &mut self.app.st;
        st.settings.use_24h = true;
        if let Some(m) = st.media.as_mut() {
            m.app_name = "Music player".into();
        }
        seed_weather(st, Scene::Page(PageKind::Weather));
        sample_voice(st, Scene::Page(PageKind::Voice), now);
        st.voice.history = Default::default();
        for (i, text) in ["Milk, eggs, bread, and something for the picnic.", "Move the workshop to Thursday afternoon.", "The ferry leaves at nine forty."].into_iter().enumerate() {
            st.voice.history.add(text, i as u64);
        }
        for id in [SYSTEM.id, AI_USAGE.id] {
            st.settings.set_addon(id, true);
            st.addons.insert(id, AddonStatus::Ready);
        }
        pages::usage::picture(st, AiPicture::LiveMany, now);
        st.agent_live.edit(|panels| {
            for p in panels {
                p.name = match p.name.as_str() {
                    "developer-island" => "paper-boats".into(),
                    "old-lantern" => "lantern".into(),
                    n => n.into(),
                };
            }
        });
        seed_profile(st, Scene::Page(PageKind::Profile));
        let p = &mut st.settings.profile;
        // Only what is kept for examples: whoever scans a code reaches nobody.
        p.links = [("website", "example.com/alex"), ("email", "alex@example.com"), ("phone", "+44 20 7946 0958")].map(|(k, v)| (k.to_string(), v.to_string())).into();
        p.selected = "website".into();
        st.system = Monitor::default();
        for i in 0..HISTORY_LEN {
            st.system.push(second(i));
        }
        st.ui.system_module = Module::Cpu;
        st.agenda = Some(day(&self.at));
        st.store.tasks = Default::default();
        let done = st.store.tasks.add("Water the balcony plants", self.unix - 5 * 3600);
        st.store.tasks.add("Sketch the onboarding screens", self.unix - 3 * 3600);
        st.store.tasks.add("Book the ferry for Saturday", self.unix - 2 * 3600);
        if let Some(id) = done {
            st.store.tasks.toggle(id, self.unix - 1800);
        }
        for (_, path, rgb) in APPS {
            st.app_icons.entry(path.into()).or_insert_with(|| Some(sample_icon(rgb)));
        }
        seed_clips(self.unix);
        crate::services::screentime::set_demo(screen_time(&self.at));
        crate::services::quick::set_demo(quick_settings());
        crate::services::terminal::demo(PROMPT.as_bytes(), true);
        self.app.selftest_set_expanded(false);
        // Whatever moved while it was set up comes to rest unseen.
        self.wait(1.5);
        self.steps = 0;
        self.start = clock::mono();
    }

    /// One step of the clock, and every few a frame of the film.
    fn step(&mut self) {
        self.steps += 1;
        let t = self.now();
        clock::hold(Some(self.start + t));
        clock::hold_unix(Some(self.unix + t as i64));
        clock::hold_local(Some(LocalDateTime { second: t as u8 % 60, ..self.at }));
        let body = self.app.island_body();
        let shows = self.pointer_alpha > 0.0;
        // Over the island only: Windows tells it of nothing else.
        let over = shows && self.pointer.x.abs() <= body.w / 2.0 && self.pointer.y <= body.bottom();
        let at = Point::new(body.center().x + self.pointer.x, self.pointer.y);
        self.app.selftest_hover(over.then_some(at));
        if let Some(go) = self.goes_on {
            go(self.app, t);
        }
        let (w, h, px, _) = self.app.selftest_capture();
        if self.rolling && self.steps % PER_FRAME == 0 {
            self.save(w as usize, h as usize, &px);
        }
    }

    fn wait(&mut self, secs: f64) {
        for _ in 0..(secs / STEP).round() as usize {
            self.step();
        }
    }

    /// The film starts here; `wait` before it is only a run-up.
    fn roll(&mut self) {
        self.rolling = true;
    }

    /// The GIF's first picture.
    fn cover(&mut self) {
        self.first = self.frames;
    }

    /// Where a widget is, as the pointer is measured.
    fn find(&mut self, id: WidgetId) -> Point {
        let mid = self.app.island_body().center().x;
        match self.app.selftest_hit_center(id) {
            Some(p) => Point::new(p.x - mid, p.y),
            None => {
                let at = self.now();
                self.error.get_or_insert_with(|| format!("a widget the script looks for isn't there at {at:.1} s"));
                self.pointer
            }
        }
    }

    fn glide(&mut self, to: Point, secs: f64) {
        let from = self.pointer;
        let n = (secs / STEP).round().max(1.0) as usize;
        for i in 1..=n {
            let k = i as f32 / n as f32;
            let k = k * k * k * (k * (k * 6.0 - 15.0) + 10.0);
            self.pointer = Point::new(from.x + (to.x - from.x) * k, from.y + (to.y - from.y) * k);
            self.step();
        }
    }

    fn glide_to(&mut self, id: WidgetId, secs: f64) {
        let to = self.find(id);
        self.glide(to, secs);
    }

    fn click(&mut self) {
        self.app.selftest_film_button(true);
        self.wait(0.09);
        self.app.selftest_film_button(false);
        self.wait(0.05);
    }

    fn scroll(&mut self, notches: i32) {
        for _ in 0..notches.abs() {
            self.app.selftest_film_wheel(notches.signum() as f32);
            self.wait(0.12);
        }
    }

    fn type_text(&mut self, text: &str) {
        for (i, c) in text.chars().enumerate() {
            self.app.selftest_film_key(KeyInput::Char(c));
            // Fingers aren't even.
            self.wait([0.05, 0.07, 0.04, 0.06, 0.05][i % 5]);
        }
    }

    /// The pointer comes from below and rests on the closed island, which
    /// opens on `page`.
    fn open(&mut self, page: PageKind) {
        self.st().page = page;
        self.pointer = Point::new(90.0, 120.0);
        for _ in 0..10 {
            self.pointer_alpha += 0.1;
            self.step();
        }
        self.glide(Point::new(12.0, 17.0), 0.45);
        self.wait(0.2);
        self.app.selftest_set_expanded(true);
        // On into the page, before the tab under it says its name.
        self.wait(0.1);
        self.glide(Point::new(36.0, 64.0), 0.45);
    }

    /// The pointer leaves by the bottom, and the island closes.
    fn close(&mut self) {
        self.leave();
        self.wait(0.6);
    }

    fn leave(&mut self) {
        let bottom = self.app.island_body().bottom();
        self.glide(Point::new(self.pointer.x * 0.6 + 40.0, bottom + 14.0), 0.35);
        self.app.selftest_set_expanded(false);
        for _ in 0..20 {
            self.pointer_alpha = (self.pointer_alpha - 0.05).max(0.0);
            self.step();
        }
    }

    fn save(&mut self, w: usize, h: usize, px: &[u8]) {
        let scale = self.app.scale();
        let (cw, ch) = self.size;
        let (r, body) = (self.app.selftest_capture_rect(), self.app.island_body());
        let left = cw as i32 / 2 + r.left - (body.center().x * scale).round() as i32;
        let mut out = vec![0u8; cw * ch * 4];
        for y in 0..ch {
            for x in 0..cw {
                let o = (y * cw + x) * 4;
                let (ix, iy) = (x as i32 - left, y as i32 - r.top);
                let mut rgb = CARD.map(f32::from);
                if ix >= 0 && iy >= 0 && (ix as usize) < w && (iy as usize) < h {
                    let p = &px[(iy as usize * w + ix as usize) * 4..][..4];
                    let under = 1.0 - f32::from(p[3]) / 255.0;
                    for c in 0..3 {
                        rgb[c] = f32::from(p[2 - c]) + rgb[c] * under;
                    }
                }
                for c in 0..3 {
                    out[o + c] = rgb[c].round().min(255.0) as u8;
                }
                out[o + 3] = if in_card(x, y, cw, ch) { 255 } else { 0 };
            }
        }
        if self.pointer_alpha > 0.0 {
            let mid = cw as f32 / 2.0;
            // The pointer keeps one size in every film.
            draw_pointer(&mut out, cw, ch, mid + self.pointer.x * scale, self.pointer.y * scale, self.pointer_alpha.min(1.0), self.carries);
        }
        let path = self.dir.join(format!("{:03}.png", self.frames));
        self.frames += 1;
        if self.writes.len() >= 6 {
            self.join_one();
        }
        self.writes.push(std::thread::spawn(move || png::save_rgba(&path, cw as u32, ch as u32, &out)));
    }

    fn join_one(&mut self) {
        let r = self.writes.remove(0).join().unwrap_or_else(|_| Err("a writer stopped".into()));
        if let Err(e) = r {
            self.error.get_or_insert(e);
        }
    }

    fn finish(mut self) -> Result<(), String> {
        while !self.writes.is_empty() {
            self.join_one();
        }
        crate::pinfo!("selftest: film {}: {} frames", self.dir.display(), self.frames);
        let written = fs::write(self.dir.join("first.txt"), format!("{}\n", self.first)).map_err(|e| e.to_string());
        self.app.selftest_film_let_go();
        self.app.selftest_hover(None);
        self.error.map_or(written, Err)
    }
}

/// Inside the card's rounded outline (GIF pixels are there or not).
fn in_card(x: usize, y: usize, w: usize, h: usize) -> bool {
    let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
    let dx = (CARD_R - x).max(x - (w as f32 - CARD_R)).max(0.0);
    let dy = (CARD_R - y).max(y - (h as f32 - CARD_R)).max(0.0);
    dx * dx + dy * dy <= CARD_R * CARD_R
}

/// A white arrow with a dark edge, its tip at (`px`, `py`), and the sheet of
/// paper it drags.
fn draw_pointer(out: &mut [u8], w: usize, h: usize, px: f32, py: f32, alpha: f32, carries: bool) {
    const K: f32 = 1.5;
    const ARROW: [(f32, f32); 7] = [(0.0, 0.0), (0.0, 16.6), (3.9, 12.9), (6.5, 18.8), (9.0, 17.7), (6.4, 12.0), (11.7, 11.6)];
    // How far outside the arrow (0 = inside).
    let arrow = |x: f32, y: f32| {
        let (mut inside, mut near) = (false, f32::MAX);
        for i in 0..ARROW.len() {
            let ((ax, ay), (bx, by)) = (ARROW[i], ARROW[(i + 1) % ARROW.len()]);
            if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
                inside = !inside;
            }
            let (dx, dy) = (bx - ax, by - ay);
            let k = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            near = near.min(((x - ax - k * dx).powi(2) + (y - ay - k * dy).powi(2)).sqrt());
        }
        if inside { 0.0 } else { near }
    };
    let sheet = |x: f32, y: f32| -> Option<[f32; 3]> {
        let (x, y) = (x - 9.0, y - 13.0);
        if !(0.0..=26.0).contains(&x) || !(0.0..=33.0).contains(&y) || x - y > 18.0 {
            return None;
        }
        let edge = !(1.0..=25.0).contains(&x) || !(1.0..=32.0).contains(&y) || x - y > 16.8;
        let line = (5.0..=21.0).contains(&x) && [11.0, 16.0, 21.0, 26.0].iter().any(|l| (y - l).abs() < 0.8);
        Some(if edge { [120.0; 3] } else if line { [150.0, 165.0, 190.0] } else { [248.0; 3] })
    };
    let reach = 48.0 * K;
    for y in (py - 3.0).max(0.0) as usize..((py + reach).max(0.0) as usize).min(h) {
        for x in (px - 3.0).max(0.0) as usize..((px + reach).max(0.0) as usize).min(w) {
            let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
            for s in 0..16 {
                let (sx, sy) = ((s % 4) as f32 / 4.0 + 0.125, (s / 4) as f32 / 4.0 + 0.125);
                let (lx, ly) = ((x as f32 + sx - px) / K, (y as f32 + sy - py) / K);
                let c = match arrow(lx, ly) {
                    0.0 => Some([255.0; 3]),
                    d if d < 1.1 => Some([24.0; 3]),
                    _ if carries => sheet(lx, ly),
                    _ => None,
                };
                if let Some(c) = c {
                    n += 1.0;
                    (0..3).for_each(|i| sum[i] += c[i]);
                }
            }
            if n > 0.0 {
                let (a, o) = (alpha * n / 16.0, (y * w + x) * 4);
                for i in 0..3 {
                    out[o + i] = (f32::from(out[o + i]) * (1.0 - a) + sum[i] / n * a).round() as u8;
                }
            }
        }
    }
}

// ---------------------------------------------------------------- the films

fn tab(f: &mut Film, page: PageKind) -> WidgetId {
    wid_n("tab", pages::tabs(&f.app.st).iter().position(|p| *p == page).unwrap_or(0) as u64)
}

fn play_from(f: &mut Film, pos: f64) {
    let now = f.start;
    if let Some(m) = f.st().media.as_mut() {
        m.timeline = Timeline::new(pos, TRACK_LEN_S, now, true);
    }
}

/// The run-up of a film with music: the song is at `pos` as the film begins.
fn play_in(f: &mut Film, pos: f64) {
    play_from(f, pos - 1.0);
    f.wait(1.0);
    f.steps = 0;
    f.start = clock::mono();
    play_from(f, pos);
}

/// Films with music last a whole number of the equalizer's rounds (4.8 s), so
/// its bars meet at the loop; the song goes back to where it was, so its line
/// does too.
fn play_out(f: &mut Film, pos: f64, secs: f64) {
    play_from(f, pos - secs);
    let left = secs - f.now();
    if left < 0.4 {
        f.error.get_or_insert(format!("the script is {:.2} s too long", 0.4 - left));
    }
    f.wait(left);
}

fn hero(f: &mut Film) {
    play_in(f, 61.0);
    f.roll();
    f.wait(0.4);
    f.open(PageKind::Media);
    f.cover();
    f.wait(0.8);
    for (page, stay) in [(PageKind::Control, 0.85), (PageKind::Today, 0.9), (PageKind::Clipboard, 0.9), (PageKind::ScreenTime, 0.9)] {
        let id = tab(f, page);
        f.glide_to(id, 0.35);
        f.click();
        // Off the tab, so its name doesn't cover the page.
        f.glide(Point::new(f.pointer.x + 24.0, 118.0), 0.3);
        f.wait(stay - 0.3);
    }
    f.leave();
    play_out(f, 61.0, 9.6);
}

fn media(f: &mut Film) {
    // The next line comes at 1:05.5.
    play_in(f, 63.6);
    f.roll();
    f.wait(0.2);
    f.open(PageKind::Media);
    f.cover();
    f.glide_to(wid("media_next"), 0.35);
    f.wait(0.95);
    f.leave();
    play_out(f, 63.6, 4.8);
}

/// The Music page's own sources, one after another. Nothing plays: each view is
/// fed what its picture in the self-test shows.
fn player_page(f: &mut Film) {
    show_player(f, PlayerPicture::Discover);
    f.roll();
    f.wait(0.3);
    f.open(PageKind::Media);
    f.cover();
    f.wait(1.1);
    for (view, picture) in [(2, PlayerPicture::RadioPlaying), (3, PlayerPicture::Sounds), (4, PlayerPicture::Mine)] {
        f.glide_to(wid_n("player.view", view), 0.4);
        f.click();
        show_player(f, picture);
        f.glide(Point::new(f.pointer.x + 16.0, 190.0), 0.35);
        f.wait(1.1);
    }
    f.close();
}

fn show_player(f: &mut Film, picture: PlayerPicture) {
    let now = clock::mono();
    let cover = f.t.art.clone().unwrap_or_else(|| sample_icon(0x4a7dbd));
    player::seed(f.st(), Some(picture), &cover, now);
}

fn quick_settings() -> crate::services::quick::Snapshot {
    use crate::services::quick::Value::Is;
    crate::services::quick::Snapshot {
        wifi: Is(true),
        bluetooth: Is(false),
        network: Some("Lighthouse".into()),
        volume: Is((0.36, false)),
        mic_muted: Is(false),
        brightness: Is(70),
        dark: Is(true),
        failure: None,
    }
}

fn control(f: &mut Film) {
    use crate::services::quick::{set_demo, Value};
    let mut s = quick_settings();
    f.roll();
    f.wait(0.4);
    f.open(PageKind::Control);
    f.cover();
    f.glide_to(wid("control.bluetooth"), 0.4);
    f.click();
    s.bluetooth = Value::Is(true);
    set_demo(s.clone());
    f.wait(0.35);
    // The bar is 536 DIPs wide; it is held where it stands and drawn right.
    let bar = f.find(wid("control.volume"));
    let w = f.app.island_body().w - 2.0 * pages::PAD - 34.0 - 8.0 - 44.0;
    let x = |level: f32| bar.x + (level - 0.5) * w;
    f.glide(Point::new(x(0.36), bar.y), 0.4);
    f.app.selftest_film_button(true);
    f.glide(Point::new(x(0.72), bar.y), 0.7);
    s.volume = Value::Is((0.72, false));
    f.app.selftest_film_button(false);
    set_demo(s.clone());
    f.wait(0.25);
    f.glide_to(wid("control.mic"), 0.4);
    f.click();
    s.mic_muted = Value::Is(true);
    set_demo(s);
    f.wait(0.6);
    f.close();
}

const PROMPT: &str = "PS C:\\demo\\paper-boats> ";

fn terminal(f: &mut Film) {
    use crate::services::terminal::demo;
    f.roll();
    f.wait(0.4);
    f.st().ui.focus_terminal = true;
    f.open(PageKind::Terminal);
    f.glide(Point::new(150.0, 230.0), 0.4);
    let show = |f: &mut Film, text: &str, secs: f64| {
        demo(text.as_bytes(), false);
        f.wait(secs);
    };
    for c in "cargo test".chars() {
        show(f, &c.to_string(), 0.06);
    }
    show(f, "\r\n", 0.2);
    show(f, "\x1b[1;32m   Compiling\x1b[0m paper-boats v0.4.0 (C:\\demo\\paper-boats)\r\n", 0.45);
    show(f, "\x1b[1;32m    Finished\x1b[0m `test` profile [unoptimized] target(s) in 1.84s\r\n", 0.12);
    show(f, "\x1b[1;32m     Running\x1b[0m unittests src\\lib.rs\r\n\r\nrunning 6 tests\r\n", 0.15);
    for name in ["folds::a_square_makes_a_boat", "folds::a_torn_sheet_is_refused", "harbor::boats_leave_in_order", "harbor::the_tide_turns_once", "wind::calm_moves_nothing", "wind::gusts_are_capped"] {
        show(f, &format!("test {name} ... \x1b[32mok\x1b[0m\r\n"), 0.09);
    }
    show(f, "\r\ntest result: \x1b[32mok\x1b[0m. 6 passed; 0 failed; 0 ignored; finished in 0.02s\r\n\r\n", 0.1);
    show(f, PROMPT, 0.0);
    f.cover();
    f.wait(1.3);
    f.close();
}

/// A few made-up weeks.
fn day(at: &LocalDateTime) -> Vec<poni_core::agenda::Event> {
    let list: [(&str, i64, u32, u32, Option<&str>, bool); 11] = [
        ("Design review", 0, 10 * 60 + 15, 45, None, true),
        ("Lunch by the pier", 0, 12 * 60 + 30, 60, Some("Pier 4"), false),
        ("Poster check-in", 0, 15 * 60, 30, None, true),
        ("Standup", 1, 9 * 60 + 30, 15, None, true),
        ("Print proofs", 1, 14 * 60, 60, Some("Studio"), false),
        ("Planning", 4, 10 * 60, 45, None, true),
        ("Harbor sketches", 5, 16 * 60, 90, Some("Old lighthouse"), false),
        ("Standup", 6, 9 * 60 + 30, 15, None, true),
        ("Weekly wrap", 8, 15 * 60, 45, None, true),
        ("Exhibition opens", 12, 18 * 60, 120, Some("Gallery North"), false),
        ("Design review", 14, 10 * 60 + 15, 45, None, true),
    ];
    let time = |days: i64, min: u32| format!("{} {:02}:{:02}", at.add_days(days).day_key(), min / 60, min % 60);
    list.into_iter()
        .map(|(title, days, start, len, place, join)| poni_core::agenda::Event {
            title: title.into(),
            start: time(days, start),
            end: time(days, start + len),
            all_day: false,
            place: place.map(Into::into),
            join: join.then(|| "https://meet.google.com/abc-defg-hij".into()),
            link: None,
            description: None,
            calendar: 0,
        })
        .collect()
}

fn today(f: &mut Film) {
    f.roll();
    f.wait(0.4);
    f.open(PageKind::Today);
    f.cover();
    f.wait(0.3);
    // The day clicked shows on the right: Friday, 6 November. Then back.
    f.glide_to(wid_n("today.date", date_cell(&AT, 8)), 0.5);
    f.click();
    f.wait(1.2);
    f.glide_to(wid("today.today"), 0.5);
    f.click();
    f.wait(1.0);
    f.close();
}

/// The cell of the month grid of `at`'s month of the date `days` from `at`.
fn date_cell(at: &LocalDateTime, days: i64) -> u64 {
    let day = poni_core::datetime::days_from_civil(at.year, at.month, at.day);
    (day + days - poni_core::agenda::month_start(at.year, at.month)).max(0) as u64
}

fn shelf(f: &mut Film) {
    use crate::services::imaging::{set_demo, PathKind};
    let kinds = [("C:\\Demo\\Trip\\Trip notes.txt", PathKind::File), ("C:\\Demo\\Pictures\\Harbor.png", PathKind::File), ("C:\\Demo\\Project", PathKind::Folder)];
    let mut all = f.t.shelf_items.clone();
    for (item, (path, _)) in all.iter_mut().zip(kinds) {
        let seen = f.st().shelf_thumbs.get(&item.path).cloned();
        f.st().shelf_thumbs.insert(path.into(), seen.flatten());
        item.path = path.into();
    }
    set_demo(&kinds);
    // The newest one is the one dropped here.
    f.st().store.shelf.items = all[1..].to_vec();
    f.roll();
    f.wait(0.4);
    f.carries = true;
    f.st().page = PageKind::Shelf;
    f.pointer = Point::new(110.0, 190.0);
    for _ in 0..10 {
        f.pointer_alpha += 0.1;
        f.step();
    }
    f.glide(Point::new(14.0, 17.0), 0.5);
    f.st().drag_hover = true;
    f.app.selftest_set_expanded(true);
    f.wait(0.1);
    f.glide(Point::new(120.0, 122.0), 0.5);
    f.wait(0.25);
    f.carries = false;
    f.st().drag_hover = false;
    f.st().store.shelf.items = all.clone();
    f.wait(0.6);
    f.cover();
    let tiles: Vec<WidgetId> = all.iter().map(|i| wid_n("shelf.tile", wid(&pages::shelf::key(&i.path)))).collect();
    for id in tiles.into_iter().take(2) {
        f.glide_to(id, 0.45);
        f.wait(0.45);
    }
    f.close();
}

/// Invented programs: a name, a path that is never opened, a tile's colour.
const APPS: [(&str, &str, u32); 7] = [
    ("Sketchbook", "C:\\Demo\\Sketchbook.exe", 0xF08A5D),
    ("Browser", "C:\\Demo\\Browser.exe", 0x2F80ED),
    ("Code editor", "C:\\Demo\\Editor.exe", 0x7A5CFA),
    ("Chat", "C:\\Demo\\Chat.exe", 0x2BB3A3),
    ("Music player", "C:\\Demo\\Music.exe", 0xE4577C),
    ("Notes", "C:\\Demo\\Notes.exe", 0xF5B942),
    ("Mail", "C:\\Demo\\Mail.exe", 0x4A90E2),
];

fn seed_clips(unix: i64) {
    use poni_core::cliphistory::{Config, Filter, Kind, Meta};
    let (mut items, mut thumbs) = (Vec::new(), HashMap::new());
    let mut add = |app: usize, ago: i64, text: &str, picture: Option<(u32, u32)>, pinned: bool| {
        let id = 100 + items.len() as u64;
        let (name, path, _) = APPS[app];
        items.push(Meta {
            id,
            kind: if picture.is_some() { Kind::Image } else { Kind::Text },
            used: unix - ago,
            pinned,
            hash: id.to_string(),
            bytes: 2_400,
            app: name.into(),
            exe: path.rsplit('\\').next().unwrap_or(path).to_lowercase(),
            path: path.into(),
            preview: text.into(),
            files: Vec::new(),
            width: if picture.is_some() { 1920 } else { 0 },
            height: if picture.is_some() { 1080 } else { 0 },
        });
        if let Some((sky, hill)) = picture {
            thumbs.insert(id, sample_photo(sky, hill));
        }
    };
    add(3, 40, "Meet at the north pier at 18:30, I have both tickets.", None, false);
    add(0, 5 * 60, "", Some((0x4A90E2, 0x3D7A4F)), false);
    add(1, 14 * 60, "https://example.com/harbor/ferry-times", None, false);
    add(2, 50 * 60, "cargo test -p paper-boats --lib", None, true);
    add(5, 2 * 3600, "Blue jacket, sketchbook, two pencils, sandwiches", None, false);
    add(6, 3 * 3600, "Thank you for coming! The talk starts with a short welcome.", None, false);
    let looks = [(0xF08A5D, 0x6A2C70), (0x22D1C3, 0x2F5D62), (0x6C5CE7, 0x2D3561), (0xFFB86B, 0x8C4A2F), (0x87CEEB, 0x55771D), (0x1F3A5F, 0x0F1B2D), (0xE8A0BF, 0x5B4B8A)];
    for (i, look) in looks.into_iter().enumerate() {
        add(0, 5 * 3600 + i as i64 * 7200, "", Some(look), false);
    }
    for (i, text) in ["Ferry: 9:40, 11:10, 14:30", "A square sheet makes the best boat", "Order more ink", "Lighthouse tour, Saturday"].into_iter().enumerate() {
        add(5, 86_400 + i as i64 * 9000, text, None, false);
    }
    crate::services::cliphistory::set_demo(Config { on: true, ..Config::default() }, items, thumbs);
    crate::pages::clipboard::show(Filter::All, "", None, None);
}

fn clipboard(f: &mut Film) {
    f.roll();
    f.wait(0.4);
    f.open(PageKind::Clipboard);
    f.cover();
    f.glide_to(wid_n("clipboard.row", 101), 0.4);
    f.wait(0.3);
    f.scroll(-2);
    f.wait(0.5);
    let pictures = poni_core::cliphistory::Filter::ALL.iter().position(|x| *x == poni_core::cliphistory::Filter::Pictures).unwrap_or(0);
    f.glide_to(wid_n("clipboard.filter", pictures as u64), 0.5);
    f.click();
    f.wait(0.3);
    f.glide(Point::new(60.0, 190.0), 0.4);
    f.wait(0.7);
    f.close();
}

fn tasks(f: &mut Film) {
    f.roll();
    f.wait(0.4);
    f.open(PageKind::Tasks);
    f.glide_to(wid("tasks.input"), 0.35);
    f.click();
    f.type_text("Fold a paper boat");
    f.wait(0.15);
    f.app.selftest_film_key(KeyInput::Enter);
    f.wait(0.55);
    let id = f.st().store.tasks.tasks.iter().find(|t| t.text.starts_with("Sketch")).map_or(0, |t| t.id);
    let row = f.find(wid_n("tasks.row", id));
    // On its box, at the row's left.
    let left = -f.app.island_body().w / 2.0 + pages::PAD + 17.0;
    f.glide(Point::new(left, row.y), 0.4);
    f.click();
    f.wait(0.5);
    f.cover();
    f.wait(0.7);
    f.close();
}

fn focus(f: &mut Film) {
    f.roll();
    f.wait(0.4);
    f.open(PageKind::Focus);
    f.glide_to(wid("focus.toggle"), 0.4);
    f.click();
    f.wait(1.2);
    f.cover();
    f.wait(1.0);
    f.glide_to(wid("focus.reset"), 0.35);
    f.click();
    f.wait(0.6);
    f.close();
}

fn screen_time(at: &LocalDateTime) -> poni_core::screentime::History {
    let mut h = poni_core::screentime::History::default();
    let mut add = |app: usize, days: i64, hour: u8, minute: u8, minutes: u64| {
        let (name, path, _) = APPS[app];
        let a = poni_core::screentime::App { key: path.to_lowercase(), name: name.into(), path: path.into() };
        h.add(&a, &LocalDateTime { hour, minute, second: 0, ..at.add_days(-days) }, minutes * 60_000);
    };
    for (app, hour, minute, minutes) in [(1, 7, 50, 22), (3, 7, 58, 6), (0, 8, 40, 34), (4, 8, 55, 12), (2, 9, 45, 41), (5, 9, 58, 9), (0, 10, 22, 18)] {
        add(app, 0, hour, minute, minutes);
    }
    for days in 1..=6 {
        let k = [0, 5, 6, 4, 7, 3, 2][days as usize];
        for hour in 9..9 + k {
            add((hour as usize + days as usize) % APPS.len(), days, hour, 50, 38);
        }
    }
    h
}

fn screentime(f: &mut Film) {
    f.roll();
    f.wait(0.4);
    f.open(PageKind::ScreenTime);
    f.cover();
    // Along the morning's bars: 8, 9 and 10 o'clock.
    let left = -f.app.island_body().w / 2.0 + pages::PAD;
    let y = 210.0;
    f.glide(Point::new(left + 96.0, y), 0.45);
    f.wait(0.25);
    f.glide(Point::new(left + 124.0, y), 0.5);
    f.wait(0.4);
    f.glide_to(wid("screentime.week"), 0.45);
    f.click();
    f.wait(0.4);
    f.glide(Point::new(left + 100.0, y), 0.5);
    f.wait(0.5);
    f.close();
}

fn profile(f: &mut Film) {
    f.roll();
    f.wait(0.4);
    f.open(PageKind::Profile);
    f.cover();
    f.wait(0.2);
    for i in [1, 2] {
        f.glide_to(wid_n("profile.net", i), 0.4);
        f.click();
        // Off the buttons, so their names go.
        f.glide(Point::new(60.0, 152.0), 0.3);
        f.wait(0.6);
    }
    f.close();
}

/// The agents go on: a test run ends, an edit begins.
fn ai(f: &mut Film) {
    let done = |s: &mut Vec<Step>, into: &mut Vec<Step>, at: f64, lines| {
        if let Some(mut step) = s.pop() {
            (step.ended, step.how, step.lines) = (Some(at), How::Done, lines);
            into.insert(0, step);
        }
    };
    let next = |key, act, what: &str, at| Step { key, act, what: what.into(), lines: None, began: at, ended: None, how: How::Running };
    f.roll();
    f.wait(0.4);
    f.open(PageKind::Ai);
    f.cover();
    f.glide(Point::new(-130.0, 200.0), 0.4);
    f.wait(0.5);
    let at = f.unix as f64 + f.now();
    f.st().agent_live.edit(|p| {
        let (mut now, mut was) = (std::mem::take(&mut p[1].now), std::mem::take(&mut p[1].done));
        done(&mut now, &mut was, at, Some((64, 9)));
        now.push(next(5001, Act::Run, "cargo build", at));
        (p[1].now, p[1].done) = (now, was);
    });
    f.wait(0.9);
    let at = f.unix as f64 + f.now();
    f.st().agent_live.edit(|p| {
        let (mut now, mut was) = (std::mem::take(&mut p[0].now), std::mem::take(&mut p[0].done));
        done(&mut now, &mut was, at, None);
        now.push(next(5002, Act::Edit, "folds.rs", at));
        (p[0].now, p[0].done) = (now, was);
    });
    f.wait(0.8);
    f.scroll(-3);
    f.wait(1.1);
    f.close();
}

fn weather(f: &mut Film) {
    f.roll();
    f.wait(0.4);
    f.open(PageKind::Weather);
    f.wait(0.2);
    f.cover();
    f.glide_to(wid("weather.now"), 0.5);
    f.wait(0.2);
    f.click();
    f.wait(0.5);
    f.glide(Point::new(40.0, 125.0), 0.35);
    f.scroll(-3);
    f.wait(0.9);
    f.close();
}

/// The `i`-th second of the invented minute (it goes on past its end).
fn second(i: usize) -> Reading {
    const MIB: f64 = 1024.0 * 1024.0;
    let t = i as f32;
    let hill = |at: f32, len: f32| if (at..at + len).contains(&(t % 60.0)) { ((t % 60.0 - at) / len * std::f32::consts::PI).sin() } else { 0.0 };
    let s = Sample {
        cpu: 0.22 + 0.06 * (t / 4.3).sin() + 0.03 * (t / 1.7 + 1.1).sin() + 0.24 * hill(38.0, 8.0) + 0.12 * hill(1.0, 6.0),
        gpu: 0.24 + 0.08 * (t / 5.1 + 0.4).sin() + 0.04 * (t / 2.3).sin() + 0.28 * hill(18.0, 14.0),
        mem: 0.6 + 0.012 * (t / 6.0).sin(),
        read: MIB * f64::from(0.4 + 5.0 * hill(12.0, 6.0) + 2.0 * hill(41.0, 5.0)),
        write: MIB * f64::from(0.2 + 1.6 * hill(20.0, 9.0)),
        down: MIB * f64::from(0.3 + 3.0 * hill(5.0, 14.0) + 1.5 * hill(46.0, 10.0)),
        up: MIB * f64::from(0.05 + 0.5 * hill(25.0, 8.0)),
        t,
    };
    let mut r = sample_reading(true, &s);
    if let Some(g) = r.gpu.as_mut() {
        g.name = "Graphics".into();
    }
    let apps = |mut order: Vec<(usize, f32, u64)>, by_memory: bool| -> Vec<AppUse> {
        if by_memory {
            order.sort_by_key(|a| std::cmp::Reverse(a.2));
        }
        order
            .into_iter()
            .map(|(k, cpu, mb)| {
                let (name, path, _) = APPS[k];
                AppUse { image: path.rsplit('\\').next().unwrap_or(path).to_lowercase(), name: name.into(), path: Some(path.into()), pid: 1000 + k as u64, cpu, memory: mb << 20, io: f64::from(cpu) * 9.0e6, processes: 1 }
            })
            .collect()
    };
    let list = vec![(1, 0.30 * s.cpu, 2_150), (2, 0.21 * s.cpu, 940), (0, 0.15 * s.cpu, 1_310), (4, 0.09 * s.cpu, 412), (3, 0.05 * s.cpu, 520), (5, 0.02 * s.cpu, 96), (6, 0.01 * s.cpu, 210)];
    (r.top_cpu, r.top_memory, r.top_io) = (apps(list.clone(), false), apps(list.clone(), true), apps(list, false));
    r
}

fn a_reading_a_second(app: &mut App, t: f64) {
    if (t / STEP).round() as usize % 100 == 0 {
        app.st.system.push(second(HISTORY_LEN + t.round() as usize));
    }
}

fn system(f: &mut Film) {
    f.goes_on = Some(a_reading_a_second);
    f.roll();
    f.wait(0.4);
    f.open(PageKind::System);
    f.cover();
    f.wait(0.7);
    for m in [Module::Gpu, Module::Memory] {
        let i = Module::ALL.iter().position(|x| *x == m).unwrap_or(0);
        f.glide_to(wid_n("system-module", i as u64), 0.4);
        f.click();
        f.wait(0.95);
    }
    f.close();
}

const SAID: &str = "Fold the poster drafts and bring them to the pier at noon.";

fn speech(app: &mut App, t: f64) {
    let st = &mut app.st;
    if st.voice.phase == crate::voice_ui::Phase::Listening && (t / STEP).round() as usize % 7 == 0 {
        let t = t as f32;
        st.voice.level((0.42 + 0.3 * (t * 9.0).sin() + 0.22 * (t * 23.0 + 1.0).sin()).clamp(0.08, 1.0));
    }
}

fn voice(f: &mut Film) {
    use crate::voice_ui::Phase;
    f.goes_on = Some(speech);
    f.roll();
    f.wait(0.4);
    let now = f.start + f.now();
    let v = &mut f.st().voice;
    (v.phase, v.since, v.levels) = (Phase::Listening, now, Default::default());
    f.wait(0.6);
    let words: Vec<&str> = SAID.split(' ').collect();
    for i in 1..=words.len() {
        f.st().voice.text = words[..i].join(" ");
        f.wait(0.15);
    }
    f.wait(0.15);
    f.st().voice.length = Some(2.8);
    f.st().voice.phase = Phase::Finishing;
    f.wait(0.25);
    let now = f.start + f.now();
    let v = &mut f.st().voice;
    (v.phase, v.typed, v.card_until) = (Phase::Done, true, now + 30.0);
    v.history.add(SAID, 9);
    f.wait(1.0);
    f.st().voice.phase = Phase::Idle;
    f.wait(0.3);
    f.open(PageKind::Voice);
    f.cover();
    f.glide_to(wid_n("voice.row", 0), 0.45);
    f.wait(0.8);
    f.close();
}

/// A day's code as it comes: lines, a commit, its push, a pull.
fn code_today(f: &mut Film) {
    let lines = |added, removed| Lines { added, removed };
    let tell = |f: &mut Film, today: Today, news: Option<(What, u32, Option<Lines>)>| {
        let now = f.start + f.now();
        let news = news.map(|(what, commits, lines)| News { what, repo: "paper-boats".into(), commits: Some(commits), lines }).into_iter().collect();
        f.st().code.report(crate::services::code_today::Report { today, news, ..Default::default() }, true, now);
    };
    let day = |commits, pushes, pulls, l| Today { commits, pushes, pulls, lines: l };
    f.roll();
    f.wait(0.5);
    tell(f, day(0, 0, 0, lines(38, 9)), None);
    f.wait(0.9);
    tell(f, day(1, 0, 0, lines(46, 12)), Some((What::Commit, 1, Some(lines(46, 12)))));
    f.wait(1.5);
    f.cover();
    f.wait(1.3);
    tell(f, day(1, 1, 0, lines(46, 12)), Some((What::Push, 1, None)));
    f.wait(2.8);
    tell(f, day(1, 1, 1, lines(46, 12)), Some((What::Pull, 3, None)));
    f.wait(4.2);
    f.st().code.clear();
    f.wait(0.6);
}

/// Every mini notice, one after another, with the two pop-ups that were there
/// before them (headphones and the charger) in their places. Each stays a
/// little shorter than in the app.
fn mini_notices(f: &mut Film) {
    use poni_core::mini::{Copied, Mini};
    const EACH: f64 = 1.4;
    let (_, path, _) = APPS[0];
    let mini = |f: &mut Film, m: Mini| {
        let now = f.start + f.now();
        f.st().hud = None;
        f.st().mini.clear();
        f.st().mini.push(m, now);
        f.wait(EACH);
    };
    let pop_up = |f: &mut Film, kind: HudKind| {
        let until = f.start + f.now() + 30.0;
        f.st().mini.clear();
        f.st().hud = Some(Hud { kind, until });
        f.wait(EACH);
    };
    f.roll();
    f.wait(0.6);
    mini(f, Mini::Copied(Copied::Text));
    mini(f, Mini::Copied(Copied::Picture));
    mini(f, Mini::Copied(Copied::Link));
    mini(f, Mini::Copied(Copied::Files(3)));
    mini(f, Mini::Opened { name: APPS[0].0.into(), path: path.into() });
    mini(f, Mini::Screenshot);
    mini(f, Mini::Downloaded { name: "paper-boats.zip".into(), count: 1 });
    pop_up(f, HudKind::Bluetooth { name: "Headphones".into(), connected: true, battery: Some(80), audio: true });
    mini(f, Mini::Usb);
    pop_up(f, HudKind::Charging { percent: 76, plugged: true });
    mini(f, Mini::Layout { from: "EN".into(), to: "RU".into() });
    mini(f, Mini::Caps(true));
    f.st().mini.clear();
    f.wait(1.2);
}

/// Claude starts, Codex joins, Claude asks, both finish.
fn agents(f: &mut Film) {
    use poni_core::agent_activity::{Mark, Marks, State};
    let set = |f: &mut Film, claude: Option<State>, codex: Option<State>, secs: f64| {
        let mark = |s: Option<State>| s.map(|state| Mark { state, count: 1 });
        let now = f.start + f.now();
        f.st().agents.set(Marks { claude: mark(claude), codex: mark(codex) }, now);
        f.wait(secs);
    };
    f.roll();
    f.wait(0.5);
    set(f, Some(State::Working), None, 1.3);
    set(f, Some(State::Working), Some(State::Working), 1.0);
    f.cover();
    f.wait(0.9);
    set(f, Some(State::Waiting), Some(State::Working), 1.2);
    set(f, Some(State::Finished), Some(State::Finished), 1.0);
    set(f, None, None, 0.7);
}
