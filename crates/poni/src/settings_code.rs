//! Settings' Code today section: the projects it follows, "Add folder…" and
//! Remove. What is followed comes from `services::code_today`; here only the
//! person's own choice changes (`Settings::code`).
use super::*;
use crate::commands::CodeCmd;
use poni_core::settings::CodeSettings;

/// A project in the list.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Project {
    name: String,
    path: String,
    /// Added by hand, and not there now.
    away: bool,
}

const HEAD_H: f32 = GROUP_TITLE_H;

/// Two spellings of one folder.
fn same(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.trim_end_matches('\\').to_lowercase();
    plain(a) == plain(b)
}

/// What is followed, then what was added but isn't there (another drive, a
/// folder that moved), so it can be removed too.
fn projects(st: &AppState) -> Vec<Project> {
    let c = &st.settings.code;
    let gone = |p: &str| c.removed.iter().any(|r| same(r, p));
    let mut all: Vec<Project> = st.code.repos.iter().filter(|r| !gone(&r.path)).map(|r| Project { name: r.name.clone(), path: r.path.clone(), away: false }).collect();
    all.sort_by_key(|p| p.name.to_lowercase());
    for p in &c.added {
        if !all.iter().any(|q| same(&q.path, p)) {
            let name = p.trim_end_matches('\\').rsplit('\\').next().unwrap_or(p).to_string();
            all.push(Project { name, path: p.clone(), away: st.code.heard });
        }
    }
    all
}

/// Follow these too. False when all of them were chosen already.
pub fn add(c: &mut CodeSettings, paths: Vec<String>) -> bool {
    let mut any = false;
    for p in paths {
        let before = c.removed.len();
        c.removed.retain(|r| !same(r, &p));
        any |= c.removed.len() != before;
        if !c.added.iter().any(|a| same(a, &p)) {
            c.added.push(p);
            any = true;
        }
    }
    any
}

/// Stop following `path`, though Claude Code or Codex works there.
fn remove(c: &mut CodeSettings, path: &str) {
    c.added.retain(|a| !same(a, path));
    if !c.removed.iter().any(|r| same(r, path)) {
        c.removed.push(path.to_string());
    }
}

pub(super) fn blocks(st: &AppState) -> Vec<Block> {
    let c = &st.settings.code;
    let mut all = vec![Block::Group(
        Some("On the closed island"),
        vec![
            switch(Key::CodeCounter, "Today's counter", Some("Commits, pushes, pulls and changed lines, always there"), c.counter),
            switch(Key::CodeNews, "Commits, pushes and pulls", Some("A short picture for each one as it happens"), c.news),
        ],
    )];
    if c.on() {
        all.push(Block::Code);
        all.push(Block::Note("Projects where Claude Code or Codex worked in the last week are found by themselves."));
        all.push(Block::Note("Only read: nothing in a project is changed, and nothing leaves this PC."));
    }
    if st.code.no_git {
        all.push(Block::Note("Git isn't installed on this PC, so changed lines aren't counted."));
    }
    all
}

/// Under the list: the button, and what the last press said.
fn line(st: &AppState, empty: bool) -> &'static str {
    match st.code.note {
        Some(n) => n,
        None if !st.code.heard => "Looking for projects\u{2026}",
        None if empty => "No projects yet",
        None => "A folder with several projects adds each of them",
    }
}

pub(super) fn height(st: &AppState) -> f32 {
    HEAD_H + projects(st).len() as f32 * ROW_H_SUB + ROW_H_SUB
}

