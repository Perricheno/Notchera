//! Code today: commits, pushes and pulls out of the journals Git keeps by
//! itself (its reflogs), and the lines they changed.
//!
//! What Git writes (looked up in Git 2.56), one row for each move of a branch:
//! `<old> <new> <name> <<email>> <unix time> <zone>\t<what happened>`
//!
//! - `logs/HEAD` of each working folder: `commit: ...`, `commit (amend): ...`,
//!   `commit (merge): ...`, `pull: Fast-forward`, `rebase (pick): ...`, ...
//! - `logs/refs/remotes/<remote>/<branch>`: `update by push`, `fetch: ...`
//!
//! Of a row only the hashes, the time and the kind are kept; the message and
//! the email become numbers, to recognise the same ones again.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};

/// Rows of one push: several branches go up at once, each with its own row.
const ONE_PUSH_S: i64 = 1;
/// Pictures waiting for the island before those of one kind and project are
/// shown as one. Fewer than that all get their own.
const MOST_WAITING: usize = 4;

fn hashed(v: impl Hash) -> u64 {
    // Kept on disk for a day at most, so the std hasher's keys (fixed) do.
    #[allow(deprecated)]
    let mut h = std::hash::SipHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// An email as the number it is compared by.
pub fn who(email: &str) -> u64 {
    hashed(email.trim().to_lowercase())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Commit,
    Amend,
    /// `git pull` brought something.
    Pull,
    /// ...and made a merge commit of its own for it.
    PullMerge,
    Push,
    /// HEAD was set somewhere else: a commit may be undone, or back.
    Reset,
    /// A rebase copied a commit: the same work under another hash.
    Pick,
    Other,
}

/// One row of a reflog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub old: String,
    pub new: String,
    pub at: i64,
    pub kind: Kind,
    /// Who ran it.
    pub who: u64,
    subject: u64,
}

/// A reflog's row; None for one that isn't (torn, or damaged).
pub fn entry(line: &[u8]) -> Option<Entry> {
    let line = String::from_utf8_lossy(line);
    let line = line.trim_end_matches(['\r', '\n']);
    let (head, said) = line.split_once('\t').unwrap_or((line, ""));
    let mut parts = head.splitn(3, ' ');
    let (old, new, rest) = (parts.next()?, parts.next()?, parts.next()?);
    let hex = |s: &str| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit());
    if !hex(old) || !hex(new) {
        return None;
    }
    let (person, time) = rest.rsplit_once('>')?;
    let email = person.rsplit_once('<')?.1;
    let at = time.split_whitespace().next()?.parse().ok()?;
    let (kind, subject) = kind(said);
    Some(Entry { old: old.into(), new: new.into(), at, kind, who: who(email), subject: hashed(subject) })
}

/// No commit: a branch that wasn't there.
pub fn nothing(id: &str) -> bool {
    id.bytes().all(|b| b == b'0')
}

