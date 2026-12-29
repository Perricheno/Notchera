//! Words for what a coding agent does, safe to put on a screen: a file by
//! its name, a page by its host, a shell command by its program, and nothing
//! that looks like a secret.

/// What stands where something was left out.
pub const HIDDEN: &str = "•••";
/// The longest text kept of one action.
const MOST: usize = 80;

/// Any text on one line: no control characters, no secrets, addresses by
/// their host, cut at [`MOST`] characters.
pub fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut hide = false;
    // (A little more than is shown: a secret at the cut is still seen whole.)
    for w in text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).take(MOST) {
        let word = if std::mem::take(&mut hide) { HIDDEN.into() } else { word(w) };
        let bare = w.trim_matches(|c: char| !c.is_alphanumeric()).to_ascii_lowercase();
        // "--token x", "password: x", "Bearer x": the next word is it.
        hide = matches!(bare.as_str(), "bearer" | "basic") || (names_secret(&bare) && (w.starts_with('-') && !w.contains('=') || w.ends_with([':', '='])));
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&word);
    }
    if out.chars().count() > MOST {
        out = out.chars().take(MOST - 1).collect::<String>().trim_end().to_string() + "…";
    }
    out
}

fn word(w: &str) -> String {
    if w.contains("://") {
        return host(w.trim_matches(|c: char| !c.is_alphanumeric())).unwrap_or_else(|| HIDDEN.into());
    }
    if let Some(i) = w.find(['=', ':']) {
        let (key, value) = (&w[..i], &w[i + 1..]);
        // ("auth::login" is a path in code, not a key and its value.)
        if !value.is_empty() && !value.starts_with(':') && names_secret(&key.to_ascii_lowercase()) {
            return format!("{}{HIDDEN}", &w[..=i]);
        }
    }
    let mail = w.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.'));
    if mail || is_secret(w) {
        return HIDDEN.into();
    }
    w.to_string()
}

/// A name that says its value is a secret.
fn names_secret(key: &str) -> bool {
    const PARTS: [&str; 10] = ["token", "secret", "passw", "pwd", "apikey", "auth", "credential", "cookie", "private", "bearer"];
    PARTS.iter().any(|p| key.contains(p)) || key.trim_matches(|c: char| !c.is_alphanumeric()).ends_with("key")
}

/// The shapes keys come in.
fn is_secret(w: &str) -> bool {
    const STARTS: [&str; 14] = ["sk-", "sk_", "pk_", "rk_", "ghp_", "gho_", "ghs_", "github_pat_", "glpat-", "xox", "AKIA", "AIza", "eyJ", "npm_"];
    let run = |s: &str, min: usize| s.len() >= min && s.bytes().filter(u8::is_ascii_digit).count() >= 3 && s.bytes().filter(u8::is_ascii_alphabetic).count() >= 3;
    w.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))).any(|p| {
        let id = p.len() == 36 && p.bytes().filter(|b| *b == b'-').count() == 4 && p.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit());
        id || (p.len() >= 12 && STARTS.iter().any(|s| p.starts_with(s))) || p.split(['-', '_']).any(|r| run(r, 20)) || (run(p, 32) && p.split(['-', '_']).any(|r| run(r, 12)))
    })
}

/// "docs.rs" from "https://user:pass@docs.rs:443/x?y": never the path, the
/// query or a sign-in.
pub fn host(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.split(['/', '?', '#', '\\']).next()?;
    let h = rest.rsplit('@').next()?.split(':').next()?.trim_end_matches('.').to_lowercase();
    let h = h.strip_prefix("www.").unwrap_or(&h);
    let ok = !h.is_empty() && h.len() <= 100 && h.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-')) && !is_secret(h);
    ok.then(|| h.to_string())
}

/// A file's or folder's own name.
pub fn file(path: &str) -> String {
    let name = path.trim().trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("");
    // (A name with "=" or a key in it is read like any other text.)
    clean(name)
}

/// A folder's name to call a project by; nothing for the person's home
/// folder (its name is theirs) and for a drive.
pub fn project(cwd: &str, home: &str) -> Option<String> {
    let ends = ['/', '\\'];
    let cwd = cwd.trim().trim_end_matches(ends);
    if cwd.is_empty() || cwd.ends_with(':') || cwd.eq_ignore_ascii_case(home.trim_end_matches(ends)) {
        return None;
    }
    Some(file(cwd)).filter(|s| !s.is_empty())
}

