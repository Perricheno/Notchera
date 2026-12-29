//! Voice page, the Dictation add-on's (off until switched on; Windows): the
//! microphone button, the choices (language pack, language, microphone, key,
//! how it's pressed, a file to transcribe) and, when history is kept, the last
//! dictations.
//!
//! The page only draws and asks (`Command::Voice`); it rests unless a
//! dictation is under way.

use crate::commands::{Command, VoiceCmd};
use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::state::AppState;
use crate::ui::{wid, wid_n, PillStyle, Ui, PILL_GAP, PILL_REGULAR, PILL_SMALL};
use crate::voice_ui::{PackGet, Phase};
use poni_core::geom::{palette, Color, Rect};

const HEIGHT: f32 = 254.0;
const CHIP_H: f32 = 34.0;
const CHIP_GAP: f32 = 6.0;
const ROW_H: f32 = 22.0;
/// Dictations on one page of the history.
pub const PER_PAGE: usize = 3;

pub fn height(_st: &AppState) -> f32 {
    HEIGHT
}

pub fn next_wake(st: &AppState) -> Option<f64> {
    if st.voice.busy() {
        Some(st.now + 0.1)
    } else {
        st.voice.copied_at.map(|t| t + crate::voice_ui::COPIED_S).filter(|&t| t > st.now)
    }
}

/// A choice: what it is, what it's set to; a click moves to the next.
fn chip(ui: &mut Ui, id: &str, r: Rect, label: &str, value: &str) -> bool {
    let resp = ui.button(wid(id), r);
    let fill = if resp.pressed {
        palette::SURFACE_PRESSED
    } else if resp.hovered {
        palette::SURFACE_HOVER
    } else {
        palette::SURFACE
    };
    ui.c.fill_rrect(r, 8.0, fill);
    ui.c.text(label, Rect::new(r.x + 9.0, r.y + 2.0, r.w - 14.0, 14.0), &TextStyle::new(11.0).color(palette::TEXT_DIM));
    ui.c.text(value, Rect::new(r.x + 9.0, r.y + 15.0, r.w - 14.0, 17.0), &TextStyle::footnote().weight(Weight::Semibold));
    resp.clicked
}

fn pill_at(ui: &mut Ui, id: &str, x: f32, cy: f32, label: &str, style: PillStyle) -> (bool, f32) {
    let w = ui.pill_width(label, false, true);
    let r = Rect::new(x, cy - PILL_SMALL / 2.0, w, PILL_SMALL);
    (ui.pill(wid(id), r, label, None, style).clicked, r.right())
}