fn kind(said: &str) -> (Kind, &str) {
    let (action, rest) = said.split_once(": ").unwrap_or((said, ""));
    let verb = action.split(' ').next().unwrap_or("");
    // "rebase -i (pick)", "pull --rebase (start)": the step of a rebase.
    let step = action.strip_suffix(')').and_then(|a| a.rsplit_once('(')).map(|(_, s)| s);
    let kind = match (verb, step) {
        ("commit", Some("amend")) => Kind::Amend,
        ("commit", _) => Kind::Commit,
        ("cherry-pick", _) if rest == "fast-forward" => Kind::Other,
        ("cherry-pick" | "revert" | "am", _) => Kind::Commit,
        ("merge", _) if rest.starts_with("Merge made") => Kind::Commit,
        ("pull", Some("start")) => Kind::Pull,
        ("rebase" | "pull", Some("pick" | "reword" | "edit" | "continue")) => Kind::Pick,
        ("rebase" | "pull", Some("finish" | "abort" | "squash" | "fixup" | "skip" | "merge" | "reset" | "label" | "exec" | "break")) => Kind::Other,
        ("pull", _) if rest.starts_with("Merge made") => Kind::PullMerge,
        ("pull", _) => Kind::Pull,
        ("reset", _) => Kind::Reset,
        _ if said == "update by push" => Kind::Push,
        _ => Kind::Other,
    };
    (kind, rest)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lines {
    pub added: u64,
    pub removed: u64,
}

impl std::ops::AddAssign for Lines {
    fn add_assign(&mut self, o: Self) {
        self.added += o.added;
        self.removed += o.removed;
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    /// As it was made: what Git is asked about.
    pub id: String,
    /// Where a rebase took it.
    now: String,
    parent: String,
    /// An older day's commit that this one replaced: only what changed since
    /// then is today's.
    pub over: Option<String>,
    #[serde(skip)]
    pub who: u64,
    #[serde(skip)]
    subject: u64,
    /// `git reset` took it back.
    pub undone: bool,
    pub lines: Option<Lines>,
    /// Someone else's work (picked or applied here): shown, not counted.
    pub foreign: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Push {
    at: i64,
    /// Each branch and its row.
    refs: Vec<(u64, u64)>,
}

/// What a new row means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Commit { id: String, amended: bool },
    /// `push` numbers the push the branch went up with.
    Push { push: usize, old: String, new: String },
    Pull { old: String, new: String, merge: bool },
}

/// One repository's day, all its working folders together.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    pub commits: Vec<Commit>,
    pushes: Vec<Push>,
    pulls: Vec<u64>,
}

impl Day {
    /// Take a row of a working folder's HEAD journal. None when it is no
    /// news: seen before (here or in another working folder), or nothing to
    /// count. Rows may come again, from a journal read anew.
    pub fn head(&mut self, e: &Entry) -> Option<Step> {
        match e.kind {
            Kind::Commit => {
                if let Some(c) = self.commits.iter_mut().find(|c| c.id == e.new || c.now == e.new) {
                    // Kept since before a restart, without these two.
                    if c.id == e.new {
                        (c.who, c.subject) = (e.who, e.subject);
                    }
                    return None;
                }
                self.commits.push(Commit::new(e, None));
                Some(Step::Commit { id: e.new.clone(), amended: false })
            }
            Kind::Amend => {
                let old = self.commits.iter().position(|c| c.now == e.old || c.id == e.old);
                if self.commits.iter().any(|c| c.id == e.new) {
                    if let Some(i) = old.filter(|i| self.commits[*i].id != e.new) {
                        self.commits.remove(i);
                    }
                    return None;
                }
                match old {
                    Some(i) => {
                        let c = &self.commits[i];
                        self.commits[i] = Commit { parent: c.parent.clone(), ..Commit::new(e, c.over.clone()) };
                    }
                    None => self.commits.push(Commit::new(e, Some(e.old.clone()))),
                }
                Some(Step::Commit { id: e.new.clone(), amended: true })
            }
            Kind::Pick => {
                if let Some(c) = self.commits.iter_mut().rev().find(|c| c.subject == e.subject) {
                    c.now = e.new.clone();
                }
                None
            }
            Kind::Reset => {
                self.reset(&e.old, &e.new);
                None
            }
            Kind::Pull | Kind::PullMerge => {
                let id = hashed((&e.old, &e.new, e.at));
                if e.old == e.new || self.pulls.contains(&id) {
                    return None;
                }
                self.pulls.push(id);
                Some(Step::Pull { old: e.old.clone(), new: e.new.clone(), merge: e.kind == Kind::PullMerge })
            }
            Kind::Push | Kind::Other => None,
        }
    }

    /// Take a row of the journal of `branch`, a remote's.
    pub fn remote(&mut self, branch: &str, e: &Entry) -> Option<Step> {
        if e.kind != Kind::Push {
            return None;
        }
        let (branch, id) = (hashed(branch), hashed((branch, &e.old, &e.new, e.at)));
        if self.pushes.iter().any(|p| p.refs.iter().any(|r| r.1 == id)) {
            return None;
        }
        // The same branch twice is two pushes, however quick.
        let same = self.pushes.iter().position(|p| (p.at - e.at).abs() <= ONE_PUSH_S && p.refs.iter().all(|r| r.0 != branch));
        let push = same.unwrap_or_else(|| {
            self.pushes.push(Push { at: e.at, refs: Vec::new() });
            self.pushes.len() - 1
        });
        self.pushes[push].refs.push((branch, id));
        Some(Step::Push { push, old: e.old.clone(), new: e.new.clone() })
    }

    /// HEAD went from `old` to `new` by hand. Back along today's commits:
    /// they are undone. Forward onto undone ones: they are back.
    fn reset(&mut self, old: &str, new: &str) {
        for (from, to, undone) in [(old, new, true), (new, old, false)] {
            if let Some(way) = self.way(from, to) {
                for i in way {
                    self.commits[i].undone = undone;
                }
                return;
            }
        }
    }

    /// Today's commits from `from` back to `to`; None when they don't lead there.
    fn way(&self, from: &str, to: &str) -> Option<Vec<usize>> {
        let (mut at, mut out) = (from, Vec::new());
        while at != to {
            let i = self.commits.iter().position(|c| c.id == at || c.now == at)?;
            if out.contains(&i) {
                return None;
            }
            out.push(i);
            at = &self.commits[i].parent;
        }
        Some(out)
    }

    /// How many commits lie between two, when today's own rows can tell.
    pub fn between(&self, old: &str, new: &str) -> Option<u32> {
        self.way(new, old).map(|w| w.len() as u32)
    }

    pub fn commit(&mut self, id: &str) -> Option<&mut Commit> {
        self.commits.iter_mut().find(|c| c.id == id)
    }

    fn counted(&self) -> impl Iterator<Item = &Commit> {
        self.commits.iter().filter(|c| !c.undone && !c.foreign)
    }

    pub fn totals(&self) -> Today {
        let mut lines = Lines::default();
        self.counted().filter_map(|c| c.lines).for_each(|l| lines += l);
        Today { commits: self.counted().count() as u32, pushes: self.pushes.len() as u32, pulls: self.pulls.len() as u32, lines }
    }
}

impl Commit {
    fn new(e: &Entry, over: Option<String>) -> Self {
        Self { id: e.new.clone(), now: e.new.clone(), parent: e.old.clone(), over, who: e.who, subject: e.subject, undone: false, lines: None, foreign: false }
    }
}

/// The day in numbers. Pushes and pulls are how often, not how many commits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Today {
    pub commits: u32,
    pub pushes: u32,
    pub pulls: u32,
    pub lines: Lines,
}

