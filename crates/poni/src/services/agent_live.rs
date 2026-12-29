//! What each agent is doing, for the AI page while it is open: the watcher's
//! side of `poni_core::agent_live`. It lives in memory only, from the page's
//! opening to its closing, and never goes into Notchera's log.

use super::*;
use poni_core::agent_live::{claude_folder, claude_sub, codex_who, mood, steps, Mood, Panel, Who, DONE_S};
use poni_core::agent_words::project;
use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};

/// The first rows of a log: Codex's carries its instructions too.
const HEAD: u64 = 1 << 20;

/// The page's wish, and the event that wakes the watcher for it.
pub struct Ask {
    event: Handle,
    on: AtomicBool,
}

impl Ask {
    pub fn new() -> Option<Self> {
        Some(Self { event: Handle(unsafe { CreateEventW(None, false, false, None).ok()? }), on: AtomicBool::new(false) })
    }
    pub fn set(&self, on: bool) {
        if self.on.swap(on, Ordering::AcqRel) != on {
            unsafe {
                let _ = SetEvent(self.event.0);
            }
        }
    }
    pub fn wanted(&self) -> bool {
        self.on.load(Ordering::Acquire)
    }
    pub fn event(&self) -> HANDLE {
        self.event.0
    }
}

pub enum Report {
    /// Who is working, and how old the newest row was (for the tests).
    #[cfg_attr(not(test), allow(dead_code))]
    Marks(Marks, Option<f64>),
    Panels(Vec<Panel>),
}

/// What a log's agent goes by.
pub struct Name {
    folder: String,
    who: Who,
    /// When its own file last said so.
    said: f64,
}

impl Watcher {
    pub(super) fn set_detail(&mut self, on: bool) {
        self.detail = on;
        let at = now();
        for (path, l) in &mut self.logs {
            l.who = None;
            l.follow.feed = None;
            let t = &l.follow.track;
            if on && (t.is_open() || at - t.last() < DONE_S) {
                if let Ok(mut f) = std::fs::File::open(path) {
                    let _ = l.follow.detail(&mut f);
                }
            }
        }
    }

    /// The file beside a subagent's log changed: it is read again.
    pub(super) fn renamed(&mut self, path: &Path) {
        let log = path.to_str().filter(|_| self.detail).and_then(|p| p.strip_suffix(".meta.json"));
        if let Some(l) = log.and_then(|p| self.logs.get_mut(Path::new(&format!("{p}.jsonl")))) {
            l.who = None;
        }
    }

    /// Every agent at work or just done, and when that changes by itself.
    pub(super) fn panels(&mut self, at: f64) -> (Vec<Panel>, Option<f64>) {
        for (path, l) in self.logs.iter_mut().filter(|(_, l)| l.follow.feed.is_some() && l.who.is_none()) {
            l.who = Some(name(path, l.agent, l.sub));
        }
        let home = std::env::var("USERPROFILE").unwrap_or_default();
        let mut next: Option<f64> = None;
        let mut soon = |t: Option<f64>| next = [next, t].into_iter().flatten().reduce(f64::min);
        // A session's own log and its subagents'.
        let mut by: BTreeMap<(bool, &str), (Option<(&PathBuf, &Log)>, Vec<Panel>, &str)> = BTreeMap::new();
        for (path, l) in &self.logs {
            let (Some(feed), Some(who)) = (&l.follow.feed, &l.who) else { continue };
            let id = if l.agent == Agent::Codex { self.root(&l.session) } else { l.session.as_str() };
            let s = by.entry((l.agent == Agent::Codex, id)).or_insert((None, Vec::new(), ""));
            if s.2.is_empty() || !l.sub {
                s.2 = &who.folder;
            }
            if !l.sub {
                s.0 = Some((path, l));
                continue;
            }
            let track = &l.follow.track;
            // (Started again since: its file still says it had finished.)
            let finished = who.who.finished && track.last() <= who.said + 2.0;
            let (mood, until) = mood(track, feed, true, self.live(l.agent, id), finished, at);
            soon(until);
            let Some(mood) = mood else { continue };
            let (now, done) = steps(track, feed, mood);
            s.1.push(Panel { id: key(path), agent: l.agent, name: who.who.kind.clone(), about: who.who.about.clone(), mood, began: track.began(), now, done, subs: Vec::new() });
        }
        let mut out = Vec::new();
        for ((_, id), (main, mut subs, folder)) in by {
            let busy = subs.iter().any(|p| p.mood.active());
            let own = main.map(|(path, l)| {
                let (track, feed) = (&l.follow.track, l.follow.feed.as_ref().expect("asked above"));
                let (mood, until) = mood(track, feed, false, self.live(l.agent, id), false, at);
                soon(until);
                (key(path), l.agent, track, feed, mood)
            });
            // Its own turn long over (or its log not seen): still there above
            // the subagents it left at work.
            let since = subs.iter().filter_map(|p| p.began).map(|b| b.0).fold(at, f64::min);
            let resting = busy.then_some(Mood::Finished(since));
            let Some(mood) = own.as_ref().and_then(|o| o.4).or(resting) else { continue };
            let (now, done, began) = own.as_ref().map_or_else(Default::default, |(_, _, track, feed, _)| {
                let (now, done) = steps(track, feed, mood);
                (now, done, track.began())
            });
            subs.sort_by(|a, b| a.began.map_or(0.0, |b| b.0).total_cmp(&b.began.map_or(0.0, |b| b.0)).then(a.id.cmp(&b.id)));
            let (panel, agent) = own.as_ref().map(|o| (o.0, o.1)).or(subs.first().map(|p| (!p.id, p.agent))).expect("one or the other");
            out.push(Panel { id: panel, agent, name: project(folder, &home).unwrap_or_else(|| "Home folder".into()), about: String::new(), mood, began, now, done, subs });
        }
        // The ones at work in an order that holds while they work; then the
        // done, the latest first.
        let rank = |p: &Panel| match p.mood {
            Mood::Finished(t) | Mood::Stopped(t) if !p.subs.iter().any(|s| s.mood.active()) => (1, -t),
            _ => (0, 0.0),
        };
        out.sort_by(|a, b| rank(a).0.cmp(&rank(b).0).then(rank(a).1.total_cmp(&rank(b).1)).then_with(|| a.name.cmp(&b.name)).then(a.id.cmp(&b.id)));
        (out, next)
    }
}

fn key(path: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    path.hash(&mut h);
    h.finish()
}

fn name(path: &Path, agent: Agent, sub: bool) -> Name {
    let mut head = Vec::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(HEAD).read_to_end(&mut head);
    }
    if agent == Agent::Codex {
        let (folder, who) = head.split(|b| *b == b'\n').next().and_then(codex_who).unwrap_or_default();
        return Name { folder, who, said: 0.0 };
    }
    let folder = claude_folder(&head).unwrap_or_default();
    let file = path.with_extension("meta.json");
    let who = if sub { std::fs::read(&file).ok().and_then(|b| claude_sub(&b)) } else { None };
    let said = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
    Name { folder, who: who.unwrap_or_default(), said: said.map_or(0.0, |d| d.as_secs_f64()) }
}
