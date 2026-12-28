//! User settings, stored as JSON next to the data store.

use crate::ielts::Spice;
use crate::pomodoro::PomodoroConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdleStyle {
    /// Small pill with a clock and battery ring.
    Clock,
    /// Small blank pill (like a MacBook notch).
    Minimal,
    /// A friendly pair of blinking eyes.
    Eyes,
    /// Nothing visible until the cursor reaches the top edge.
    Hidden,
    /// A wider pill like a status bar: the date and time, the volume and
    /// the battery (the Pill theme; the other themes show the clock).
    Status,
}

/// How big the closed island is: the clock or other idle look, and the live
/// activities (Windows; a Mac's island follows its notch). The Hidden look's
/// strip is the same in all of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClosedSize {
    /// As small as its content.
    Compact,
    /// About a MacBook's notch.
    #[default]
    Mac,
    /// Roomier still.
    Large,
}

/// The light along the open island's bottom edge on the Music page, in the
/// album cover's colours (Classic and Pill themes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicLight {
    /// A soft light with a gently swelling top edge.
    #[default]
    Glow,
    /// Thin glowing lines with translucent fills between them.
    Waves,
    Off,
}

/// The accent colour: the theme's own (Windows' accent in most themes), or one
/// picked from a small palette.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccentChoice {
    #[default]
    Theme,
    Blue,
    Purple,
    Pink,
    Red,
    Orange,
    Yellow,
    Green,
    Graphite,
}

impl AccentChoice {
    pub const ALL: [AccentChoice; 9] = [
        AccentChoice::Theme,
        AccentChoice::Blue,
        AccentChoice::Purple,
        AccentChoice::Pink,
        AccentChoice::Red,
        AccentChoice::Orange,
        AccentChoice::Yellow,
        AccentChoice::Green,
        AccentChoice::Graphite,
    ];

    pub fn name(self) -> &'static str {
        match self {
            AccentChoice::Theme => "Theme",
            AccentChoice::Blue => "Blue",
            AccentChoice::Purple => "Purple",
            AccentChoice::Pink => "Pink",
            AccentChoice::Red => "Red",
            AccentChoice::Orange => "Orange",
            AccentChoice::Yellow => "Yellow",
            AccentChoice::Green => "Green",
            AccentChoice::Graphite => "Graphite",
        }
    }

    /// The colour as 0xRRGGBB (Windows' dark-mode accents); None follows the theme.
    pub fn rgb(self) -> Option<u32> {
        match self {
            AccentChoice::Theme => None,
            AccentChoice::Blue => Some(0x0A84FF),
            AccentChoice::Purple => Some(0xBF5AF2),
            AccentChoice::Pink => Some(0xFF375F),
            AccentChoice::Red => Some(0xFF453A),
            AccentChoice::Orange => Some(0xFF9F0A),
            AccentChoice::Yellow => Some(0xFFD60A),
            AccentChoice::Green => Some(0x30D158),
            AccentChoice::Graphite => Some(0x98989D),
        }
    }
}

/// The open island's corner radius (DIPs): the default and its limits. 26 keeps
/// the header's round tabs (radius 14, 12 in) concentric with the outline.
pub const CORNER_RADIUS: f32 = 26.0;
pub const CORNER_RADIUS_RANGE: (f32, f32) = (8.0, 40.0);
/// Fine adjustment of the closed island over its size preset (DIPs).
pub const CLOSED_EXTRA_W_RANGE: (f32, f32) = (-40.0, 80.0);
pub const CLOSED_EXTRA_H_RANGE: (f32, f32) = (-4.0, 8.0);
/// The island's background, no more see-through than text stays readable on.
pub const OPACITY_RANGE: (f32, f32) = (0.75, 1.0);

/// `items` as the person ordered them: those named in `order` (by key) swap
/// among the places they hold by default, in that order. Keys nothing has are
/// ignored, and items not named keep their default places.
pub fn ordered<T: Copy>(items: &[T], key: impl Fn(T) -> &'static str, order: &[String]) -> Vec<T> {
    let rank = |t: T| order.iter().position(|k| k == key(t));
    let mut named: Vec<(usize, T)> = items.iter().filter_map(|&t| rank(t).map(|r| (r, t))).collect();
    named.sort_by_key(|&(r, _)| r);
    let mut next = named.into_iter();
    items.iter().map(|&t| if rank(t).is_some() { next.next().map_or(t, |(_, n)| n) } else { t }).collect()
}

/// How the island looks. Pages and live activities work the same in every theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// The plain black island.
    #[default]
    Classic,
    /// Oyen, the Oyenza cat, lives in the island: he peeks over its edge
    /// while it rests, bobs to the music and takes Oyen's orange as accent.
    Oyen,
    /// Liquid glass: the island bends, frosts and tints what's under it.
    Glass,
    /// Pill: the island floats a little below the top edge as a black
    /// capsule, with its own layouts: the time and battery at rest, the song
    /// while music plays, a rounded card when it opens.
    Pill,
    /// Diorama: the Pill theme's floating island, and at rest a small
    /// window onto a pixel-art place that keeps the day's hours: a house, a
    /// tree, the sun and the moon on their way across, and a glass ball
    /// that rolls from the house to the tree when night falls
    /// (`crates/studio-diorama`). Everything else is Pill's.
    Diorama,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorChoice {
    Primary,
    /// The monitor under the cursor when Poni starts.
    Cursor,
}