impl Today {
    pub fn any(&self) -> bool {
        *self != Self::default()
    }
}

impl std::ops::AddAssign for Today {
    fn add_assign(&mut self, o: Self) {
        self.commits += o.commits;
        self.pushes += o.pushes;
        self.pulls += o.pulls;
        self.lines += o.lines;
    }
}

// ----------------------------------------------------------------- pictures

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Commit,
    Amend,
    Push,
    Pull,
}

/// Something that just happened, for the island to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct News {
    pub what: What,
    /// The project's folder name.
    pub repo: String,
    /// The commits in it, when that could be told.
    pub commits: Option<u32>,
    pub lines: Option<Lines>,
}

/// Pictures waiting for the island. None is ever dropped.
#[derive(Clone, Debug, Default)]
pub struct Queue(VecDeque<News>);

impl Queue {
    pub fn push(&mut self, n: News) {
        self.0.push_back(n);
        while self.0.len() > MOST_WAITING {
            // The latest two of one kind in one project become one.
            let Some(i) = (1..self.0.len()).rev().find(|&i| self.0[i].what == self.0[i - 1].what && self.0[i].repo == self.0[i - 1].repo) else { break };
            let Some(b) = self.0.remove(i) else { break };
            let a = &mut self.0[i - 1];
            a.commits = a.commits.zip(b.commits).map(|(x, y)| x + y);
            if let Some(l) = b.lines {
                *a.lines.get_or_insert_default() += l;
            }
        }
    }
    /// Back to the front: it was hardly seen.
    pub fn again(&mut self, n: News) {
        self.0.push_front(n);
    }
    pub fn next(&mut self) -> Option<News> {
        self.0.pop_front()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
}

// ------------------------------------------------------------ Git's answers

/// `git log --numstat --format=%x01%H%x1f%ae`: each commit's hash, author and
/// lines. A binary file has dashes for numbers and no lines.
pub fn commit_lines(out: &[u8]) -> Vec<(String, u64, Lines)> {
    let mut all: Vec<(String, u64, Lines)> = Vec::new();
    for row in out.split(|b| *b == b'\n') {
        if let Some(head) = row.strip_prefix(b"\x01") {
            let head = String::from_utf8_lossy(head);
            let (id, email) = head.trim_end().split_once('\x1f').unwrap_or((&head, ""));
            all.push((id.to_string(), who(email), Lines::default()));
        } else if let (Some(c), Some((l, _))) = (all.last_mut(), counts(row)) {
            c.2 += l;
        }
    }
    all
}

/// "12\t3\tname": the lines, and what follows.
fn counts(row: &[u8]) -> Option<(Lines, &[u8])> {
    let mut p = row.splitn(3, |b| *b == b'\t');
    let mut n = || std::str::from_utf8(p.next()?).ok()?.parse().ok();
    let (added, removed) = (n()?, n()?);
    Some((Lines { added, removed }, p.next()?))
}

/// `git diff --numstat -z`: each file and its lines, binary ones left out.
pub fn file_lines(out: &[u8]) -> Vec<(String, Lines)> {
    let mut parts = out.split(|b| *b == 0);
    let mut all = Vec::new();
    while let Some(row) = parts.next() {
        let dashes = row.starts_with(b"-\t-\t");
        let Some((lines, name)) = counts(row).or(dashes.then(|| (Lines::default(), &row[4..]))) else { continue };
        // Renamed: the old name and the new one follow on their own.
        let name = if name.is_empty() { parts.nth(1).unwrap_or_default() } else { name };
        if !dashes {
            all.push((String::from_utf8_lossy(name).into_owned(), lines));
        }
    }
    all
}

/// The lines of a new file; None for a binary one, told as Git tells it.
pub fn text_lines(file: &[u8]) -> Option<u64> {
    if file[..file.len().min(8000)].contains(&0) {
        return None;
    }
    let ends = file.iter().filter(|b| **b == b'\n').count() as u64;
    Some(ends + u64::from(file.last().is_some_and(|b| *b != b'\n')))
}

// ---------------------------------------------------- where the tools worked

/// The folders and files a row of Claude Code's or Codex's log says the tool
/// worked on: where it was started, the files it wrote, and the paths in the
/// commands it ran. Nothing else of the row is kept.
pub fn places(line: &[u8]) -> Vec<String> {
    use serde_json::Value;
    let has = |what: &[u8]| line.windows(what.len()).any(|w| w == what);
    // Rows are long; most have none of these.
    if line.len() > 1 << 20 || !(has(b"\"cwd\"") || has(b"\"tool_use\"") || has(b"\"arguments\"") || has(b"*** ")) {
        return Vec::new();
    }
    let Ok(row) = serde_json::from_slice::<Value>(line) else { return Vec::new() };
    let mut out = Vec::new();
    let mut plain = |v: &Value| out.extend(v.as_str().filter(|s| absolute(s)).map(String::from));
    let payload = &row["payload"];
    plain(&row["cwd"]);
    plain(&payload["cwd"]);
    payload["runtime_workspace_roots"].as_array().into_iter().flatten().for_each(&mut plain);
    let mut commands = Vec::new();
    for part in row["message"]["content"].as_array().into_iter().flatten().filter(|p| p["type"] == "tool_use") {
        let input = &part["input"];
        if matches!(part["name"].as_str(), Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit")) {
            plain(&input["file_path"]);
            plain(&input["notebook_path"]);
        }
        commands.extend(input["command"].as_str().map(String::from));
    }
    // Codex: a call's arguments are JSON in a string.
    if let Some(args) = payload["arguments"].as_str().and_then(|a| serde_json::from_str::<Value>(a).ok()) {
        plain(&args["workdir"]);
        plain(&args["cwd"]);
        for key in ["command", "cmd"] {
            match &args[key] {
                Value::String(s) => commands.push(s.clone()),
                Value::Array(a) => commands.extend(a.iter().filter_map(|v| v.as_str().map(String::from))),
                _ => {}
            }
        }
    }
    // Its patches name each file: "*** Update File: C:\...".
    if let Some(patch) = payload["input"].as_str() {
        out.extend(patch.lines().filter_map(|l| l.strip_prefix("*** ")?.split_once(": ").map(|(_, p)| p.trim())).filter(|p| absolute(p)).map(String::from));
    }
    commands.iter().for_each(|c| paths_in(c, &mut out));
    out
}

fn absolute(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
}

/// The drive paths in a command: `C:\a`, `"C:\with spaces\a"`, `/c/a`.
fn paths_in(command: &str, out: &mut Vec<String>) {
    let mut before = ' ';
    let mut skip = 0;
    for (i, c) in command.char_indices() {
        if i < skip {
            continue;
        }
        let rest = &command[i..];
        let unix = rest.len() > 3 && rest.starts_with('/') && rest.as_bytes()[1].is_ascii_alphabetic() && rest.as_bytes()[2] == b'/';
        // Not inside a web address or a longer path.
        if (absolute(rest) && !before.is_alphanumeric()) || (unix && (before.is_whitespace() || "\"'=(;".contains(before))) {
            let quoted = matches!(before, '"' | '\'');
            let end = rest.find(|e: char| if quoted { e == before || e == '\n' } else { e.is_whitespace() || "\"'`;|<>*?,()&".contains(e) }).unwrap_or(rest.len());
            let path = &rest[..end];
            out.push(if unix { format!("{}:{}", path[1..2].to_uppercase(), &path[2..]) } else { path.into() });
            skip = i + end;
        }
        before = c;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> String {
        format!("{n:040x}")
    }
    fn row(old: u8, new: u8, at: i64, said: &str) -> Entry {
        entry(format!("{} {} Some One <one@example.com> {at} +0300\t{said}\n", id(old), id(new)).as_bytes()).unwrap()
    }
    fn commits(d: &Day) -> u32 {
        d.totals().commits
    }

    #[test]
    fn a_row_says_what_happened() {
        for (said, want) in [
            ("commit: add: a thing", Kind::Commit),
            ("commit (initial): first", Kind::Commit),
            ("commit (merge): Merge branch 'x'", Kind::Commit),
            ("commit (amend): add", Kind::Amend),
            ("cherry-pick: add", Kind::Commit),
            ("cherry-pick: fast-forward", Kind::Other),
            ("revert: Revert \"add\"", Kind::Commit),
            ("merge topic: Merge made by the 'ort' strategy.", Kind::Commit),
            ("merge topic: Fast-forward", Kind::Other),
            ("pull: Fast-forward", Kind::Pull),
            ("pull origin main: Fast-forward", Kind::Pull),
            ("pull --no-rebase: Merge made by the 'ort' strategy.", Kind::PullMerge),
            ("pull --rebase (start): checkout 123", Kind::Pull),
            ("pull --rebase (pick): add", Kind::Pick),
            ("pull --rebase (finish): returning to refs/heads/main", Kind::Other),
            ("rebase (start): checkout main", Kind::Other),
            ("rebase -i (pick): add", Kind::Pick),
            ("rebase (finish): returning to refs/heads/x", Kind::Other),
            ("reset: moving to HEAD~1", Kind::Reset),
            ("checkout: moving from a to b", Kind::Other),
            ("clone: from https://example.com/x", Kind::Other),
            ("update by push", Kind::Push),
            ("fetch: fast-forward", Kind::Other),
            ("", Kind::Other),
        ] {
            assert_eq!(row(1, 2, 5, said).kind, want, "{said}");
        }
        let e = row(1, 2, 5, "commit: x");
        assert_eq!((e.at, e.who), (5, who("ONE@example.com")));
    }

    #[test]
    fn a_torn_row_is_nothing() {
        for bad in ["", "abc", &id(1), &format!("{} {}", id(1), id(2)), &format!("{} {} A <a@b> soon +0", id(1), id(2)), &format!("{} zz A <a@b> 5 +0\tcommit: x", id(1))] {
            assert_eq!(entry(bad.as_bytes()), None, "{bad}");
        }
        // No message at all, and a name with signs in it.
        assert_eq!(entry(format!("{} {} A > B <a@b> 5 +0000", id(1), id(2)).as_bytes()).map(|e| e.kind), Some(Kind::Other));
    }

    #[test]
    fn a_commit_counts_once_wherever_it_shows() {
        let mut d = Day::default();
        assert_eq!(d.head(&row(1, 2, 5, "commit: a")), Some(Step::Commit { id: id(2), amended: false }));
        assert_eq!(d.head(&row(1, 2, 5, "commit: a")), None, "another working folder, or read again");
        assert_eq!(commits(&d), 1);
    }

    #[test]
    fn an_amended_commit_stays_one_and_its_journal_can_be_read_again() {
        let rows = [row(1, 2, 5, "commit: a"), row(2, 3, 6, "commit (amend): a"), row(3, 4, 7, "commit (amend): b")];
        let mut d = Day::default();
        let news: Vec<_> = rows.iter().filter_map(|r| d.head(r)).collect();
        assert_eq!(news.len(), 3);
        assert_eq!((commits(&d), d.commits[0].id.clone()), (1, id(4)));
        // After a restart the kept day meets the whole journal.
        let kept = serde_json::to_string(&d).unwrap();
        let mut again: Day = serde_json::from_str(&kept).unwrap();
        rows.iter().for_each(|r| {
            again.head(r);
        });
        assert_eq!((commits(&again), again.commits[0].id.clone()), (1, id(4)));
        // Yesterday's, amended today: today's is what changed since.
        let mut d = Day::default();
        d.head(&row(8, 9, 5, "commit (amend): old"));
        assert_eq!((commits(&d), d.commits[0].over.clone()), (1, Some(id(8))));
    }

    #[test]
    fn a_rebase_makes_no_commits_and_is_followed() {
        let mut d = Day::default();
        d.head(&row(1, 2, 5, "commit: a"));
        d.head(&row(2, 3, 5, "commit: b"));
        for r in [row(3, 7, 6, "rebase (start): checkout main"), row(7, 8, 6, "rebase (pick): a"), row(8, 9, 6, "rebase (pick): b"), row(9, 9, 6, "rebase (finish): returning to refs/heads/x")] {
            assert_eq!(d.head(&r), None);
        }
        assert_eq!(commits(&d), 2);
        // The copy amended is still the same commit.
        d.head(&row(9, 10, 7, "commit (amend): b"));
        assert_eq!(commits(&d), 2);
    }

    #[test]
    fn an_undone_commit_is_not_counted_until_it_is_back() {
        let mut d = Day::default();
        d.head(&row(1, 2, 5, "commit: a"));
        d.head(&row(2, 3, 5, "commit: b"));
        d.head(&row(3, 1, 6, "reset: moving to HEAD~2"));
        assert_eq!(commits(&d), 0);
        d.head(&row(1, 3, 7, "reset: moving to ORIG_HEAD"));
        assert_eq!(commits(&d), 2);
        // Somewhere unrelated, or nowhere: nothing changes.
        d.head(&row(3, 40, 8, "reset: moving to origin/main"));
        d.head(&row(3, 3, 8, "reset: moving to HEAD"));
        assert_eq!(commits(&d), 2);
    }

    #[test]
    fn branches_pushed_together_are_one_push() {
        let mut d = Day::default();
        let p = |d: &mut Day, b: &str, old, new, at| match d.remote(b, &row(old, new, at, "update by push")) {
            Some(Step::Push { push, .. }) => Some(push),
            _ => None,
        };
        assert_eq!(p(&mut d, "origin/a", 1, 2, 5), Some(0));
        assert_eq!(p(&mut d, "origin/b", 0, 2, 6), Some(0));
        assert_eq!(p(&mut d, "origin/a", 1, 2, 5), None, "read again");
        assert_eq!(p(&mut d, "origin/a", 2, 3, 6), Some(1), "the same branch again");
        assert_eq!(p(&mut d, "origin/b", 2, 3, 60), Some(2));
        assert_eq!(d.remote("origin/a", &row(3, 4, 70, "fetch: fast-forward")), None);
        assert_eq!(d.totals().pushes, 3);
    }

    #[test]
    fn a_pull_counts_once_and_its_rebase_is_no_commit() {
        let mut d = Day::default();
        assert_eq!(d.head(&row(1, 5, 5, "pull --rebase (start): checkout 5")), Some(Step::Pull { old: id(1), new: id(5), merge: false }));
        assert_eq!(d.head(&row(5, 6, 5, "pull --rebase (pick): mine")), None);
        assert_eq!(d.head(&row(6, 7, 9, "pull: Merge made by the 'ort' strategy.")), Some(Step::Pull { old: id(6), new: id(7), merge: true }));
        assert_eq!(d.totals(), Today { pulls: 2, ..Default::default() });
    }

    #[test]
    fn commits_between_two_are_told_from_todays_own() {
        let mut d = Day::default();
        d.head(&row(1, 2, 5, "commit: a"));
        d.head(&row(2, 3, 5, "commit: b"));
        assert_eq!((d.between(&id(1), &id(3)), d.between(&id(2), &id(3)), d.between(&id(9), &id(3))), (Some(2), Some(1), None));
    }

    #[test]
    fn lines_are_summed_without_others_work_and_undone_commits() {
        let mut d = Day::default();
        for n in 2..5 {
            d.head(&row(n - 1, n, 5, &format!("commit: {n}")));
            d.commit(&id(n)).unwrap().lines = Some(Lines { added: 10, removed: 1 });
        }
        d.commit(&id(2)).unwrap().foreign = true;
        d.head(&row(4, 3, 6, "reset: moving to HEAD~1"));
        assert_eq!(d.totals(), Today { commits: 1, lines: Lines { added: 10, removed: 1 }, ..Default::default() });
    }

    #[test]
    fn no_picture_is_dropped_and_only_a_burst_becomes_one() {
        let n = |what, repo: &str, k| News { what, repo: repo.into(), commits: Some(k), lines: Some(Lines { added: 1, removed: 0 }) };
        let mut q = Queue::default();
        for _ in 0..4 {
            q.push(n(What::Commit, "a", 1));
        }
        assert_eq!(q.len(), 4, "a few all wait for their turn");
        for _ in 0..16 {
            q.push(n(What::Commit, "a", 1));
        }
        assert_eq!(q.len(), 4);
        let all: Vec<News> = std::iter::from_fn(|| q.next()).collect();
        assert_eq!(all.iter().filter_map(|n| n.commits).sum::<u32>(), 20);
        assert_eq!(all.iter().filter_map(|n| n.lines).map(|l| l.added).sum::<u64>(), 20);
        // Different ones are never put together.
        for i in 0..8 {
            q.push(n(if i % 2 == 0 { What::Commit } else { What::Push }, "a", 1));
        }
        assert_eq!(q.len(), 8);
    }

    #[test]
    fn git_answers_are_read_without_binary_files() {
        let log = b"\x01aa\x1fOne@Example.com\n\n10\t2\ta.rs\n-\t-\tb.png\n3\t0\tdir/{x => y}/c.rs\n\x01bb\x1fz@z\n";
        assert_eq!(commit_lines(log), [("aa".into(), who("one@example.com"), Lines { added: 13, removed: 2 }), ("bb".into(), who("z@z"), Lines::default())]);
        let diff = b"1\t2\ta b.rs\0-\t-\tpic.png\x004\t5\t\0old.rs\0new.rs\0-\t-\t\0o.png\0n.png\x007\t0\tz\0";
        let l = |added, removed| Lines { added, removed };
        assert_eq!(file_lines(diff), [("a b.rs".into(), l(1, 2)), ("new.rs".into(), l(4, 5)), ("z".into(), l(7, 0))]);
        assert_eq!(file_lines(b""), []);
        assert_eq!((text_lines(b""), text_lines(b"a\nb\n"), text_lines(b"a\nb"), text_lines(b"\0a\n")), (Some(0), Some(2), Some(2), None));
    }

    #[test]
    fn the_places_of_a_log_row() {
        let p = |s: &str| places(s.as_bytes());
        assert_eq!(p(r#"{"type":"user","cwd":"C:\\work\\app","message":{"content":"C:\\secret\\x"}}"#), [r"C:\work\app"]);
        let calls = r#"{"cwd":"C:\\w","message":{"content":[
            {"type":"tool_use","name":"Edit","input":{"file_path":"D:\\r\\a.rs","new_string":"C:\\no\\x"}},
            {"type":"tool_use","name":"Read","input":{"file_path":"D:\\only\\read.rs"}},
            {"type":"tool_use","name":"Bash","input":{"command":"cd /c/Users/me/r && git -C \"C:\\with space\\r\" status; ls C:/x/y"}}]}}"#
            .replace('\n', "");
        assert_eq!(p(&calls), [r"C:\w", r"D:\r\a.rs", "C:/Users/me/r", r"C:\with space\r", "C:/x/y"]);
        let codex = r#"{"type":"response_item","payload":{"arguments":"{\"workdir\":\"C:\\\\w\",\"command\":[\"git\",\"-C\",\"C:\\\\z\\\\r\"]}"}}"#;
        assert_eq!(p(codex), [r"C:\w", r"C:\z\r"]);
        assert_eq!(p(r#"{"payload":{"input":"*** Begin Patch\n*** Update File: C:\\r\\a.rs\n+C:\\no\\x"}}"#), [r"C:\r\a.rs"]);
        assert!(p("{\"cwd\":\"/home/me\"}").is_empty() && p("not json \"cwd\"").is_empty());
        // A web address is no path.
        assert!(p(r#"{"message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"curl https://a/b/c"}}]}}"#).is_empty());
    }
}
