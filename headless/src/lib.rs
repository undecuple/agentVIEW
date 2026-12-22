//! Proof of concept: the approval core of `agentview-headless`.
//!
//! An agent may look (list sessions, read their output, check its own requests) at any time. Everything that changes
//! something (register, start, stop, type into, remove a session) is only a request until a person approves it on
//! the separate approval socket. This module holds the queue and the two protocols; it does not know about sockets
//! or the session manager, so it is tested with a fake.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Pending requests wait at most this long; then they expire and the agent must ask again.
pub const REQUEST_TTL_S: u64 = 600;
/// At most this many requests wait at once, so an agent cannot bury the person in requests.
pub const MAX_PENDING: usize = 16;
pub const MAX_TEXT: usize = 4096;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Create { label: String, dir: String },
    Start { id: String },
    Stop { id: String },
    /// Types `text` (one line) into the session's terminal. Enter is always its own `key` request: typed text can
    /// itself change the screen (answer a dialog, open a menu), so Enter is approved against the screen as it is then.
    Send { id: String, text: String },
    Remove { id: String },
    /// Presses one named key, for menus and dialogs: typed text can never carry escape sequences.
    Key { id: String, key: Key },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Key { Enter, Escape, Up, Down, Left, Right, Tab, Backspace, CtrlC }

impl Key {
    pub fn bytes(self) -> &'static [u8] {
        match self {
            Key::Enter => b"\r", Key::Escape => b"\x1b", Key::Up => b"\x1b[A", Key::Down => b"\x1b[B",
            Key::Right => b"\x1b[C", Key::Left => b"\x1b[D", Key::Tab => b"\t", Key::Backspace => b"\x7f", Key::CtrlC => b"\x03",
        }
    }
}

fn session_id_ok(id: &str) -> bool { id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') }
/// Characters that change what text does or how it looks without being visible: control characters (tab too: it
/// shows as blank but completes paths in a terminal app; the `tab` key covers it), and format characters such as bidirectional overrides, zero-width spaces and tag characters. Typed
/// text with any of them is refused, so what the person reads is what gets typed.
pub fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c as u32, 0xAD | 0x34F | 0x61C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F
            | 0x2028..=0x202E | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF9..=0xFFFB | 0xE0000..=0xE0FFF
            | 0x600..=0x605 | 0x6DD | 0x70F | 0x890 | 0x891 | 0x8E2 | 0x110BD | 0x110CD | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A)
}
fn plain(s: &str) -> bool { !s.chars().any(hidden) }