/// Bumped when defaults change in a way existing files should pick up.
pub const SETTINGS_VERSION: u32 = 5;

fn version_zero() -> u32 {
    0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Missing in files written before versioning (treated as 0).
    #[serde(default = "version_zero")]
    pub settings_version: u32,
    pub theme: Theme,
    pub idle_style: IdleStyle,
    /// The closed island's size. Missing in older files: Mac.
    pub closed_size: ClosedSize,
    /// Fine adjustment of the closed island's width and height (Mac and Large).
    pub closed_extra_w: f32,
    pub closed_extra_h: f32,
    /// The open island's corner radius.
    pub corner_radius: f32,
    pub accent: AccentChoice,
    /// The Music page's light. Missing in older files: Glow.
    pub music_light: MusicLight,
    /// The island's background (1 = solid; the Glass theme has its own).
    pub background_opacity: f32,
    /// Tabs in the order picked, by page key ([`ordered`]). Empty: the default.
    pub tab_order: Vec<String>,
    pub use_24h: bool,
    /// Delay before hover expands the island.
    pub hover_delay_ms: u32,
    /// Grace period after the cursor leaves before collapsing (0 = the
    /// island starts closing on the next frame).
    pub collapse_delay_ms: u32,
    /// Width of the expanded island in DIPs (bigger = roomier pages).
    pub expanded_width: f32,
    pub hide_in_fullscreen: bool,
    /// Step aside over maximized windows: the resting island turned into the
    /// Hidden look's invisible strip while an app window reached the top of
    /// the screen under it. 0.2.4 and 0.2.5 did it by default and it read as
    /// the island vanishing, so it's gone from the menu and Settings and
    /// always off (`sanitized`); the Hidden idle look is the way to keep the
    /// top edge clear. The key stays so files from those versions still load.
    pub step_aside: bool,
    pub monitor: MonitorChoice,
    /// Where the island sits along the top edge once dragged there: its
    /// centre as a share of the monitor's width (0 the left edge, 1 the
    /// right), kept on screen ([`crate::spot`]). None: the middle.
    pub island_x: Option<f32>,
    pub show_media_activity: bool,
    pub lyrics: bool,
    /// Romanized "pronunciation" line under Japanese, Korean and Chinese lyrics.
    pub lyrics_pronunciation: bool,
    /// Shift synced lyrics: positive shows each line earlier (ms).
    pub lyrics_offset_ms: i32,
    pub hud_volume: bool,
    pub hud_power: bool,
    pub hud_bluetooth: bool,
    pub sounds: bool,
    /// Page shown first when expanding ("media", "today", "health", "shelf", "tasks", "focus", "ai", "oyenza").
    pub start_page: String,
    /// Remember the last page instead of `start_page`.
    pub remember_page: bool,
    /// Tabs taken off the header's row in Settings, by page key: Music,
    /// Today, Shelf, Tasks and Focus can go, and Notifications, which is off
    /// while its key is here. Keys this version doesn't know are kept, so a
    /// newer Studio's choices survive a save.
    pub hidden_tabs: Vec<String>,
    pub pomodoro: PomodoroConfig,
    /// Oyenza (once signed in): show sums and senders on the island straight
    /// away. Off: they wait for a click on Show, so a shared screen shows none.
    pub oyenza_show_amounts: bool,
    /// Keep the System page's charts going while it's closed (a light reading
    /// of the kernel counters once a second), so they're full when it opens.
    /// Only while the System add-on is on ([`Settings::system_history_on`]).
    pub system_history: bool,
    /// Add-ons switched on, by id (`poni_core::addons`). Ids this version
    /// doesn't know are kept, so a newer Poni's choices survive a save.
    pub addons: BTreeMap<String, bool>,
    /// The Prayer times add-on's choices.
    pub prayer: PrayerSettings,
    /// The Caffeine add-on's choices: bedtime, half-life, the limits, the reminder.
    pub caffeine: crate::caffeine::Prefs,
    /// Show over games: while a full-screen app is in front, the island
    /// shows its frame rate, the GPU's load and temperature and the CPU's
    /// load. Turning it on also keeps the island on top of full-screen apps.
    pub game_stats: bool,
    /// Show over games, readout only for a few seconds (when the game comes
    /// to the front, when the frame rate drops sharply, on Alt+Shift+F),
    /// then the island hides and Windows sends the game's frames straight to
    /// the screen. Off (the default), the readout stays while the game is in
    /// front. Its own name: the corner test build wrote `game_readout`
    /// ("peek" as its default) into the files of the people who tried it.
    pub game_peek: bool,
    /// The AI tab's choices (its readers are the `studio-usage` crate).
    pub usage: UsageSettings,
    /// The Record page's choices (Oyenza Studio Recorder).
    pub record: RecordSettings,
    /// Notifications' choices: which apps the island shows, and
    /// whether who it's from and the message show at once.
    pub notifications: crate::notifications::NotificationSettings,
    /// How Oyen talks on the IELTS page (Sopan, Gaul or Ngegas, the default).
    pub ielts_spice: Spice,
    /// Meeting notes' live words (Studio Pro): the meeting's sound also goes
    /// to Soniox while it is recorded, and the words show as people talk.
    /// Off until the person turns it on (`poni_core::notes_live`).
    pub notes_live: bool,
}