/// A tool's own name as words: "EnterWorktree", "list_agent_models".
pub fn tool(name: &str) -> String {
    let mut out = String::new();
    let mut low = false;
    for c in name.chars() {
        if matches!(c, '_' | '-' | '.' | ':' | '/') || c.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            low = false;
            continue;
        }
        if c.is_uppercase() && low {
            out.push(' ');
        }
        low = c.is_lowercase() || c.is_ascii_digit();
        out.push(if out.is_empty() { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() });
    }
    clean(out.trim())
}

/// "Server: tool" from "mcp__server__tool"; a server known only by an id
/// leaves the tool alone.
pub fn mcp(name: &str) -> Option<String> {
    let (server, t) = name.strip_prefix("mcp__")?.split_once("__")?;
    Some(server_tool(server, t))
}

pub fn server_tool(server: &str, t: &str) -> String {
    let id = server.len() >= 32 && server.bytes().all(|b| matches!(b, b'-' | b'_') || b.is_ascii_hexdigit());
    let t = tool(t);
    if id || server.is_empty() {
        return t;
    }
    let server = tool(server.strip_prefix("plugin_").unwrap_or(server));
    format!("{server}: {}", t.to_lowercase())
}

// ---------------------------------------------------------------- a command

const SCRIPT: &str = "a script";
/// Programs whose first word is what they are asked to do.
const DOES: [&str; 38] = [
    "git", "cargo", "npm", "pnpm", "yarn", "bun", "deno", "docker", "podman", "kubectl", "helm", "gh", "dotnet", "go", "rustup", "pip", "pip3", "uv", "poetry", "make", "just", "winget", "choco", "scoop", "brew",
    "apt", "terraform", "adb", "flutter", "dart", "gradle", "gradlew", "mvn", "claude", "codex", "wrangler", "vercel", "systemctl",
];
/// Programs that run a file: its name says more.
const RUNS: [&str; 14] = ["python", "python3", "py", "node", "tsx", "ruby", "php", "perl", "bash", "sh", "zsh", "pwsh", "powershell", "java"];
const PLAIN: [&str; 26] = [
    "rg", "grep", "ls", "cat", "head", "tail", "sed", "awk", "find", "curl", "wget", "tar", "unzip", "cp", "mv", "rm", "mkdir", "touch", "echo", "cmake", "ninja", "clang", "gcc", "rustc", "ffmpeg", "jq",
];

/// A shell command as its program and its first plain word: "cargo test",
/// "Get-ChildItem", "python make.py". Never anything else of it: what
/// follows can be a message, a path or a password.
pub fn command(line: &str) -> String {
    for (i, words) in statements(line).into_iter().enumerate().take(6) {
        if let Some(s) = statement(&words, i == 0) {
            return s;
        }
    }
    SCRIPT.into()
}

/// A word and whether it began with a quote.
type Word = (String, bool);

/// The line cut into commands and those into words, quotes kept whole.
fn statements(line: &str) -> Vec<Vec<Word>> {
    let (mut all, mut words) = (Vec::new(), Vec::new());
    let (mut w, mut quoted, mut open) = (String::new(), false, None::<char>);
    let next = |w: &mut String, quoted: &mut bool, words: &mut Vec<Word>| {
        if !w.is_empty() || *quoted {
            words.push((std::mem::take(w), std::mem::take(quoted)));
        }
    };
    // The start of a long script is enough.
    for c in line.chars().take(4000) {
        match open {
            Some(q) if c == q => open = None,
            Some(_) => w.push(c),
            None if c == '"' || c == '\'' => {
                open = Some(c);
                quoted |= w.is_empty();
            }
            None if matches!(c, '\n' | '\r' | ';' | '|' | '&') => {
                next(&mut w, &mut quoted, &mut words);
                if !words.is_empty() {
                    all.push(std::mem::take(&mut words));
                }
            }
            None if c.is_whitespace() => next(&mut w, &mut quoted, &mut words),
            None => w.push(c),
        }
    }
    next(&mut w, &mut quoted, &mut words);
    all.push(words);
    all
}