impl Action {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Action::Create { label, dir } => {
                if label.trim().is_empty() || label.len() > 100 || !plain(label) { return Err("label must be 1-100 bytes of plain text".into()); }
                if !dir.starts_with('/') || dir.len() > 1024 || !plain(dir) { return Err("dir must be an absolute path of plain text".into()); }
            },
            Action::Start { id } | Action::Stop { id } | Action::Remove { id } | Action::Key { id, .. } => if !session_id_ok(id) { return Err("unknown session id format".into()); },
            Action::Send { id, text, .. } => {
                if !session_id_ok(id) { return Err("unknown session id format".into()); }
                if text.len() > MAX_TEXT || !plain(text) { return Err(format!("text must be one line of at most {MAX_TEXT} bytes, without control or invisible format characters")); }
            },
        }
        Ok(())
    }
    /// What the person sees before deciding. Shows the full text that would be typed, never a summary of it.
    pub fn describe(&self) -> String {
        match self {
            Action::Create { label, dir } => format!("register a new session {label:?} in {dir}"),
            Action::Start { id } => format!("start or resume session {id}"),
            Action::Stop { id } => format!("stop session {id}"),
            Action::Send { id, text } => format!("type into session {id}, without pressing Enter ({} bytes, the text follows after \"| \"):\n| {text}", text.len()),
            Action::Remove { id } => format!("remove the record of session {id} (its conversation files stay)"),
            Action::Key { id, key } => format!("press {key:?} in session {id}"),
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum State { Pending, Denied, Expired, Done, Failed }

#[derive(Clone, Debug, Serialize)]
pub struct Request {
    /// Named `request` on the wire: the flattened action has its own `id` (the session's).
    #[serde(rename = "request")]
    pub id: u64,
    #[serde(flatten)]
    pub action: Action,
    pub reason: String,
    pub state: State,
    pub asked_at: u64,
    pub decided_at: Option<u64>,
    pub result: Option<Value>,
    pub error: Option<String>,
}

/// What the core needs from the session manager.
pub trait Sessions {
    fn list(&mut self) -> Result<Value, String>;
    fn read(&mut self, id: &str, offset: u64) -> Result<Value, String>;
    fn run(&mut self, action: &Action) -> Result<Value, String>;
    /// Checks an action when it is asked and again just before it runs, and may rewrite it (to the resolved folder
    /// path, for example), so the person approves exactly what runs.
    fn check(&mut self, _action: &mut Action) -> Result<(), String> { Ok(()) }
    /// The last lines of a session's screen and the output offset they end at. Shown with every typed text and key
    /// press, so the person sees what an Enter or a menu key would answer; the approval must name the same offset.
    fn screen(&mut self, _id: &str) -> (String, u64) { (String::new(), 0) }
    /// Which session an ID is, in words (its label and folder), shown with every request about it.
    fn about(&mut self, _id: &str) -> String { String::new() }
}

/// Why a folder is not safe for an approved session, if it is not. The CLI reads settings, hooks and instructions
/// from the project folder and the folders above it, and runs git there, so a file another user can change could
/// make an approved start run their commands as you without any of it being shown. So:
/// - the folder and every folder above it must be owned by you or root and writable by no one else. That rules out
///   projects under /tmp and other sticky folders: anyone may add a `CLAUDE.md` there after the check, and the CLI
///   loads instruction files from every folder above the project;
/// - in each of them, the CLI's own files (`.claude/`, `.mcp.json`, `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`)
///   and git's (`.git/` with its `config`, `hooks/` and `info/`) must follow the same rule and not be symlinks;
/// - a `.git` file (a linked worktree or submodule) is refused: where it points is not checked.
pub fn folder_problem(dir: &Path, me: u32) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let check = |p: &Path, _above: bool| -> Option<String> {
        let m = match std::fs::symlink_metadata(p) { Ok(m) => m, Err(e) => return Some(format!("{}: {e}", p.display())) };
        if m.file_type().is_symlink() { return Some(format!("{} is a symlink", p.display())); }
        if m.uid() != me && m.uid() != 0 { return Some(format!("{} is owned by user {}", p.display(), m.uid())); }
        if m.mode() & 0o022 != 0 { return Some(format!("{} can be changed by other users", p.display())); }
        None
    };
    let exists = |p: &Path| std::fs::symlink_metadata(p).is_ok();
    // Everything under `root`; in a folder above the project only the first level (your own ~/.claude can be large,
    // and a folder only you can change cannot gain files from others below it).
    let walk = |root: PathBuf, deep: bool| -> Option<String> {
        let mut todo = vec![(root.clone(), 0)];
        let mut seen = 0;
        while let Some((p, depth)) = todo.pop() {
            if !exists(&p) { continue; }
            if let Some(x) = check(&p, false) { return Some(x); }
            seen += 1;
            if seen > 2000 { return Some(format!("{} has too many files to check", root.display())); }
            if p.is_dir() && (deep || depth == 0) {
                if let Ok(rd) = std::fs::read_dir(&p) { todo.extend(rd.flatten().map(|e| (e.path(), depth + 1))); }
            }
        }
        None
    };
    let config = |d: &Path, deep: bool| -> Option<String> {
        for name in [".mcp.json", "CLAUDE.md", "CLAUDE.local.md", "AGENTS.md"] {
            let p = d.join(name);
            if exists(&p) { if let Some(x) = check(&p, false) { return Some(x); } }
        }
        if let Some(x) = walk(d.join(".claude"), deep) { return Some(x); }
        let git = d.join(".git");
        if let Ok(m) = std::fs::symlink_metadata(&git) {
            if !m.is_dir() { return Some(format!("{} is not a folder (linked worktrees and submodules are not supported)", git.display())); }
            if let Some(x) = check(&git, false) { return Some(x); }
            for name in ["config", "config.worktree", "commondir"] {
                let p = git.join(name);
                if name == "commondir" && exists(&p) { return Some(format!("{} points elsewhere (not supported)", p.display())); }
                if exists(&p) { if let Some(x) = check(&p, false) { return Some(x); } }
            }
            for sub in ["hooks", "info"] { if let Some(x) = walk(git.join(sub), true) { return Some(x); } }
        }
        None
    };
    if !dir.is_absolute() { return Some(format!("{} is not an absolute path", dir.display())); }
    if let Some(p) = check(dir, false).or_else(|| config(dir, true)) { return Some(p); }
    for a in dir.ancestors().skip(1) {
        if let Some(p) = check(a, true).or_else(|| config(a, false)) { return Some(p); }
    }
    None
}

pub struct Core<S: Sessions> {
    pub sessions: S,
    requests: Vec<Request>,
    next: u64,
    audit: Box<dyn Write + Send>,
}

fn ok(v: Value) -> Value { json!({"ok": true, "data": v}) }
fn err(e: impl Into<String>) -> Value { json!({"ok": false, "error": e.into()}) }

impl<S: Sessions> Core<S> {
    pub fn new(sessions: S, audit: Box<dyn Write + Send>) -> Self { Self { sessions, requests: Vec::new(), next: 1, audit } }

    fn log(&mut self, event: &str, r: &Request) {
        let _ = writeln!(self.audit, "{}", json!({"event": event, "request": r}));
        let _ = self.audit.flush();
    }
    fn expire(&mut self, now: u64) {
        let mut gone = Vec::new();
        for r in self.requests.iter_mut().filter(|r| r.state == State::Pending && now >= r.asked_at + REQUEST_TTL_S) {
            r.state = State::Expired; r.decided_at = Some(now); gone.push(r.clone());
        }
        for r in gone { self.log("expired", &r); }
        // Keep the last 200 requests for status and history.
        let excess = self.requests.len().saturating_sub(200);
        self.requests.drain(..excess);
    }

    /// The agent socket. Never decides a request.
    pub fn agent(&mut self, req: &Value, now: u64) -> Value {
        self.expire(now);
        match req["op"].as_str().unwrap_or("") {
            "list" => self.sessions.list().map_or_else(err, ok),
            "read" => {
                let (Some(id), offset) = (req["id"].as_str(), req["offset"].as_u64().unwrap_or(0)) else { return err("read needs id"); };
                self.sessions.read(id, offset).map_or_else(err, ok)
            },
            "ask" => {
                let mut action: Action = match serde_json::from_value(req["request"].clone()) { Ok(a) => a, Err(e) => return err(format!("bad request: {e}")) };
                if let Err(e) = action.validate() { return err(e); }
                if let Err(e) = self.sessions.check(&mut action).and_then(|_| action.validate()) { return err(e); }
                let reason = req["reason"].as_str().unwrap_or("").chars().filter(|c| !hidden(*c)).take(500).collect::<String>();
                if self.requests.iter().filter(|r| r.state == State::Pending).count() >= MAX_PENDING { return err("too many requests are waiting for the person"); }
                let r = Request { id: self.next, action, reason, state: State::Pending, asked_at: now, decided_at: None, result: None, error: None };
                self.next += 1;
                self.log("asked", &r);
                let out = json!({"request": r.id, "state": "pending", "note": "waiting for a person to approve; poll with {\"op\":\"status\",\"request\":N}"});
                self.requests.push(r);
                ok(out)
            },
            "status" => match req["request"].as_u64().and_then(|id| self.requests.iter().find(|r| r.id == id)) {
                Some(r) => ok(serde_json::to_value(r).unwrap_or(Value::Null)),
                None => err("unknown request"),
            },
            "requests" => ok(serde_json::to_value(&self.requests).unwrap_or(Value::Null)),
            "approve" | "deny" => err("an agent cannot decide requests; a person approves them on the approval socket"),
            other => err(format!("unknown op {other:?}; ops: list, read, ask, status, requests")),
        }
    }

    /// The approval socket, for the person. Approving runs the action at once and records the outcome.
    pub fn human(&mut self, req: &Value, now: u64) -> Value {
        self.expire(now);
        match req["op"].as_str().unwrap_or("") {
            "pending" => {
                let waiting: Vec<Request> = self.requests.iter().filter(|r| r.state == State::Pending).cloned().collect();
                let p: Vec<Value> = waiting.into_iter().map(|r| {
                    let (screen, offset) = match &r.action { Action::Send { id, .. } | Action::Key { id, .. } => self.sessions.screen(id), _ => (String::new(), 0) };
                    let session = match &r.action { Action::Create { .. } => String::new(), Action::Start { id } | Action::Stop { id } | Action::Send { id, .. }
                        | Action::Remove { id } | Action::Key { id, .. } => self.sessions.about(id) };
                    json!({"request": r.id, "describe": r.action.describe(), "session": session, "reason": r.reason, "asked_at": r.asked_at,
                        "screen": screen, "screen_offset": offset, "detail": r})
                }).collect();
                ok(Value::Array(p))
            },
            "history" => ok(serde_json::to_value(&self.requests).unwrap_or(Value::Null)),
            "list" => self.sessions.list().map_or_else(err, ok),
            op @ ("approve" | "deny") => {
                let Some(id) = req["request"].as_u64() else { return err("needs request"); };
                let Some(i) = self.requests.iter().position(|r| r.id == id) else { return err("unknown request"); };
                if self.requests[i].state != State::Pending { return err(format!("request {id} is not pending")); }
                // Typed text and key presses answer whatever is on the screen, so the approval must be for the screen
                // as it is now. If it has moved on, the request stays pending and the person looks again.
                if op == "approve" {
                    if let Action::Send { id: sid, .. } | Action::Key { id: sid, .. } = &self.requests[i].action {
                        let sid = sid.clone();
                        let (_, offset) = self.sessions.screen(&sid);
                        if req["seen"].as_u64() != Some(offset) {
                            return err("the screen has changed since it was shown (or approve lacked \"seen\": the screen_offset shown); look again");
                        }
                    }
                }
                self.requests[i].decided_at = Some(now);
                if op == "deny" {
                    self.requests[i].state = State::Denied;
                    let r = self.requests[i].clone(); self.log("denied", &r);
                    return ok(json!({"request": id, "state": "denied"}));
                }
                let asked = self.requests[i].action.clone();
                let mut action = asked.clone();
                // Checked again: the folder may have changed since the agent asked.
                let outcome = match self.sessions.check(&mut action) {
                    Err(e) => Err(format!("refused at approval: {e}")),
                    Ok(()) if action != asked => Err("refused at approval: the request resolves differently now; ask again".into()),
                    Ok(()) => self.sessions.run(&action),
                };
                let r = &mut self.requests[i];
                match outcome { Ok(v) => { r.state = State::Done; r.result = Some(v); }, Err(e) => { r.state = State::Failed; r.error = Some(e); } }
                let r = r.clone(); self.log("approved", &r);
                ok(serde_json::to_value(&r).unwrap_or(Value::Null))
            },
            other => err(format!("unknown op {other:?}; ops: pending, approve, deny, history, list, shutdown")),
        }
    }
}

/// Who may connect. The approval socket takes only the person's own user ID. The agent socket takes the person and,
/// when the agent runs as its own user (`--agent-uid`), that user. The agent's user can then reach the agent socket
/// but never the approval socket, so it cannot approve its own requests.
pub fn peer_allowed(approval_socket: bool, peer: u32, me: u32, agent: Option<u32>) -> bool {
    if approval_socket { peer == me } else { peer == me || agent == Some(peer) }
}

/// Terminal output without escape sequences, for an agent to read.
pub fn strip_ansi(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\u{1b}' {
            match it.peek() {
                Some('[') => {
                    it.next();
                    let mut params = String::new();
                    while let Some(&n) = it.peek() {
                        it.next();
                        if ('@'..='~').contains(&n) {
                            // Cursor forward stands for spaces in full-screen programs; keep them as spaces.
                            if n == 'C' { out.extend(std::iter::repeat(' ').take(params.parse::<usize>().unwrap_or(1).min(200))); }
                            break;
                        }
                        params.push(n);
                    }
                },
                Some(']') => { it.next(); while let Some(n) = it.next() { if n == '\u{7}' { break; } if n == '\u{1b}' { it.next(); break; } } },
                _ => { it.next(); },
            }
        } else if c == '\r' || (c.is_control() && c != '\n' && c != '\t') {
            continue;
        } else { out.push(c); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Fake { ran: Vec<Action>, links: std::collections::HashMap<String, String>, out: u64 }
    impl Sessions for Fake {
        // Stands in for resolving a folder: "/link" resolves to whatever `links` says, "/unsafe" is refused.
        fn check(&mut self, a: &mut Action) -> Result<(), String> {
            if let Action::Create { dir, .. } = a {
                if dir == "/unsafe" { return Err("refused: /unsafe can be changed by other users".into()); }
                if let Some(real) = self.links.get(dir.as_str()) { *dir = real.clone(); }
            }
            Ok(())
        }
        fn screen(&mut self, id: &str) -> (String, u64) { (format!("screen of {id}: Do you trust this folder?"), self.out) }
        fn about(&mut self, _id: &str) -> String { "\"trial\" in /real/project".into() }
        fn list(&mut self) -> Result<Value, String> { Ok(json!([{"id": "s"}])) }
        fn read(&mut self, id: &str, offset: u64) -> Result<Value, String> { Ok(json!({"id": id, "offset": offset})) }
        fn run(&mut self, a: &Action) -> Result<Value, String> {
            self.ran.push(a.clone());
            if matches!(a, Action::Remove { .. }) { Err("refused by manager".into()) } else { Ok(json!("ran")) }
        }
    }
    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);
    impl Write for Log {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { self.0.lock().unwrap().extend_from_slice(b); Ok(b.len()) }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    const ID: &str = "0b0c3f5e-6a7b-4c8d-9e0f-112233445566";
    fn core() -> (Core<Fake>, Log) { let l = Log::default(); (Core::new(Fake::default(), Box::new(l.clone())), l) }

    #[test]
    fn an_agent_can_look_but_every_change_waits_for_a_person() {
        let (mut c, log) = core();
        assert_eq!(c.agent(&json!({"op": "list"}), 0)["ok"], true);
        assert_eq!(c.agent(&json!({"op": "read", "id": ID, "offset": 5}), 0)["data"]["offset"], 5);
        let asked = c.agent(&json!({"op": "ask", "reason": "test", "request": {"action": "send", "id": ID, "text": "run the tests"}}), 10);
        let n = asked["data"]["request"].as_u64().unwrap();
        assert!(c.sessions.ran.is_empty(), "nothing runs before approval");
        // The agent socket refuses to decide, whatever it sends.
        for op in ["approve", "deny"] { assert_eq!(c.agent(&json!({"op": op, "request": n}), 11)["ok"], false); }
        assert!(c.sessions.ran.is_empty());
        let pending = c.human(&json!({"op": "pending"}), 12);
        assert!(pending["data"][0]["describe"].as_str().unwrap().contains("run the tests"), "the person sees the full text");
        let done = c.human(&json!({"op": "approve", "request": n, "seen": 0}), 13);
        assert_eq!(done["data"]["state"], "done");
        assert_eq!(c.sessions.ran.len(), 1);
        assert_eq!(c.agent(&json!({"op": "status", "request": n}), 14)["data"]["state"], "done");
        assert_eq!(c.agent(&json!({"op": "status", "request": n}), 14)["data"]["request"], n, "the request number survives next to the session id");
        assert_eq!(c.agent(&json!({"op": "status", "request": n}), 14)["data"]["id"], ID);
        // A decided request cannot be approved again.
        assert_eq!(c.human(&json!({"op": "approve", "request": n, "seen": 0}), 15)["ok"], false);
        assert_eq!(c.sessions.ran.len(), 1);
        let audit = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert_eq!(audit.lines().count(), 2);
        assert!(audit.contains("\"asked\"") && audit.contains("\"approved\""));
    }

    #[test]
    fn denied_expired_failed_and_invalid_requests() {
        let (mut c, _) = core();
        let ask = |c: &mut Core<Fake>, req: Value, now| c.agent(&json!({"op": "ask", "request": req}), now);
        let a = ask(&mut c, json!({"action": "stop", "id": ID}), 0)["data"]["request"].as_u64().unwrap();
        assert_eq!(c.human(&json!({"op": "deny", "request": a}), 1)["data"]["state"], "denied");
        let b = ask(&mut c, json!({"action": "start", "id": ID}), 0)["data"]["request"].as_u64().unwrap();
        assert_eq!(c.agent(&json!({"op": "status", "request": b}), REQUEST_TTL_S)["data"]["state"], "expired");
        assert_eq!(c.human(&json!({"op": "approve", "request": b}), REQUEST_TTL_S)["ok"], false);
        let f = ask(&mut c, json!({"action": "remove", "id": ID}), 0)["data"]["request"].as_u64().unwrap();
        let failed = c.human(&json!({"op": "approve", "request": f}), 1);
        assert_eq!((failed["data"]["state"].as_str(), failed["data"]["error"].as_str()), (Some("failed"), Some("refused by manager")));
        assert!(c.sessions.ran.iter().all(|r| !matches!(r, Action::Stop { .. } | Action::Start { .. })), "denied and expired never ran");
        let k = ask(&mut c, json!({"action": "key", "id": ID, "key": "down"}), 1)["data"]["request"].as_u64().unwrap();
        assert!(c.human(&json!({"op": "pending"}), 1)["data"][0]["describe"].as_str().unwrap().contains("press Down"));
        assert_eq!(c.human(&json!({"op": "approve", "request": k, "seen": 0}), 1)["data"]["state"], "done");
        assert_eq!(Key::Down.bytes(), b"\x1b[B");
        for bad in [json!({"action": "key", "id": ID, "key": "f13"}), json!({"action": "send", "id": ID, "text": "x\u{1b}[2J"}), json!({"action": "create", "label": "a", "dir": "rel/path"}),
                    json!({"action": "start", "id": "../x"}), json!({"action": "shell", "cmd": "rm"}), json!({"action": "stop", "id": ID, "extra": 1})] {
            assert_eq!(ask(&mut c, bad.clone(), 2)["ok"], false, "{bad}");
        }
        for _ in 0..MAX_PENDING { assert_eq!(ask(&mut c, json!({"action": "start", "id": ID}), 3)["ok"], true); }
        assert!(ask(&mut c, json!({"action": "start", "id": ID}), 3)["error"].as_str().unwrap().contains("too many"));
    }

    #[test]
    fn the_person_sees_exactly_what_runs() {
        let (mut c, _) = core();
        let ask = |c: &mut Core<Fake>, req: Value| c.agent(&json!({"op": "ask", "reason": "r\u{202E}evil", "request": req}), 0);
        // Hidden characters and line breaks are refused in typed text, labels and folders.
        for bad in ["a\u{202E}b", "zero\u{200B}width", "two\nlines", "x\r", "tag\u{E0041}", "path\tcompletes", "arabic\u{0600}mark", "music\u{1D173}"] {
            assert_eq!(ask(&mut c, json!({"action": "send", "id": ID, "text": bad}))["ok"], false, "{bad:?}");
        }
        assert_eq!(ask(&mut c, json!({"action": "create", "label": "a\u{2066}b", "dir": "/p"}))["ok"], false);
        assert_eq!(ask(&mut c, json!({"action": "create", "label": "a", "dir": "/unsafe"}))["ok"], false, "an unsafe folder is refused when asked");
        // A folder is shown and stored as it resolves.
        c.sessions.links.insert("/link".into(), "/real/project".into());
        let n = ask(&mut c, json!({"action": "create", "label": "a", "dir": "/link"}))["data"]["request"].as_u64().unwrap();
        assert_eq!(ask(&mut c, json!({"action": "send", "id": ID, "text": "x", "enter": true}))["ok"], false, "Enter is its own request");
        let t = ask(&mut c, json!({"action": "send", "id": ID, "text": "fine line"}))["data"]["request"].as_u64().unwrap();
        let pending = c.human(&json!({"op": "pending"}), 1)["data"].clone();
        assert!(pending[0]["describe"].as_str().unwrap().contains("/real/project") && !pending[0]["describe"].as_str().unwrap().contains("/link"));
        assert_eq!(pending[0]["reason"], "revil", "hidden characters are dropped from the reason");
        assert!(pending[1]["describe"].as_str().unwrap().contains("without pressing Enter (9 bytes"));
        assert!(pending[1]["describe"].as_str().unwrap().ends_with("\n| fine line"));
        assert_eq!(pending[1]["session"], "\"trial\" in /real/project", "requests about a session say which one");
        assert_eq!(pending[0]["describe"], "register a new session \"a\" in /real/project");
        assert!(pending[1]["screen"].as_str().unwrap().contains("trust this folder"), "the screen comes with typed text");
        assert_eq!(pending[0]["screen"], "");
        // If the folder resolves differently by the time the person approves, nothing runs.
        c.sessions.links.insert("/real/project".into(), "/elsewhere".into());
        let r = c.human(&json!({"op": "approve", "request": n}), 2);
        assert_eq!(r["data"]["state"], "failed");
        assert!(c.sessions.ran.is_empty());
        // Typed text is approved for the screen that was shown: once the screen has moved on, it waits.
        c.sessions.out = 7;
        assert_eq!(c.human(&json!({"op": "approve", "request": t, "seen": 0}), 2)["ok"], false);
        assert_eq!(c.human(&json!({"op": "approve", "request": t}), 2)["ok"], false, "seen is required");
        assert_eq!(c.agent(&json!({"op": "status", "request": t}), 2)["data"]["state"], "pending");
        assert_eq!(c.human(&json!({"op": "approve", "request": t, "seen": 7}), 2)["data"]["state"], "done");
        // A label cannot fake the folder.
        let q = ask(&mut c, json!({"action": "create", "label": "x\" in /srv/trusted", "dir": "/p"}))["data"]["request"].as_u64().unwrap();
        let d = c.human(&json!({"op": "pending"}), 3)["data"].as_array().unwrap().iter().find(|p| p["request"] == q).unwrap()["describe"].clone();
        assert_eq!(d, "register a new session \"x\\\" in /srv/trusted\" in /p");
    }

    #[test]
    fn a_folder_others_can_change_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let me = unsafe { libc::geteuid() };
        let set = |p: &Path, m: u32| std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
        // Not under /tmp: a sticky folder above the project is refused by design.
        let base = std::env::var_os("XDG_RUNTIME_DIR").or_else(|| std::env::var_os("HOME")).map(std::path::PathBuf::from).unwrap();
        let t = tempfile::tempdir_in(base).unwrap();
        let dir = std::fs::canonicalize(t.path()).unwrap().join("project");
        std::fs::create_dir_all(dir.join(".claude/hooks")).unwrap();
        std::fs::write(dir.join(".claude/settings.json"), "{}").unwrap();
        set(&dir, 0o700);
        if folder_problem(&dir, me).is_some() {
            // The temporary folder itself sits under a folder others can change; nothing more can be checked here.
            eprintln!("skipped: {}", folder_problem(&dir, me).unwrap());
            return;
        }
        set(&dir, 0o777);
        assert!(folder_problem(&dir, me).unwrap().contains("can be changed by other users"));
        set(&dir, 0o755);
        set(&dir.join(".claude/settings.json"), 0o666);
        assert!(folder_problem(&dir, me).unwrap().contains("settings.json"));
        set(&dir.join(".claude/settings.json"), 0o644);
        std::os::unix::fs::symlink("/etc/passwd", dir.join(".claude/hooks/run")).unwrap();
        assert!(folder_problem(&dir, me).unwrap().contains("is a symlink"));
        std::fs::remove_file(dir.join(".claude/hooks/run")).unwrap();
        std::os::unix::fs::symlink("/tmp", dir.join(".mcp.json")).unwrap();
        assert!(folder_problem(&dir, me).unwrap().contains(".mcp.json"));
        std::fs::remove_file(dir.join(".mcp.json")).unwrap();
        assert_eq!(folder_problem(&dir, me), None);
        // git's config and hooks count too, and a .git file is refused.
        std::fs::create_dir_all(dir.join(".git/hooks")).unwrap();
        std::fs::write(dir.join(".git/config"), "").unwrap();
        set(&dir.join(".git/config"), 0o666);
        assert!(folder_problem(&dir, me).unwrap().contains(".git/config"));
        set(&dir.join(".git/config"), 0o644);
        std::fs::write(dir.join(".git/hooks/post-checkout"), "").unwrap();
        set(&dir.join(".git/hooks/post-checkout"), 0o777);
        assert!(folder_problem(&dir, me).unwrap().contains("post-checkout"));
        set(&dir.join(".git/hooks/post-checkout"), 0o755);
        assert_eq!(folder_problem(&dir, me), None);
        let inner = dir.join("sub");
        std::fs::create_dir(&inner).unwrap();
        std::fs::write(inner.join(".git"), "gitdir: /elsewhere").unwrap();
        assert!(folder_problem(&inner, me).unwrap().contains("not supported"));
        std::fs::remove_file(inner.join(".git")).unwrap();
        // Instruction files in a folder above the project count too.
        std::fs::write(dir.join("CLAUDE.md"), "").unwrap();
        set(&dir.join("CLAUDE.md"), 0o666);
        assert!(folder_problem(&inner, me).unwrap().contains("CLAUDE.md"), "an instruction file above, changeable by others");
        set(&dir.join("CLAUDE.md"), 0o644);
        assert_eq!(folder_problem(&inner, me), None);
        assert!(folder_problem(&dir, me + 1).unwrap().contains("owned by user"), "owned by someone else");
        let shared = dir.join("shared");
        std::fs::create_dir(&shared).unwrap();
        std::fs::create_dir(shared.join("inner")).unwrap();
        set(&shared, 0o777);
        assert!(folder_problem(&shared.join("inner"), me).unwrap().contains("shared"), "a folder above that others can change");
        set(&shared, 0o1777);
        assert!(folder_problem(&shared.join("inner"), me).is_some(), "a sticky folder above is refused too: anyone can add CLAUDE.md there");
    }

    #[test]
    fn only_the_person_reaches_the_approval_socket() {
        let (me, agent) = (1000, 1500);
        assert!(peer_allowed(true, me, me, Some(agent)));
        assert!(!peer_allowed(true, agent, me, Some(agent)), "the agent's user can never approve");
        assert!(peer_allowed(false, agent, me, Some(agent)) && peer_allowed(false, me, me, Some(agent)));
        assert!(!peer_allowed(false, 2000, me, Some(agent)) && !peer_allowed(false, agent, me, None));
    }

    #[test]
    fn ansi_is_stripped_for_reading() {
        assert_eq!(strip_ansi(b"\x1b[1;32mok\x1b[0m\r\n\x1b]0;title\x07done"), "ok\ndone");
        assert_eq!(strip_ansi(b"Quick\x1b[1Csafety\x1b[3Ccheck"), "Quick safety   check");
    }
}