/// What the AI tab shows and whether it gives heads-up notices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageSettings {
    /// Services the person hid, by key (`studio_usage::ProviderId::key`). Keys this
    /// version doesn't know are kept, so a newer Studio's choices survive a save.
    pub hidden: Vec<String>,
    /// Services shown even when nothing of them is on this computer (the
    /// ones that take a typed key), by key.
    pub added: Vec<String>,
    /// Heads-up notices: a limit getting close, running out or coming back.
    /// Off (the default), the tab reads only while it is open.
    pub notices: bool,
    /// The notice for a limit getting close comes once this much of it is used (percent).
    pub near_pct: u8,
}

impl Default for UsageSettings {
    fn default() -> Self {
        Self { hidden: Vec::new(), added: Vec::new(), notices: false, near_pct: 80 }
    }
}

/// What the Record page records next: its last picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordSettings {
    pub target: crate::recorder::Target,
    pub camera: bool,
    pub microphone: bool,
    pub system_audio: bool,
}

impl Default for RecordSettings {
    fn default() -> Self {
        Self { target: crate::recorder::Target::Screen, camera: false, microphone: true, system_audio: false }
    }
}

impl RecordSettings {
    pub fn inputs(&self) -> crate::recorder::Inputs {
        crate::recorder::Inputs { camera: self.camera, microphone: self.microphone, system_audio: self.system_audio }
    }
}

/// What plays when a prayer's time comes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrayerSound {
    /// The adzan recording (Subuh plays the tone: the recording isn't Subuh's adzan).
    Adzan,
    /// A short system tone.
    #[default]
    Tone,
    Silent,
}

/// Whose prayer times and Hijri dates the add-on follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrayerFollow {
    /// Kemenag RI: its times, and the government's Hijri calendar (MABIMS, isbat).
    #[default]
    Kemenag,
    /// Muhammadiyah: Majelis Tarjih's times (Subuh at 18°) for Indonesian
    /// places, and the Kalender Hijriah Global Tunggal (KHGT) everywhere.
    Muhammadiyah,
}