pub(super) fn draw(ui: &mut Ui, st: &mut AppState, r: Rect, view: Rect, sf: &Surfaces) {
    let list = projects(st);
    ui.c.text("Projects", Rect::new(r.x + 2.0, r.y, r.w, HEAD_H - 6.0), &TextStyle::footnote().weight(Weight::Semibold).color(palette::TEXT_DIM));
    let card = Rect::new(r.x, r.y + HEAD_H, r.w, r.h - HEAD_H);
    fill_group(ui, card, sf.group);
    let px = 1.0 / ui.c.scale().max(0.5);
    let mut y = card.y;
    let mut taken = None;
    for p in &list {
        let row = Rect::new(card.x + ROW_PAD, y, card.w - 2.0 * ROW_PAD, ROW_H_SUB);
        // By the folder, so a click never lands on the row that moved up.
        let w = button(ui, row, view, "Remove", wid(&format!("settingswin.code.{}", p.path)), Icon::Close, |clicked| {
            if clicked {
                taken = Some(p.path.clone());
            }
        });
        let sub = if p.away { format!("Not there now \u{b7} {}", p.path) } else { p.path.clone() };
        words(ui, row, w, &p.name, &sub, p.away);
        y += ROW_H_SUB;
        ui.c.fill_rect(Rect::new(row.x, y, card.right() - row.x, px), RULE);
    }
    let row = Rect::new(card.x + ROW_PAD, y, card.w - 2.0 * ROW_PAD, ROW_H_SUB);
    let mut pick = false;
    let w = button(ui, row, view, "Add folder\u{2026}", wid("settingswin.code.add"), Icon::Folder, |clicked| pick = clicked);
    words(ui, row, w, "Add a project", line(st, list.is_empty()), st.code.note.is_some());
    if let Some(p) = taken {
        remove(&mut st.settings.code, &p);
        st.code.note = None;
        st.cmd(Command::SaveSettings);
        ui.request_repaint();
    }
    if pick {
        st.code.note = None;
        st.cmd(Command::Code(CodeCmd::AddFolder));
    }
}

/// A button at the row's right end; returns its width.
fn button(ui: &mut Ui, row: Rect, view: Rect, label: &str, id: u64, icon: Icon, done: impl FnOnce(bool)) -> f32 {
    let w = ui.pill_width(label, true, true);
    let r = Rect::new(row.right() - w, row.center().y - PILL_SMALL / 2.0, w, PILL_SMALL);
    if visible(r, view).is_some_and(|v| v.h >= r.h - 0.5) {
        done(ui.pill(id, r, label, Some(icon), PillStyle::Utility).clicked);
    } else {
        // Partly scrolled away: drawn, but it takes no clicks.
        let (mut none, mut hits) = (Input::default(), Vec::new());
        Ui::new(&mut *ui.c, &mut none, &mut hits, 0.0).pill(0, r, label, Some(icon), PillStyle::Utility);
    }
    w
}

fn words(ui: &mut Ui, row: Rect, button_w: f32, label: &str, sub: &str, warn: bool) {
    let (cy, w) = (row.center().y, (row.w - button_w - 16.0).max(0.0));
    ui.c.text(label, Rect::new(row.x, cy - 19.0, w, 19.0), &TextStyle::body());
    ui.c.text(sub, Rect::new(row.x, cy + 1.0, w, 17.0), &TextStyle::footnote().color(if warn { palette::ORANGE } else { palette::TEXT_DIM }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::code_today::Followed;

    fn paths(st: &AppState) -> Vec<(String, bool)> {
        projects(st).into_iter().map(|p| (p.name, p.away)).collect()
    }

    #[test]
    fn projects_are_added_and_removed() {
        let mut st = AppState::new(Default::default(), Default::default());
        let followed = |p: &str| Followed { name: p.rsplit('\\').next().unwrap().into(), path: p.into() };
        st.code.repos = vec![followed(r"C:\work\site"), followed(r"C:\work\App")];
        st.code.heard = true;
        assert_eq!(paths(&st), [("App".into(), false), ("site".into(), false)]);

        // Found by itself, and taken off: it stays off.
        remove(&mut st.settings.code, r"C:\work\site");
        assert_eq!(st.settings.code.removed, [r"C:\work\site"]);
        assert_eq!(paths(&st), [("App".into(), false)]);
        // Added again, however it is spelled.
        assert!(add(&mut st.settings.code, vec![r"c:\Work\site\".into()]));
        assert!(st.settings.code.removed.is_empty());
        assert_eq!(paths(&st), [("App".into(), false), ("site".into(), false)]);
        assert!(!add(&mut st.settings.code, vec![r"C:\work\site".into()]));

        // One whose drive is away can be seen and removed.
        assert!(add(&mut st.settings.code, vec![r"E:\old\tool".into()]));
        assert_eq!(paths(&st).last(), Some(&("tool".into(), true)));
        remove(&mut st.settings.code, r"E:\old\tool");
        assert_eq!(paths(&st).len(), 2);
    }

    #[test]
    fn the_list_is_away_while_both_switches_are_off() {
        let mut st = AppState::new(Default::default(), Default::default());
        assert!(blocks(&st).contains(&Block::Code));
        for k in [Key::CodeCounter, Key::CodeNews] {
            apply(&mut st, k, Act::Toggle);
        }
        assert!(!st.settings.code.on());
        assert!(!blocks(&st).contains(&Block::Code));
    }
}