fn statement(words: &[Word], first: bool) -> Option<String> {
    let mut at = 0;
    loop {
        let (w, quoted) = words.get(at)?;
        // "X=1 cargo test", "$out = cargo test".
        let set = !quoted && (w.starts_with('$') || w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')));
        if set {
            at += 1;
            if words.get(at).is_some_and(|(w, _)| w == "=") {
                at += 1;
            }
        } else if matches!(w.as_str(), "sudo" | "time" | "nohup" | "env" | "." | "exec") {
            at += 1;
        } else if w == "timeout" {
            at += 2;
        } else {
            break;
        }
    }
    let (w, quoted) = &words[at];
    if matches!(w.to_ascii_lowercase().as_str(), "cd" | "set-location" | "pushd" | "popd" | "export" | "set" | "source" | "sleep" | "start-sleep" | "true") || w.starts_with('#') {
        return None;
    }
    let path = w.contains(['/', '\\']);
    let base = w.rsplit(['/', '\\']).next().unwrap_or("");
    let low = base.to_ascii_lowercase();
    let exe = [".exe", ".cmd", ".bat"].into_iter().find(|e| low.ends_with(e));
    let name = &base[..base.len() - exe.map_or(0, str::len)];
    let plain = !name.is_empty() && name.len() <= 40 && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '+')) && name.starts_with(|c: char| c.is_alphabetic()) && !is_secret(name);
    let key = name.to_ascii_lowercase();
    let known = DOES.contains(&key.as_str()) || RUNS.contains(&key.as_str()) || PLAIN.contains(&key.as_str());
    let cmdlet = name.split_once('-').is_some_and(|(v, n)| v.starts_with(|c: char| c.is_ascii_uppercase()) && n.starts_with(|c: char| c.is_ascii_uppercase()) && v.len() <= 12);
    // Text after a quote that never closed can look like a command: past the
    // first one, only what is surely a program is named.
    if !plain || matches!(key.as_str(), "if" | "for" | "foreach" | "while" | "function" | "try" | "do" | "switch" | "param" | "return") || !(known || cmdlet || exe.is_some() || (first && !(*quoted && !path))) {
        return Some(SCRIPT.into());
    }
    let mut rest = words[at + 1..].iter().map(|(w, q)| (w.as_str(), *q));
    let word = |w: Option<(&str, bool)>| w.filter(|(w, q)| !q && w.len() <= 24 && w.starts_with(|c: char| c.is_ascii_lowercase()) && w.chars().all(|c| c.is_ascii_lowercase() || matches!(c, '-' | ':')) && !w.ends_with(':')).map(|(w, _)| w.to_string());
    let mut out = name.to_string();
    if DOES.contains(&key.as_str()) {
        let mut w = rest.next();
        // "git -C <folder> commit".
        while key == "git" && matches!(w, Some(("-C" | "-c", _))) {
            rest.next();
            w = rest.next();
        }
        if let Some(does) = word(w) {
            let run = does == "run" && matches!(key.as_str(), "npm" | "pnpm" | "yarn" | "bun");
            out = format!("{out} {does}");
            if let Some(what) = word(rest.next()).filter(|_| run) {
                out = format!("{out} {what}");
            }
        }
    } else if RUNS.contains(&key.as_str()) {
        let module = |w: &str| w == "-m" && key.starts_with("py");
        let flags = |w: &str| w.starts_with('-') && !matches!(w.to_ascii_lowercase().as_str(), "-c" | "-e" | "-command" | "-encodedcommand" | "--eval");
        while let Some((w, _)) = rest.next() {
            if module(w) {
                out.extend(word(rest.next()).map(|m| format!(" {m}")));
                break;
            }
            let script = [".py", ".js", ".mjs", ".ts", ".ps1", ".sh", ".rb", ".php", ".pl", ".jar"].iter().any(|e| w.to_ascii_lowercase().ends_with(e));
            if script {
                out = format!("{out} {}", file(w));
                break;
            }
            if !flags(w) {
                break;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_its_program_and_a_plain_word() {
        for (line, want) in [
            ("cargo test --workspace -j 6", "cargo test"),
            ("cargo", "cargo"),
            ("cargo +nightly fmt", "cargo"),
            ("cd /some/where && git commit -m \"sample words; more words\"", "git commit"),
            ("git -C 'C:\\sample folder' -c user.name=Sample push origin", "git push"),
            ("RUST_LOG=debug cargo run", "cargo run"),
            ("$env:SAMPLE='a'; & \"C:\\Program Files\\Tool\\tool.exe\" --flag value", "tool"),
            ("$x = Get-Content a.txt; $x", "Get-Content"),
            ("Get-ChildItem -Recurse | Select-Object Name", "Get-ChildItem"),
            ("npm run build:site -- --fast", "npm run build:site"),
            ("python -u tools/make_it.py --all", "python make_it.py"),
            ("python -m pytest -q", "python pytest"),
            ("python -c \"print('sample')\"", "python"),
            ("bash -lc 'sample words'", "bash"),
            ("timeout 60 ./target/debug/notchera.exe --selftest out", "notchera"),
            ("foreach ($f in $files) { sample }", "a script"),
            ("rg -n sample src", "rg"),
            ("", "a script"),
        ] {
            assert_eq!(command(line), want, "{line}");
        }
    }

    #[test]
    fn nothing_typed_after_a_program_gets_out() {
        for line in ["mysql -p hunter", "echo hunter", "curl -H 'X: hunter' https://a.example/hunter", "cat <<EOF\nhunter two\nEOF", "$x = \"it's\nhunter two\"", "cd x\nhunter two", "\"hunter\"", "gh hunter2 x"] {
            assert!(!command(line).contains("hunter"), "{line}: {}", command(line));
        }
    }

    #[test]
    fn secrets_are_hidden_wherever_they_stand() {
        for (text, want) in [
            ("look for api_key=abc in files", "look for api_key=••• in files"),
            ("Authorization: Bearer abc.def", "Authorization: ••• •••"),
            ("--password letmein --fast", "--password ••• --fast"),
            ("sk-made-up-0000000000", "•••"),
            ("ghp_0000madeup0000 here", "••• here"),
            ("key a1b2c3d4e5f6a7b8c9d0e1f2 used", "key ••• used"),
            ("0a1b2c3d-0000-4000-8000-0a1b2c3d4e5f", "•••"),
            ("mail someone@example.com now", "mail ••• now"),
            ("see https://user:pw@www.docs.example/a/b?token=1#x", "see docs.example"),
            ("(https://docs.example/a)", "docs.example"),
            // Ordinary words stay as they are.
            ("Check how tokens are counted in mail::auth::login", "Check how tokens are counted in mail::auth::login"),
            ("page-ai-live-2026-12-29.png", "page-ai-live-2026-12-29.png"),
            ("a\n\tb\u{7}c", "a b c"),
        ] {
            assert_eq!(clean(text), want, "{text}");
        }
        let long = clean(&"word ".repeat(60));
        assert!(long.chars().count() <= MOST && long.ends_with('…'));
    }

    #[test]
    fn a_page_is_its_host() {
        assert_eq!(host("https://user:pw@www.Docs.example:8443/a?key=1").as_deref(), Some("docs.example"));
        assert_eq!(host("docs.example/a/b").as_deref(), Some("docs.example"));
        assert_eq!(host("not a page"), None);
        assert_eq!(host(""), None);
    }

    #[test]
    fn names_read_as_words() {
        assert_eq!(tool("EnterWorktree"), "Enter worktree");
        assert_eq!(tool("list_agent_models"), "List agent models");
        assert_eq!(mcp("mcp__plugin_docs__search_docs").as_deref(), Some("Docs: search docs"));
        assert_eq!(mcp("mcp__0a1b2c3d-0000-4000-8000-0a1b2c3d4e5f__order_list").as_deref(), Some("Order list"));
        assert_eq!(mcp("Read"), None);
        assert_eq!((file(r"C:\a\mail.rs"), file("/a/b/")), ("mail.rs".into(), "b".into()));
        assert_eq!(project(r"C:\Users\sample\code\kite", r"C:\Users\sample").as_deref(), Some("kite"));
        assert_eq!(project(r"C:\Users\Sample\", r"C:\Users\sample"), None);
        assert_eq!(project("C:\\", r"C:\Users\sample"), None);
    }
}