impl PrayerFollow {
    pub fn calendar(self) -> crate::hijri::Calendar {
        match self {
            PrayerFollow::Kemenag => crate::hijri::Calendar::Kemenag,
            PrayerFollow::Muhammadiyah => crate::hijri::Calendar::Khgt,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrayerSettings {
    /// The place the times are for: its id in the add-on's place list, or
    /// "w:lat,lng" for a city abroad. None until one is found or picked.
    pub place: Option<String>,
    /// That city abroad as its own few lines (`prayer::World::excerpt`): its
    /// name, country, point and clock, so its times need nothing online.
    pub world_place: Option<String>,
    /// Let Windows' location pick the nearest place, and pick again when the
    /// PC moves. Picking a place by hand turns this off.
    pub follow_location: bool,
    pub sound: PrayerSound,
    /// Minutes before each prayer the island counts down (0 = no countdown).
    pub remind_before_min: u32,
    /// Pause music that is playing when the adzan starts (it stays paused).
    pub pause_music: bool,
    /// Kemenag's times and calendar, or Muhammadiyah's.
    pub follow: PrayerFollow,
}

impl Default for PrayerSettings {
    fn default() -> Self {
        Self {
            place: None,
            world_place: None,
            follow_location: true,
            sound: PrayerSound::Tone,
            remind_before_min: 10,
            pause_music: true,
            follow: PrayerFollow::Kemenag,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            settings_version: SETTINGS_VERSION,
            theme: Theme::Classic,
            idle_style: IdleStyle::Clock,
            closed_size: ClosedSize::Mac,
            closed_extra_w: 0.0,
            closed_extra_h: 0.0,
            corner_radius: CORNER_RADIUS,
            accent: AccentChoice::Theme,
            music_light: MusicLight::Glow,
            background_opacity: 1.0,
            tab_order: Vec::new(),
            use_24h: true,
            hover_delay_ms: 220,
            collapse_delay_ms: 0,
            expanded_width: 620.0,
            hide_in_fullscreen: true,
            step_aside: false,
            monitor: MonitorChoice::Primary,
            island_x: None,
            show_media_activity: true,
            lyrics: true,
            lyrics_pronunciation: true,
            lyrics_offset_ms: 0,
            hud_volume: true,
            hud_power: true,
            hud_bluetooth: true,
            sounds: true,
            start_page: "media".into(),
            remember_page: true,
            hidden_tabs: Vec::new(),
            pomodoro: PomodoroConfig::default(),
            oyenza_show_amounts: false,
            system_history: true,
            addons: BTreeMap::new(),
            prayer: PrayerSettings::default(),
            caffeine: crate::caffeine::Prefs::default(),
            game_stats: false,
            game_peek: false,
            usage: UsageSettings::default(),
            record: RecordSettings::default(),
            notifications: crate::notifications::NotificationSettings::default(),
            ielts_spice: Spice::default(),
            notes_live: false,
        }
    }
}

impl Settings {
    /// Show over games needs the island on top of full-screen apps, so the
    /// two follow each other: turning the readout on picks Stay on top, and
    /// picking Hide afterwards turns the readout off. `before` is the state
    /// the change started from.
    pub fn pair_game_stats(&mut self, before: &Settings) {
        if !(self.game_stats && self.hide_in_fullscreen) {
            return;
        }
        if before.game_stats && !before.hide_in_fullscreen {
            self.game_stats = false;
        } else {
            self.hide_in_fullscreen = false;
        }
    }

    /// The appearance's numbers within their limits, the tab order without repeats.
    pub fn sanitize_appearance(&mut self) {
        let within = |v: f32, (lo, hi): (f32, f32), or: f32| if v.is_finite() { v.clamp(lo, hi) } else { or };
        self.corner_radius = within(self.corner_radius, CORNER_RADIUS_RANGE, CORNER_RADIUS);
        self.closed_extra_w = within(self.closed_extra_w, CLOSED_EXTRA_W_RANGE, 0.0);
        self.closed_extra_h = within(self.closed_extra_h, CLOSED_EXTRA_H_RANGE, 0.0);
        self.background_opacity = within(self.background_opacity, OPACITY_RANGE, 1.0);
        let mut seen: Vec<String> = Vec::new();
        for k in std::mem::take(&mut self.tab_order) {
            if seen.len() < 64 && !seen.contains(&k) {
                seen.push(k);
            }
        }
        self.tab_order = seen;
    }

    /// Back to the default look (the theme, the idle look and the tabs stay).
    pub fn reset_appearance(&mut self) {
        let d = Settings::default();
        self.closed_size = d.closed_size;
        self.closed_extra_w = d.closed_extra_w;
        self.closed_extra_h = d.closed_extra_h;
        self.corner_radius = d.corner_radius;
        self.accent = d.accent;
        self.background_opacity = d.background_opacity;
        self.expanded_width = d.expanded_width;
    }

    /// Is the add-on `id` switched on? One taken down for now
    /// (`addons::TAKEN_DOWN`) never is, whatever the file says; the file
    /// keeps the choice.
    pub fn addon_on(&self, id: &str) -> bool {
        !crate::addons::taken_down(id) && self.addons.get(id).copied().unwrap_or(false)
    }

    pub fn set_addon(&mut self, id: &str, on: bool) {
        self.addons.insert(id.to_string(), on);
    }

    /// The System add-on is on: the System tab shows.
    pub fn system_on(&self) -> bool {
        self.addon_on(crate::addons::SYSTEM.id)
    }

    /// The System page's readings go on while it's closed: its history
    /// switch, and only while System itself is on.
    pub fn system_history_on(&self) -> bool {
        self.system_on() && self.system_history
    }

    /// Has the person never switched the add-on `id` on or off? An add-on
    /// that switches itself on when first needed (Japanese readings) does so
    /// only then: one switched off by hand stays off.
    pub fn addon_unset(&self, id: &str) -> bool {
        !self.addons.contains_key(id)
    }

    /// Screen recorder: on once Oyenza Studio Recorder is `installed`, unless
    /// the person switched it off (installing the recorder is the switch).
    pub fn recorder_on(&self, installed: bool) -> bool {
        installed && self.addons.get(crate::addons::SCREEN_RECORDER.id).copied().unwrap_or(true)
    }

    /// AI usage is on for an account with Studio Pro (`pro`): the AI tab shows
    /// and its readers may run. It comes on with Pro, until switched off.
    pub fn ai_usage_on(&self, pro: bool) -> bool {
        pro && self.addons.get(crate::addons::AI_USAGE.id).copied().unwrap_or(true)
    }

    /// Clamp values a user may have hand-edited into nonsense.
    pub fn sanitized(mut self) -> Self {
        // Only untouched old defaults move.
        // v2: hover opens after a 220 ms dwell (140 ms caught pointers on
        // their way to browser tabs).
        if self.settings_version < 2 && self.hover_delay_ms == 140 {
            self.hover_delay_ms = 220;
        }
        // v3: the island closes as soon as the pointer leaves it (the old
        // 380 ms grace read as lag; coming back while it closes reopens it).
        if self.settings_version < 3 && self.collapse_delay_ms == 380 {
            self.collapse_delay_ms = 0;
        }
        // v4: Clipboard history became an add-on, off by default (it left the
        // app after 0.2.8, and its old `clipboard_history` key is dropped on
        // the next save). A Clipboard start page opens Music.
        if self.settings_version < 4 && self.start_page == "clipboard" {
            self.start_page = "media".into();
        }
        // v5: Notifications left the add-ons (it's on wherever Windows lets the
        // copy read notifications, and its chip in Settings' tabs row switches
        // it off). One switched off by hand as an add-on stays off, as a hidden
        // tab. Its old key stays in the file, unread, as keys this version
        // doesn't know do.
        if self.settings_version < 5 && self.addons.get("notifications") == Some(&false) && !self.hidden_tabs.iter().any(|k| k == "notifications") {
            self.hidden_tabs.push("notifications".into());
        }
        self.settings_version = self.settings_version.max(SETTINGS_VERSION);
        // Step aside is no longer offered: the island stays over maximized windows.
        self.step_aside = false;
        // Show over games needs the island on top of full-screen apps.
        if self.game_stats {
            self.hide_in_fullscreen = false;
        }
        self.hover_delay_ms = self.hover_delay_ms.min(2000);
        self.lyrics_offset_ms = self.lyrics_offset_ms.clamp(-5000, 5000);
        self.collapse_delay_ms = self.collapse_delay_ms.min(5000);
        if !self.expanded_width.is_finite() {
            self.expanded_width = 620.0;
        }
        self.expanded_width = self.expanded_width.clamp(480.0, 900.0);
        self.sanitize_appearance();
        self.island_x = self.island_x.filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 1.0));
        let p = &mut self.pomodoro;
        p.focus_min = p.focus_min.clamp(1, 180);
        p.short_break_min = p.short_break_min.clamp(1, 60);
        p.long_break_min = p.long_break_min.clamp(1, 120);
        p.long_every = p.long_every.min(12);
        self.prayer.remind_before_min = self.prayer.remind_before_min.min(60);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_json_fills_defaults() {
        // An old file's "water" block (the page Health replaced) is ignored.
        let s: Settings = serde_json::from_str(r#"{"idle_style":"eyes","water":{"goal_ml":1500}}"#).unwrap();
        assert_eq!(s.idle_style, IdleStyle::Eyes);
        assert_eq!(s.pomodoro.focus_min, 25);
    }

    #[test]
    fn addons_are_off_until_switched_on_and_unknown_ones_survive() {
        let mut s = Settings::default();
        assert!(!s.addon_on("sholat"));
        s.set_addon("sholat", true);
        assert!(s.addon_on("sholat"));
        // A newer Poni's add-on stays in the file when this one saves it.
        let s: Settings = serde_json::from_str(r#"{"addons":{"sholat":true,"future":true}}"#).unwrap();
        assert!(s.addon_on("sholat"));
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(back.addon_on("future"));
        // Files from before add-ons have none on.
        let old: Settings = serde_json::from_str(r#"{"settings_version":3}"#).unwrap();
        assert!(old.addons.is_empty());
    }

    #[test]
    fn an_addon_switched_off_by_hand_is_no_longer_unset() {
        let mut s = Settings::default();
        assert!(s.addon_unset("ja"));
        s.set_addon("ja", true);
        assert!(!s.addon_unset("ja"));
        s.set_addon("ja", false);
        assert!(!s.addon_unset("ja"), "off by hand: the person's word, kept");
        assert!(!s.addon_on("ja"));
        // It survives a save and a load.
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(!back.addon_unset("ja"));
    }

    #[test]
    fn prayer_defaults_follow_location_with_a_tone_ten_minutes_before() {
        let p = Settings::default().prayer;
        assert_eq!((p.place, p.follow_location, p.sound, p.remind_before_min, p.pause_music), (None, true, PrayerSound::Tone, 10, true));
        let s: Settings = serde_json::from_str(r#"{"prayer":{"place":"jakarta","sound":"adzan","remind_before_min":600}}"#).unwrap();
        let s = s.sanitized();
        assert_eq!((s.prayer.place.as_deref(), s.prayer.sound, s.prayer.remind_before_min), (Some("jakarta"), PrayerSound::Adzan, 60));
        assert!(s.prayer.follow_location);
        assert_eq!(s.prayer.follow, PrayerFollow::Kemenag, "settings from before the choice follow Kemenag");
        let m: Settings = serde_json::from_str(r#"{"prayer":{"follow":"muhammadiyah"}}"#).unwrap();
        assert_eq!(m.prayer.follow, PrayerFollow::Muhammadiyah);
        assert!(serde_json::to_string(&m).unwrap().contains(r#""follow":"muhammadiyah""#));
    }

    #[test]
    fn theme_defaults_to_classic() {
        // Files written before themes existed keep the black island.
        let s: Settings = serde_json::from_str(r#"{"idle_style":"eyes"}"#).unwrap();
        assert_eq!(s.theme, Theme::Classic);
        let s: Settings = serde_json::from_str(r#"{"theme":"oyen"}"#).unwrap();
        assert_eq!(s.theme, Theme::Oyen);
        let s: Settings = serde_json::from_str(r#"{"theme":"glass"}"#).unwrap();
        assert_eq!(s.theme, Theme::Glass);
        let s: Settings = serde_json::from_str(r#"{"theme":"pill"}"#).unwrap();
        assert_eq!(s.theme, Theme::Pill);
        let s: Settings = serde_json::from_str(r#"{"theme":"diorama"}"#).unwrap();
        assert_eq!(s.theme, Theme::Diorama);
    }

    #[test]
    fn every_theme_is_written_by_its_name_and_read_back() {
        // No `_` arm: a theme added to the enum stops this compiling until
        // it has its name here, and then the loop below asks for it.
        let name = |t: Theme| match t {
            Theme::Classic => "classic",
            Theme::Oyen => "oyen",
            Theme::Glass => "glass",
            Theme::Pill => "pill",
            Theme::Diorama => "diorama",
        };
        for theme in [Theme::Classic, Theme::Oyen, Theme::Glass, Theme::Pill, Theme::Diorama] {
            let s = Settings { theme, ..Settings::default() };
            let j = serde_json::to_string(&s).unwrap();
            assert!(j.contains(&format!(r#""theme":"{}""#, name(theme))), "{theme:?}: {j}");
            let back: Settings = serde_json::from_str(&j).unwrap();
            assert_eq!(back, s, "{theme:?}");
            // It survives the clean-up a loaded file goes through.
            assert_eq!(back.sanitized().theme, theme);
        }
        // A theme this version doesn't know is not read as another one: the
        // file doesn't parse, and `store::load_json` sets it aside for its
        // backup (or the defaults), as it does a damaged file.
        assert!(serde_json::from_str::<Settings>(r#"{"theme":"snowglobe"}"#).is_err());
    }

    #[test]
    fn the_closed_island_is_mac_sized_unless_picked_otherwise() {
        assert_eq!(Settings::default().closed_size, ClosedSize::Mac);
        // Files from before the setting load, and get the new default.
        let old: Settings = serde_json::from_str(r#"{"settings_version":5,"theme":"oyen"}"#).unwrap();
        assert_eq!(old.sanitized().closed_size, ClosedSize::Mac);
        for (size, name) in [(ClosedSize::Compact, "compact"), (ClosedSize::Mac, "mac"), (ClosedSize::Large, "large")] {
            let j = serde_json::to_string(&Settings { closed_size: size, ..Settings::default() }).unwrap();
            assert!(j.contains(&format!(r#""closed_size":"{name}""#)), "{j}");
            let back: Settings = serde_json::from_str(&j).unwrap();
            assert_eq!(back.sanitized().closed_size, size);
        }
    }

    #[test]
    fn music_light_is_glow_until_picked() {
        assert_eq!(Settings::default().music_light, MusicLight::Glow);
        let old: Settings = serde_json::from_str(r#"{"settings_version":5}"#).unwrap();
        assert_eq!(old.sanitized().music_light, MusicLight::Glow);
        let picked: Settings = serde_json::from_str(r#"{"music_light":"waves"}"#).unwrap();
        assert_eq!(picked.music_light, MusicLight::Waves);
    }

    #[test]
    fn appearance_is_clamped_and_old_files_get_the_defaults() {
        let old: Settings = serde_json::from_str(r#"{"settings_version":5}"#).unwrap();
        let old = old.sanitized();
        assert_eq!((old.corner_radius, old.closed_extra_w, old.closed_extra_h, old.background_opacity), (CORNER_RADIUS, 0.0, 0.0, 1.0));
        assert_eq!(old.accent, AccentChoice::Theme);
        assert!(old.tab_order.is_empty());
        let wild = r#"{"corner_radius":500,"closed_extra_w":-999,"closed_extra_h":999,"background_opacity":0.0,"tab_order":["tasks","media","tasks"],"accent":"pink"}"#;
        let s = serde_json::from_str::<Settings>(wild).unwrap().sanitized();
        assert_eq!((s.corner_radius, s.closed_extra_w, s.closed_extra_h, s.background_opacity), (40.0, -40.0, 8.0, 0.75));
        assert_eq!(s.tab_order, ["tasks", "media"]);
        assert_eq!(s.accent, AccentChoice::Pink);
        let nan = Settings { corner_radius: f32::NAN, background_opacity: f32::INFINITY, ..Settings::default() }.sanitized();
        assert_eq!((nan.corner_radius, nan.background_opacity), (CORNER_RADIUS, 1.0));
        let mut r = s.clone();
        r.reset_appearance();
        assert_eq!((r.corner_radius, r.accent, r.background_opacity, r.expanded_width), (CORNER_RADIUS, AccentChoice::Theme, 1.0, 620.0));
        assert_eq!(r.tab_order, s.tab_order);
    }

    #[test]
    fn tabs_keep_default_places_unless_named() {
        let items = ["media", "control", "today", "shelf", "addons"];
        let order = |o: &[&str]| ordered(&items, |k| k, &o.iter().map(|k| k.to_string()).collect::<Vec<_>>());
        assert_eq!(order(&[]), items);
        assert_eq!(order(&["shelf", "control", "today", "media"]), ["shelf", "control", "today", "media", "addons"]);
        // Unknown keys are ignored; tabs not named stay where they are.
        assert_eq!(order(&["future", "today", "media"]), ["today", "control", "media", "shelf", "addons"]);
    }

    #[test]
    fn sanitize_clamps() {
        let s = Settings { expanded_width: 5000.0, hover_delay_ms: 99999, ..Default::default() }.sanitized();
        assert_eq!(s.expanded_width, 900.0);
        assert_eq!(s.hover_delay_ms, 2000);
    }

    #[test]
    fn migrates_old_hover_default_once() {
        let s: Settings = serde_json::from_str(r#"{"hover_delay_ms":140}"#).unwrap();
        assert_eq!(s.settings_version, 0);
        let s = s.sanitized();
        assert_eq!((s.hover_delay_ms, s.settings_version), (220, SETTINGS_VERSION));
        // A user's own choice is kept, and a current file isn't touched.
        let s: Settings = serde_json::from_str(r#"{"hover_delay_ms":90}"#).unwrap();
        assert_eq!(s.sanitized().hover_delay_ms, 90);
        let s: Settings = serde_json::from_str(r#"{"settings_version":2,"hover_delay_ms":140}"#).unwrap();
        assert_eq!(s.sanitized().hover_delay_ms, 140);
    }

    #[test]
    fn files_with_clipboard_history_still_load_and_drop_it() {
        // Files from 0.2.8 and before hold the key: it's ignored, and gone after a save.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":4,"clipboard_history":true,"theme":"oyen"}"#).unwrap().sanitized();
        assert_eq!(s.theme, Theme::Oyen);
        assert!(!serde_json::to_string(&s).unwrap().contains("clipboard"));
        // A Clipboard start page from before 0.2.7 opens Music.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":3,"start_page":"clipboard"}"#).unwrap().sanitized();
        assert_eq!((s.start_page.as_str(), s.settings_version), ("media", SETTINGS_VERSION));
    }

    #[test]
    fn system_history_counts_only_while_system_is_on() {
        // Off by default, so nothing reads the counters at rest; its history
        // switch keeps its default for when it is switched on.
        let mut s = Settings::default();
        assert!(!s.system_on() && s.system_history && !s.system_history_on());
        s.set_addon(crate::addons::SYSTEM.id, true);
        assert!(s.system_on() && s.system_history_on());
        s.system_history = false;
        assert!(!s.system_history_on());
        // Files from before have no System switch: off.
        let old: Settings = serde_json::from_str(r#"{"settings_version":4,"system_history":true}"#).unwrap();
        assert!(!old.sanitized().system_on());
    }

    #[test]
    fn migrates_old_collapse_grace_once() {
        // Files from 0.1.7 and earlier hold the old 380 ms grace.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":2,"collapse_delay_ms":380}"#).unwrap().sanitized();
        assert_eq!((s.collapse_delay_ms, s.settings_version), (0, SETTINGS_VERSION));
        let s = serde_json::from_str::<Settings>(r#"{"collapse_delay_ms":380,"hover_delay_ms":140}"#).unwrap().sanitized();
        assert_eq!((s.collapse_delay_ms, s.hover_delay_ms), (0, 220));
        // A grace the user chose is kept, a current file isn't touched, and 0 stays 0.
        let s: Settings = serde_json::from_str(r#"{"settings_version":2,"collapse_delay_ms":600}"#).unwrap();
        assert_eq!(s.sanitized().collapse_delay_ms, 600);
        let s: Settings = serde_json::from_str(r#"{"settings_version":3,"collapse_delay_ms":380}"#).unwrap();
        assert_eq!(s.sanitized().collapse_delay_ms, 380);
        assert_eq!(Settings::default().sanitized().collapse_delay_ms, 0);
        // A file from a newer Poni keeps its version.
        let s: Settings = serde_json::from_str(r#"{"settings_version":9}"#).unwrap();
        assert_eq!(s.sanitized().settings_version, 9);
    }

    #[test]
    fn game_stats_and_full_screen_choice_follow_each_other() {
        // The default hides the island over full-screen apps; turning the
        // readout on keeps it on top instead.
        let before = Settings::default();
        let mut s = Settings { game_stats: true, ..before.clone() };
        s.pair_game_stats(&before);
        assert!(s.game_stats && !s.hide_in_fullscreen);
        // Picking Hide afterwards turns the readout off.
        let before = s.clone();
        let mut s = Settings { hide_in_fullscreen: true, ..before.clone() };
        s.pair_game_stats(&before);
        assert!(!s.game_stats && s.hide_in_fullscreen);
        // Stay on top alone, and the readout off, change nothing.
        let before = Settings { hide_in_fullscreen: false, ..Settings::default() };
        let mut s = before.clone();
        s.pair_game_stats(&before);
        assert_eq!(s, before);
        // A hand-edited file with both on keeps the readout, when changed
        // and when loaded.
        let mut s = Settings { game_stats: true, ..Settings::default() };
        s.pair_game_stats(&Settings::default());
        assert!(s.game_stats && !s.hide_in_fullscreen);
        let s: Settings = serde_json::from_str(r#"{"game_stats":true,"hide_in_fullscreen":true}"#).unwrap();
        let s = s.sanitized();
        assert!(s.game_stats && !s.hide_in_fullscreen);
    }

    #[test]
    fn the_readout_stays_unless_peeks_are_picked() {
        // Files from 0.2.0 and before, and from the corner test build (its
        // "peek" was its default, not a choice), get the readout that stays.
        for old in [r#"{"game_stats":true}"#, r#"{"game_stats":true,"game_readout":"peek"}"#, r#"{"game_readout":"corner"}"#] {
            let s: Settings = serde_json::from_str(old).unwrap();
            assert!(!s.game_peek, "{old}");
        }
        let s: Settings = serde_json::from_str(r#"{"game_stats":true,"game_peek":true}"#).unwrap();
        assert!(s.game_peek);
    }

    #[test]
    fn the_island_sits_in_the_middle_until_dragged() {
        assert_eq!(Settings::default().island_x, None);
        // Files from before the drag, and hand-edited ones, stay on screen.
        let old: Settings = serde_json::from_str(r#"{"settings_version":4}"#).unwrap();
        assert_eq!(old.sanitized().island_x, None);
        let far: Settings = serde_json::from_str(r#"{"island_x":3.5}"#).unwrap();
        assert_eq!(far.sanitized().island_x, Some(1.0));
        let moved: Settings = serde_json::from_str(r#"{"island_x":0.8}"#).unwrap();
        assert_eq!(moved.sanitized().island_x, Some(0.8));
    }

    #[test]
    fn the_island_never_steps_aside() {
        assert!(!Settings::default().step_aside);
        // 0.2.4 and 0.2.5 saved Step aside, their default: the island stays now.
        let old: Settings = serde_json::from_str(r#"{"settings_version":3,"step_aside":true}"#).unwrap();
        assert!(!old.sanitized().step_aside);
    }

    #[test]
    fn the_ai_tab_hides_nothing_and_keeps_notices_off_until_asked() {
        let u = Settings::default().usage;
        assert_eq!(u, UsageSettings { hidden: vec![], added: vec![], notices: false, near_pct: 80 });
        // Files from before the AI tab, and a hand-written half, fill the rest.
        let old: Settings = serde_json::from_str(r#"{"settings_version":4}"#).unwrap();
        assert_eq!(old.usage, u);
        let s: Settings = serde_json::from_str(r#"{"usage":{"notices":true,"hidden":["codex","future"]}}"#).unwrap();
        assert!(s.usage.notices && s.usage.added.is_empty());
        assert_eq!(s.usage.near_pct, 80);
        // A newer Studio's service stays hidden when this one saves the file.
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.usage.hidden, ["codex", "future"]);
    }

    #[test]
    fn notifications_switched_off_as_an_add_on_stays_off() {
        // Until 0.2.24 Notifications was an add-on, off by default. One switched
        // off by hand stays off, as a hidden tab.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":4,"addons":{"notifications":false,"sholat":true}}"#).unwrap().sanitized();
        assert_eq!(s.hidden_tabs, ["notifications"]);
        assert!(s.addon_on("sholat"));
        // Switched on, or never touched: on, like everyone's now.
        for file in [r#"{"settings_version":4,"addons":{"notifications":true}}"#, r#"{"settings_version":4}"#] {
            let s = serde_json::from_str::<Settings>(file).unwrap().sanitized();
            assert!(s.hidden_tabs.is_empty(), "{file}");
        }
        // Once only: after that, the tabs row is its switch.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":5,"addons":{"notifications":false}}"#).unwrap().sanitized();
        assert!(s.hidden_tabs.is_empty());
    }

    #[test]
    fn every_tab_shows_until_hidden() {
        assert!(Settings::default().hidden_tabs.is_empty());
        // Files from before, and a newer Studio's tab, which stays hidden
        // when this one saves the file.
        let old: Settings = serde_json::from_str(r#"{"settings_version":4}"#).unwrap();
        assert!(old.hidden_tabs.is_empty());
        let s: Settings = serde_json::from_str(r#"{"hidden_tabs":["today","future"]}"#).unwrap();
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.hidden_tabs, ["today", "future"]);
    }

    #[test]
    fn ielts_talks_ngegas_until_told_otherwise() {
        assert_eq!(Settings::default().ielts_spice, Spice::Ngegas);
        let s: Settings = serde_json::from_str(r#"{"ielts_spice":"gaul"}"#).unwrap();
        assert_eq!(s.ielts_spice, Spice::Gaul);
        // A spice from a newer version is the default.
        let s: Settings = serde_json::from_str(r#"{"ielts_spice":"pedas"}"#).unwrap();
        assert_eq!(s.ielts_spice, Spice::Ngegas);
        assert!(serde_json::to_string(&Settings::default()).unwrap().contains(r#""ielts_spice":"ngegas""#));
    }

    #[test]
    fn roundtrip() {
        let s = Settings::default();
        let j = serde_json::to_string_pretty(&s).unwrap();
        let back: Settings = serde_json::from_str(&j).unwrap();
        assert_eq!(s, back);
    }

    #[test]
    fn record_choices_default_and_round_trip() {
        // Files from before the Record page get its defaults: this screen, the microphone.
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.record, RecordSettings::default());
        assert_eq!(s.record.inputs(), crate::recorder::Inputs { camera: false, microphone: true, system_audio: false });
        let mut s = Settings::default();
        s.record = RecordSettings { target: crate::recorder::Target::Area, camera: true, microphone: false, system_audio: true };
        let j = serde_json::to_string(&s).unwrap();
        assert!(j.contains(r#""record":{"target":"area","camera":true,"microphone":false,"system_audio":true}"#), "{j}");
        let back: Settings = serde_json::from_str(&j).unwrap();
        assert_eq!(back.record, s.record);
    }
}