fn ask(st: &mut AppState, c: VoiceCmd) {
    st.cmd(Command::Voice(c));
}

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let note = TextStyle::footnote().color(palette::TEXT_DIM);
    let v = &st.settings.voice;
    let pack = v.pack();

    // The button, and how else to start.
    let listening = st.voice.phase == Phase::Listening;
    let (label, fill) = match st.voice.phase {
        Phase::Listening => ("Stop", PillStyle::Primary(palette::RED)),
        Phase::Finishing => ("Cancel", PillStyle::Neutral),
        _ => ("Dictate", PillStyle::Primary(st.accent)),
    };
    let w = ui.pill_width(label, true, false).max(104.0);
    let main = Rect::new(area.x, area.y, w, PILL_REGULAR);
    let ready = st.voice.pack_ready && !st.voice.no_helper;
    let dim = if ready || st.voice.busy() { 1.0 } else { 0.45 };
    let mut clicked = false;
    let icon = if listening { None } else { Some(Icon::Dictation) };
    let resp = ui.pill(wid("voice.main"), main, label, icon, fill);
    if dim < 1.0 {
        ui.c.fill_rrect(main, main.h / 2.0, Color::black(0.55));
    } else {
        clicked = resp.clicked;
    }
    let beside = Rect::new(main.right() + 12.0, area.y, (area.right() - main.right() - 12.0).max(0.0), PILL_REGULAR);
    let (said, color) = if st.voice.no_helper {
        ("notchera-voice.exe isn't beside Notchera.".to_string(), palette::ORANGE)
    } else if let PackGet::Failed(why) = &st.voice.pack {
        (why.clone(), palette::ORANGE)
    } else if let PackGet::Getting(p) = st.voice.pack {
        (format!("Downloading the pack\u{2026} {:.0}% of {} MB", p * 100.0, (pack.file.size + 500_000) / 1_000_000), palette::TEXT_DIM)
    } else if !st.voice.pack_ready {
        ("This language pack isn't downloaded yet.".to_string(), palette::ORANGE)
    } else if st.voice.capturing {
        match st.voice.capture_note {
            Some(why) => (why.to_string(), palette::ORANGE),
            None => ("Press the keys now. Esc cancels. Nothing happens? Another app has them.".to_string(), palette::TEXT),
        }
    } else if st.voice.phase == Phase::Listening {
        (format!("Listening\u{2026} {}", crate::voice_ui::clock(st.voice.elapsed(st.now))), palette::TEXT)
    } else if st.voice.phase == Phase::Finishing {
        ("Finishing\u{2026}".to_string(), palette::TEXT)
    } else if st.voice.phase == Phase::Failed {
        (st.voice.note.clone(), palette::ORANGE)
    } else if st.voice.key_taken {
        let what = v.chosen().map_or_else(|| "Every usual shortcut".to_string(), |c| c.label());
        (format!("{what} is taken by another app. Dictate still works; press another shortcut below."), palette::ORANGE)
    } else {
        let how = match v.mode {
            poni_core::voice::Mode::HoldOrTap => "Hold or tap",
            poni_core::voice::Mode::Hold => "Hold",
            poni_core::voice::Mode::Tap => "Tap",
        };
        match st.voice.key {
            Some(k) => (format!("{how} {} in any app.", k.label()), palette::TEXT_DIM),
            None => ("Press Dictate to start.".to_string(), palette::TEXT_DIM),
        }
    };
    ui.c.text(&said, beside, &TextStyle::footnote().color(color).wrap());
    ui.c.text("The mic is on only while you dictate. Nothing is recorded to disk.", Rect::new(area.x, area.y + 40.0, area.w, 16.0), &note);

    // The choices.
    let codes: Vec<String> = pack.langs.iter().map(|(c, _)| c.to_uppercase()).collect();
    let pack_value = codes.join(" \u{b7} ");
    let mic_value = st.voice.mics.iter().find(|(id, _)| *id == v.mic).map_or("Default", |(_, n)| n.as_str()).to_string();
    let (lang, mode) = (v.language_label(), v.mode.label());
    // The chosen one even when taken; else what the app picked.
    let chosen = v.chosen();
    let key = chosen.or(st.voice.key).map_or_else(|| "None free".to_string(), |c| c.label());
    let key_title = if chosen.is_some() { "Shortcut" } else { "Shortcut \u{b7} automatic" };
    let capturing = st.voice.capturing;
    let (insert, keep) = (v.insert, v.history);
    let cw = (area.w - 2.0 * CHIP_GAP) / 3.0;
    let at = |i: usize| Rect::new(area.x + (i % 3) as f32 * (cw + CHIP_GAP), area.y + 62.0 + (i / 3) as f32 * (CHIP_H + CHIP_GAP), cw, CHIP_H);
    let choices = [
        ("voice.pack", "Language pack", pack_value.as_str(), VoiceCmd::NextPack),
        ("voice.lang", "Language", lang, VoiceCmd::NextLang),
        ("voice.mic", "Microphone", mic_value.as_str(), VoiceCmd::NextMic),
        ("voice.key", key_title, key.as_str(), VoiceCmd::CaptureKey),
        ("voice.mode", "Press", mode, VoiceCmd::NextMode),
        ("voice.file", "Transcribe a file", "Choose a WAV\u{2026}", VoiceCmd::File),
    ];
    let mut picked = None;
    for (i, (id, label, value, cmd)) in choices.into_iter().enumerate() {
        // While a shortcut is awaited, its row is the box that waits.
        if capturing && i >= 3 {
            continue;
        }
        if chip(ui, id, at(i), label, value) {
            picked = Some(cmd);
        }
    }

    if capturing {
        let wide = Rect::new(at(3).x, at(3).y, 2.0 * cw + CHIP_GAP, CHIP_H);
        if chip(ui, "voice.key", wide, "Shortcut \u{b7} click to cancel", "Press a shortcut\u{2026}") {
            picked = Some(VoiceCmd::CaptureKey);
        }
        ui.c.stroke_rrect(wide, 8.0, st.accent, 1.5);
        if chip(ui, "voice.auto", at(5), "Or leave it to Notchera", "Automatic") {
            picked = Some(VoiceCmd::AutoKey);
        }
    }

    // The two switches.
    let y = area.y + 62.0 + 2.0 * (CHIP_H + CHIP_GAP) + 2.0;
    let half = (area.w - 28.0) / 2.0;
    let accent = st.accent;
    if crate::pages::settings::switch_row(ui, wid("voice.insert"), Rect::new(area.x, y, half, 26.0), "Type it for me", Some(insert), accent) {
        picked = Some(VoiceCmd::ToggleInsert);
    }
    if crate::pages::settings::switch_row(ui, wid("voice.history"), Rect::new(area.x + half + 28.0, y, half, 26.0), "Keep history", Some(keep), accent) {
        picked = Some(VoiceCmd::ToggleHistory);
    }

    // The history.
    let top = y + 32.0;
    let entries = &st.voice.history.0;
    if !keep {
        let said = "Turn on history to keep your last 50 dictations, encrypted, on this PC.";
        ui.c.text(said, Rect::new(area.x, top, area.w, 34.0), &note.wrap());
    } else if entries.is_empty() {
        ui.c.text("Your dictations will be listed here.", Rect::new(area.x, top, area.w, 18.0), &note);
    } else {
        let pages = entries.len().div_ceil(PER_PAGE);
        let page = st.voice.history_at.min(pages - 1);
        let cy = top + 8.0;
        ui.c.text(&format!("Recent \u{b7} {} of {pages}", page + 1), Rect::new(area.x, top, 160.0, 16.0), &note);
        let mut right = area.right();
        for (id, label, show, cmd) in [
            ("voice.clear", "Clear", true, VoiceCmd::ClearHistory),
            ("voice.older", "Older", page + 1 < pages, VoiceCmd::Page(page + 1)),
            ("voice.newer", "Newer", page > 0, VoiceCmd::Page(page.saturating_sub(1))),
        ] {
            if !show {
                continue;
            }
            let w = ui.pill_width(label, false, true);
            if pill_at(ui, id, right - w, cy, label, PillStyle::Utility).0 {
                picked = Some(cmd);
            }
            right -= w + PILL_GAP;
        }
        for (row, (i, e)) in entries.iter().enumerate().skip(page * PER_PAGE).take(PER_PAGE).enumerate() {
            let r = Rect::new(area.x, top + 20.0 + row as f32 * ROW_H, area.w, ROW_H);
            let resp = ui.button(wid_n("voice.row", i as u64), r);
            if resp.hovered {
                ui.c.fill_rrect(r, 6.0, palette::SURFACE_PRESSED);
                ui.c.icon(Icon::Copy, Rect::new(r.right() - 20.0, r.y + 4.0, 14.0, 14.0), palette::TEXT);
            }
            ui.c.text(&e.text, Rect::new(r.x + 6.0, r.y, r.w - 32.0, r.h), &TextStyle::footnote());
            if resp.clicked {
                picked = Some(VoiceCmd::CopyEntry(i));
            }
        }
        if st.voice.copied(st.now) {
            ui.c.text("Copied", Rect::new(area.x + 110.0, top, 60.0, 16.0), &note.color(palette::GREEN));
        }
    }

    if clicked {
        picked = Some(match st.voice.phase {
            Phase::Listening => VoiceCmd::Stop,
            Phase::Finishing => VoiceCmd::Cancel,
            _ => VoiceCmd::Toggle,
        });
    }
    if let Some(c) = picked {
        ask(st, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_is_no_taller_than_the_system_page() {
        let st = AppState::new(Default::default(), Default::default());
        assert!(height(&st) <= 256.0);
    }
}
