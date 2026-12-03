//! Who needs the person now, without hooks. Each registered session gets one state from what this app already owns:
//! the tail of its terminal buffer (a permission or question menu drawn by Claude Code or Codex), the tail of its
//! provider log (end of turn or a tool still running), whether its process runs, and, when the person has set them up,
//! the Notification hook lines matched by `session_id`. All reads happen outside the session manager lock.
//!
//! Rule: when the signals disagree or say nothing clear, the state is `working`, never `needs_you`. Nothing here answers,
//! types into or signals a session. Terminal text is returned only for `needs_you` with a recognised menu on screen (its
//! question): one redacted line of at most 80 characters. `needs_you` from a hook alone carries fixed words instead, and
//! every other state carries no terminal text.
use agent_app_sessions::{Probe, TailSummary, Turn};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Terminal bytes inspected per session (the visible screen and some scrollback).
const PTY_TAIL: usize = 16 * 1024;
/// A menu counts only while it is among the last lines drawn.
const RECENT_LINES: usize = 25;
const STUCK_MS: u64 = 20 * 60 * 1000;
/// A spinner redraws itself several times a second; a busy marker followed by longer silence is no longer live.
const BUSY_LIVE_MS: u64 = 3_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State { NeedsYou, Working, Idle, Stuck, Stopped, Refused }

#[derive(Debug, Clone, Serialize)]
pub struct SessionState { pub id: String, pub label: String, pub state: State, pub since: i64, pub reason: String,
    /// Only for `needs_you`: the question of the recognised menu, redacted, at most 80 characters, or "waiting for you".
    pub last_line_redacted: Option<String> }

// ---- Terminal text -------------------------------------------------------------------------------------------------

/// A line that stands for "the screen was erased here" (a whole-line or display erase) or "input was written here". It
/// has no letters, so it is never shown, and a real terminal line cannot contain it (control bytes are dropped).
pub const RESET: &str = "\u{1}";

/// Plain text lines from raw terminal output: escape sequences removed, cursor jumps and carriage returns treated as line
/// breaks (a TUI redraws a frame by moving up and rewriting), frame characters trimmed, empty lines dropped. Erasing a
/// whole line or the display leaves a [`RESET`] line. The first line is dropped when the tail starts mid-stream.
#[cfg(test)]
pub fn screen_lines(bytes: &[u8], cut: bool) -> Vec<String> { screen_lines_marked(bytes, cut, 0) }

/// The plain text lines (see `screen_lines`) with a [`RESET`] line where the output after the last terminal input begins (`input_at` > 0).
pub fn screen_lines_marked(bytes: &[u8], cut: bool, input_at: usize) -> Vec<String> {
    const R: &[u8] = b"\n\x01\n";
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let mut marked = input_at == 0 || input_at > bytes.len();
    while i < bytes.len() {
        if !marked && i >= input_at { out.extend_from_slice(R); marked = true; }
        let b = bytes[i];
        if b == 0x1b {
            match bytes.get(i + 1) {
                Some(b'[') => {
                    let mut j = i + 2;
                    while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) { j += 1; }
                    match bytes.get(j) {
                        Some(b'J') => out.extend_from_slice(R),
                        Some(b'K') if &bytes[i + 2..j] == b"2" => out.extend_from_slice(R),
                        Some(b'A' | b'B' | b'E' | b'F' | b'H' | b'f' | b'd') => out.push(b'\n'),
                        Some(b'C') => out.push(b' '),
                        _ => {}
                    }
                    i = j + 1;
                }
                Some(b']') | Some(b'P') | Some(b'_') | Some(b'^') => {
                    // OSC / DCS / APC / PM: up to BEL or ESC \.
                    let mut j = i + 2;
                    while j < bytes.len() && bytes[j] != 0x07 && !(bytes[j] == 0x1b && bytes.get(j + 1) == Some(&b'\\')) { j += 1; }
                    i = if bytes.get(j) == Some(&0x07) { j + 1 } else { j + 2 };
                }
                Some(_) => i += 2,
                None => i += 1,
            }
            continue;
        }
        match b {
            b'\r' | b'\n' => out.push(b'\n'),
            b'\t' => out.push(b' '),
            0..=0x1f | 0x7f => {}
            _ => out.push(b),
        }
        i += 1;
    }
    if !marked { out.extend_from_slice(R); }
    let text = String::from_utf8_lossy(&out);
    let mut lines: Vec<String> = text.split('\n').map(clean_line).filter(|l| !l.is_empty()).collect();
    if cut && !lines.is_empty() { lines.remove(0); }
    lines.dedup_by(|a, b| a == RESET && b == RESET);
    lines
}

fn clean_line(l: &str) -> String {
    let frame = |c: char| c.is_whitespace() || matches!(c, '│' | '┃' | '║' | '╭' | '╮' | '╰' | '╯' | '─' | '━' | '═' | '┌' | '┐' | '└' | '┘' | '├' | '┤' | '▌' | '▐' | '⎿');
    l.trim_matches(frame).to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompt { Permission, Question }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker { Busy, InputBox }

/// What the last lines of the terminal show: a menu waiting for a choice (its kind and last line), the line that asks
/// the question, the last busy or idle marker, and the last erase or input ([`RESET`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScreenRead { pub prompt: Option<(Prompt, usize)>, pub asked: Option<usize>, pub marker: Option<(Marker, usize)>, pub reset: Option<usize>, pub lines: usize }

/// Selection cursors of the two TUIs (Claude Code draws ❯, Codex ›). A plain `>` is not one: it starts quotes, diffs and
/// shell text.
const CURSORS: [char; 2] = ['❯', '›'];
/// `1. Yes` style option, optionally behind the selection cursor. Returns (number, has_cursor, text).
fn option(line: &str) -> Option<(u32, bool, String)> {
    let mut s = line.trim_start();
    let mut cursor = false;
    if let Some(c) = s.chars().next().filter(|c| CURSORS.contains(c)) { s = s[c.len_utf8()..].trim_start(); cursor = true; }
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 2 { return None; }
    let rest = s[digits.len()..].strip_prefix('.')?;
    if !rest.starts_with(' ') { return None; }
    Some((digits.parse().ok()?, cursor, rest.trim().to_lowercase()))
}
fn question(line: &str) -> bool {
    let l = line.to_lowercase();
    l.len() <= 240 && l.ends_with('?')
        && ["do you want ", "do you trust ", "would you like ", "allow ", "approve "].iter().any(|p| l.starts_with(p))
}
/// A numbered menu right below `from` (within 12 lines): option 1 says yes/allow/approve, there is an option 2, and one
/// option carries the selection cursor. Returns the index of its last option line.
fn menu_after(lines: &[String], from: usize) -> Option<usize> {
    let (mut yes, mut two, mut cursor, mut last) = (false, false, false, None);
    for (i, l) in lines.iter().enumerate().skip(from + 1).take(12) {
        let Some((n, c, text)) = option(l) else { continue };
        if n == 1 && ["yes", "allow", "approve", "proceed"].iter().any(|w| text.starts_with(w)) { yes = true; }
        if n == 2 { two = true; }
        cursor |= c;
        last = Some(i);
    }
    (yes && two && cursor).then_some(last).flatten()
}
fn footer(line: &str) -> bool {
    let l = line.to_lowercase();
    (l.contains("enter to select") || l.contains("enter to confirm")) && (l.contains("esc to cancel") || l.contains("to navigate"))
}

/// Reads the last lines: a permission menu (question plus numbered yes/no options with a cursor), a question menu (options
/// with a cursor above a select/cancel footer), and the busy (`esc to interrupt`) or input-box (`? for shortcuts`) markers.
pub fn read_screen(lines: &[String]) -> ScreenRead {
    let mut r = ScreenRead { lines: lines.len(), ..Default::default() };
    let start = lines.len().saturating_sub(80);
    for i in start..lines.len() {
        if lines[i] == RESET { r.reset = Some(i); continue; }
        let l = lines[i].to_lowercase();
        if l.contains("esc to interrupt") { r.marker = Some((Marker::Busy, i)); }
        else if l.contains("? for shortcuts") { r.marker = Some((Marker::InputBox, i)); }
        if question(&lines[i]) {
            if let Some(end) = menu_after(lines, i) { r.prompt = Some((Prompt::Permission, end)); r.asked = Some(i); }
        }
        if footer(&lines[i]) {
            let from = i.saturating_sub(20);
            let has_cursor_option = lines[from..i].iter().any(|l| option(l).is_some_and(|(_, c, _)| c));
            let is_permission = r.prompt.is_some_and(|(p, end)| p == Prompt::Permission && i.saturating_sub(end) <= 4);
            if has_cursor_option {
                if !is_permission {
                    // The question is the line right above the first option.
                    r.asked = (from..i).find(|&k| option(&lines[k]).is_some()).and_then(|k| k.checked_sub(1)).filter(|&k| k >= from && lines[k] != RESET && option(&lines[k]).is_none());
                }
                r.prompt = Some((if is_permission { Prompt::Permission } else { Prompt::Question }, i));
            }
        }
    }
    r
}

impl ScreenRead {
    /// A menu is waiting only when it is among the last lines, nothing busy or idle was drawn after it, and the screen
    /// was not erased and no input was written after it (a dismissed menu stays in the byte stream until something else
    /// covers it; it counts again only when it is drawn anew).
    pub fn waiting(&self) -> Option<Prompt> {
        let (p, at) = self.prompt?;
        if self.lines.saturating_sub(at + 1) >= RECENT_LINES { return None; }
        if self.marker.is_some_and(|(_, m)| m > at) { return None; }
        if self.reset.is_some_and(|r| r > at) { return None; }
        Some(p)
    }
    fn busy_last(&self) -> bool { self.marker.is_some_and(|(m, _)| m == Marker::Busy) }
    fn input_box_last(&self) -> bool { self.marker.is_some_and(|(m, _)| m == Marker::InputBox) }
}

/// The last line that says something (letters or digits), redacted, at most 80 characters.
pub fn last_line(lines: &[String]) -> Option<String> {
    lines.iter().rev().find(|l| l.chars().any(|c| c.is_alphanumeric())).map(|l| shown(l))
}
fn shown(line: &str) -> String { agent_app_core::policy::redact(line).chars().filter(|c| !c.is_control()).take(80).collect() }

/// Shown for `needs_you` when no known menu is on screen (a hook or another signal said so): fixed words, no terminal text.
pub const WAITING_TEXT: &str = "waiting for you";
/// The only terminal text a state carries: for `needs_you` with a recognised menu on screen, the question of that menu
/// (or the last line of it). `needs_you` without a recognised menu gets [`WAITING_TEXT`], because the last line could be
/// anything the session printed. Every other state: none.
pub fn shown_line(state: State, lines: &[String], screen: &ScreenRead) -> Option<String> {
    if state != State::NeedsYou { return None; }
    if screen.waiting().is_none() { return Some(WAITING_TEXT.into()); }
    match screen.asked.and_then(|k| lines.get(k)) {
        Some(q) if q.chars().any(|c| c.is_alphanumeric()) => Some(shown(q)),
        _ => last_line(lines),
    }
}

// ---- Classification ------------------------------------------------------------------------------------------------

/// A hook line for this session (kind and time only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hook { pub t: i64, pub kind: String }

pub struct Observed<'a> {
    pub running: bool,
    pub status: &'a str,
    pub exit_info: Option<&'a str>,
    /// Milliseconds since the terminal last printed (None: nothing printed in this app run).
    pub idle_ms: Option<u64>,
    pub screen: ScreenRead,
    pub transcript: Option<&'a TailSummary>,
    pub hook: Option<&'a Hook>,
    /// When this launch started (unix seconds). Hook lines written before it belong to an earlier process.
    pub launched: Option<i64>,
    pub now: i64,
}

/// Pure decision. Returns the state, a short reason, and a start time when one is known from the signals themselves.
pub fn classify(o: &Observed) -> (State, String, Option<i64>) {
    if !o.running {
        return match o.status {
            "launch_failed" => (State::Refused, "launch failed; no input was replayed — inspect, then start again".into(), None),
            "bootstrap_unknown" => (State::Refused, "identity needs review — check the provider's past sessions before starting".into(), None),
            "interrupted" => (State::Stopped, "interrupted when the app last closed".into(), None),
            "registered" => (State::Stopped, "not started yet".into(), None),
            "exited" => (State::Stopped, o.exit_info.map(|e| format!("ended ({e})")).unwrap_or_else(|| "ended".into()), None),
            _ => (State::Stopped, "stopped".into(), None),
        };
    }
    let idle = o.idle_ms.unwrap_or(0);
    let last_output = o.idle_ms.map(|ms| o.now - (ms / 1000) as i64);
    let log_age_ms = o.transcript.map(|t| (o.now - t.modified).max(0) as u64 * 1000);
    let busy = o.screen.busy_last() && idle < BUSY_LIVE_MS;
    // 1. A menu on screen that nothing has been drawn after (and that has stayed for a moment). Both CLIs log the tool
    // call before they ask, so with a log at hand the menu counts only while the log still shows a tool running (or says
    // nothing clear). A log that ended the turn or moved on means the menu was answered or declined and is stale.
    let menu_current = o.transcript.is_none_or(|t| matches!(t.turn, Turn::ToolRunning(_) | Turn::Unknown));
    if idle >= 1000 && menu_current {
        if let Some(p) = o.screen.waiting() {
            return (State::NeedsYou, match p { Prompt::Permission => "permission prompt on screen", Prompt::Question => "question on screen" }.into(), None);
        }
    }
    // 2. The provider's own hook said so for this launch, and neither the terminal nor the log moved since.
    if let Some(h) = o.hook.filter(|h| o.launched.is_none_or(|l| h.t >= l)) {
        let quiet_since = last_output.is_none_or(|t| h.t + 3 >= t) && o.transcript.is_none_or(|t| h.t + 3 >= t.modified);
        if quiet_since && !busy {
            match h.kind.as_str() {
                "permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog" | "agent_needs_input" => return (State::NeedsYou, "the agent's hook says it is waiting for your decision".into(), Some(h.t)),
                "idle_prompt" | "turn_complete" => return (State::Idle, "the agent's hook says the turn is finished".into(), Some(h.t)),
                _ => {}
            }
        }
    }
    let quiet_log = |ms: u64| log_age_ms.is_none_or(|a| a >= ms);
    let since_quiet = || match (last_output, o.transcript.map(|t| t.modified)) { (Some(a), Some(b)) => Some(a.max(b)), (a, b) => a.or(b) };
    // 3. The log ended the turn and the terminal has calmed down.
    if !busy {
        let turn = o.transcript.map(|t| &t.turn);
        let ended = match turn {
            Some(Turn::EndOfTurn) => idle >= 5_000 && quiet_log(5_000),
            Some(Turn::Replied) => idle >= 30_000 && quiet_log(30_000),
            None | Some(Turn::Unknown) => o.screen.input_box_last() && idle >= 30_000 && quiet_log(30_000),
            _ => false,
        };
        if ended { return (State::Idle, if matches!(turn, Some(Turn::EndOfTurn | Turn::Replied)) { "end of turn" } else { "input box shown, no output" }.into(), since_quiet()); }
    }
    // 4. Otherwise working; stuck when neither the terminal nor the log moved for 20 minutes.
    if idle >= STUCK_MS && quiet_log(STUCK_MS) {
        return (State::Stuck, format!("no output and no log growth for {} min", idle / 60_000), since_quiet());
    }
    let reason = match o.transcript.map(|t| &t.turn) {
        Some(Turn::ToolRunning(name)) => format!("running {name}"),
        Some(Turn::Working) => "answering".into(),
        _ if busy => "busy".into(),
        _ => "running".into(),
    };
    (State::Working, reason, None)
}

// ---- Hook lines, matched by session id -----------------------------------------------------------------------------

/// Where the last look stopped in one hook file: the path it read and the byte offset after its last complete line.
type HookPos = Option<(PathBuf, u64)>;
#[derive(Default)]
struct HookTail { claude: HookPos, codex: HookPos, last: HashMap<String, Hook> }
static HOOKS: Mutex<Option<HookTail>> = Mutex::new(None);

/// New hook lines since the last look (the first look starts at the last 64 KiB). Latest line per session id. Call it
/// outside the transcript-cache lock: it opens files.
pub fn hook_lines() -> HashMap<String, Hook> {
    let paths = [super::hooksignal::file().ok(), super::hooksignal::codex_file().ok()];
    hook_lines_in(&HOOKS, paths, super::hooksignal::file_len, super::hooksignal::read_new)
}

/// The hook lock is held only to copy where each file was read up to and to publish what a read found, never while a
/// file is opened or read, so a slow hook file delays only its own reader. A read is published only when the stored
/// position is still the one it started from; otherwise another reader has already moved that file on (and stored its
/// lines), and this read is dropped, so a position never goes back.
fn hook_lines_in(tail: &Mutex<Option<HookTail>>, paths: [Option<PathBuf>; 2], len: impl Fn(&Path) -> u64,
    mut read: impl FnMut(&Path, &mut u64) -> Vec<super::hooksignal::Signal>) -> HashMap<String, Hook> {
    let lock = || tail.lock().unwrap_or_else(|e| e.into_inner());
    let start: [HookPos; 2] = { let mut g = lock(); let h = g.get_or_insert_with(HookTail::default); [h.claude.clone(), h.codex.clone()] };
    let mut got: [Option<((PathBuf, u64), Vec<super::hooksignal::Signal>)>; 2] = [None, None];
    for (i, path) in paths.into_iter().enumerate() {
        let Some(path) = path else { continue };
        let mut off = match &start[i] { Some((p, o)) if *p == path => *o, _ => len(&path).saturating_sub(64 * 1024) };
        let mut lines = Vec::new();
        for _ in 0..8 {
            let new = read(&path, &mut off);
            if new.is_empty() { break; }
            lines.extend(new);
        }
        got[i] = Some(((path, off), lines));
    }
    let mut g = lock();
    let h = g.get_or_insert_with(HookTail::default);
    for (i, slot) in [&mut h.claude, &mut h.codex].into_iter().enumerate() {
        let Some((pos, lines)) = got[i].take() else { continue };
        if *slot != start[i] { continue; }
        *slot = Some(pos);
        for s in lines { h.last.insert(s.session, Hook { t: s.t, kind: s.kind }); }
    }
    if h.last.len() > 256 { let mut v: Vec<_> = h.last.drain().collect(); v.sort_by_key(|(_, x)| -x.t); v.truncate(128); h.last = v.into_iter().collect(); }
    h.last.clone()
}

// ---- Since -----------------------------------------------------------------------------------------------------------

/// Per app session id: the state last published and since when it has held.
type Since = HashMap<String, (State, i64)>;
static SINCE: Mutex<Option<Since>> = Mutex::new(None);
/// "2026-11-24T10:00:00Z" to unix seconds.
fn parse_utc(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' { return None; }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) { return None; }
    let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400 + hh * 3600 + mm * 60 + ss)
}

pub(crate) fn now_s() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }

/// What one session looks like now, read with no state lock held.
struct Seen { id: String, label: String, state: State, reason: String, hint: Option<i64>, shown: Option<String> }

/// States for a roster copied under the manager lock. Runs outside it (terminal tails and logs); `hooks` comes from
/// [`hook_lines`], read before the transcript cache is locked.
pub fn states(probes: &[Probe], tails: &agent_app_sessions::TailCache, hooks: &HashMap<String, Hook>) -> Vec<SessionState> {
    let now = now_s();
    tails.retain(&probes.iter().map(|p| p.info.id.as_str()).collect::<Vec<_>>());
    stamped(&SINCE, probes, |p| observe(p, tails, hooks, now), now)
}

/// The terminal tail, the provider log (through the transcript cache) and the classification of one session.
fn observe(p: &Probe, tails: &agent_app_sessions::TailCache, hooks: &HashMap<String, Hook>, now: i64) -> Seen {
    let s = &p.info;
    let (tail, input_at) = p.pty_tail_marked(PTY_TAIL);
    let lines = screen_lines_marked(&tail, tail.len() >= PTY_TAIL, input_at);
    let screen = read_screen(&lines);
    let (_, idle_ms) = p.output();
    let transcript = if p.running { p.transcript(tails) } else { None };
    let native = s.provider_session_id.as_deref().unwrap_or(&s.id);
    let o = Observed { running: p.running, status: &s.status, exit_info: s.exit_info.as_deref(), idle_ms, screen,
        transcript: transcript.as_ref(), hook: hooks.get(native), launched: p.started_at, now };
    let (state, reason, hint) = classify(&o);
    let hint = hint.or_else(|| if state == State::Stopped { s.exit_at.as_deref().and_then(parse_utc) } else { None });
    Seen { id: s.id.clone(), label: s.label.clone(), state, reason, hint, shown: shown_line(state, &lines, &screen) }
}

/// Observes every session with no lock held; the since lock is taken only to copy the map before and to publish after.
/// An entry is published only when it is still the one this read started from; otherwise another reader published
/// meanwhile, its entry stays (it is never moved back) and this read only reports its own state against it.
fn stamped<P>(since: &Mutex<Option<Since>>, items: &[P], observe: impl FnMut(&P) -> Seen, now: i64) -> Vec<SessionState> {
    let lock = || since.lock().unwrap_or_else(|e| e.into_inner());
    let start: Since = lock().clone().unwrap_or_default();
    let seen: Vec<Seen> = items.iter().map(observe).collect();
    let mut g = lock();
    let map = g.get_or_insert_with(HashMap::new);
    // Forget sessions that left the roster, unless another reader changed their entry meanwhile.
    map.retain(|id, v| seen.iter().any(|s| s.id == *id) || start.get(id) != Some(v));
    seen.into_iter().map(|s| {
        let current = map.get(&s.id).copied();
        let first_seen = match current { Some((st, t)) if st == s.state => t, _ => now };
        if current == start.get(&s.id).copied() { map.insert(s.id.clone(), (s.state, first_seen)); }
        let at = s.hint.map_or(first_seen, |h| h.min(now));
        SessionState { id: s.id, label: s.label, state: s.state, since: at, reason: s.reason, last_line_redacted: s.shown }
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn lines(raw: &str) -> Vec<String> { screen_lines(raw.as_bytes(), false) }
    fn waiting(raw: &str) -> Option<Prompt> { read_screen(&lines(raw)).waiting() }

    // Claude Code permission menu as drawn (colours, cursor moves, frame).
    const CLAUDE_BASH: &str = "\x1b[2K\x1b[1A\x1b[2K\x1b[G╭──────────────────────────────╮\r\n│ \x1b[1mBash command\x1b[22m                 │\r\n│   cargo test --offline       │\r\n│ Do you want to proceed?      │\r\n│ \x1b[36m❯\x1b[39m 1. Yes                     │\r\n│   2. Yes, and don't ask again for cargo test commands in this folder │\r\n│   3. No, and tell Claude what to do differently (esc) │\r\n╰──────────────────────────────╯\r\n";
    const CLAUDE_EDIT: &str = "⏺ Update(src/main.rs)\r\n Do you want to make this edit to main.rs?\r\n ❯ 1. Yes\r\n   2. Yes, allow all edits during this session (shift+tab)\r\n   3. No, and tell Claude what to do differently (esc)\r\n";
    const CLAUDE_TRUST: &str = " Do you trust the files in this folder?\r\n ❯ 1. Yes, proceed\r\n   2. No, exit\r\n Enter to confirm · Esc to exit\r\n";
    const CLAUDE_ASK: &str = "⏺ I have two options.\r\n Which branch should I use?\r\n ❯ 1. main\r\n     The default branch\r\n   2. release\r\n   3. Type something.\r\n Enter to select · ↑/↓ to navigate · Esc to cancel\r\n";
    const CODEX_RUN: &str = "\x1b[1m Would you like to run the following command?\x1b[0m\r\n  $ cargo build\r\n › 1. Yes, proceed (y)\r\n   2. Yes, and don't ask again for this command (a)\r\n   3. No, and tell Codex what to do differently (esc)\r\n Press enter to confirm or esc to cancel\r\n";

    #[test] fn matchers_find_the_menus_of_both_tuis() {
        assert_eq!(waiting(CLAUDE_BASH), Some(Prompt::Permission));
        assert_eq!(waiting(CLAUDE_EDIT), Some(Prompt::Permission));
        assert_eq!(waiting(CLAUDE_TRUST), Some(Prompt::Permission));
        assert_eq!(waiting(CLAUDE_ASK), Some(Prompt::Question));
        assert_eq!(waiting(CODEX_RUN), Some(Prompt::Permission));
    }
    #[test] fn proceed_inside_output_or_code_is_not_a_prompt() {
        // A script printed by a tool, a diff and a model reply: question text and even numbered lists, but no menu cursor.
        let script = "⏺ Bash(cat deploy.sh)\r\n  ⎿ read -p \"Do you want to proceed? [y/N]\" ok\r\n     if [ \"$ok\" = y ]; then echo proceed?; fi\r\n";
        assert_eq!(waiting(script), None);
        let diff = "+    if confirm(\"Do you want to proceed?\"):\r\n+        print(\"1. Yes\")\r\n+        print(\"2. No\")\r\n";
        assert_eq!(waiting(diff), None);
        let reply = "  Do you want to proceed?\r\n  1. Yes, run the migration\r\n  2. No, stop here\r\n";
        assert_eq!(waiting(reply), None, "a numbered list without a selection cursor is model text");
        let tool_out = "  ⎿  Do you want to proceed?\r\n     1. Yes\r\n     2. No\r\n";
        assert_eq!(waiting(tool_out), None, "tool output: bare question and indented options, no cursor");
        let quoted = "  ⎿  Do you want to proceed?\r\n> 1. Yes\r\n> 2. No\r\n";
        assert_eq!(waiting(quoted), None, "a plain > is a quote or shell prefix, not a selection cursor");
        let diff_bare = "Do you want to proceed?\r\n+  1. Yes\r\n+  2. No\r\n";
        assert_eq!(waiting(diff_bare), None, "diff lines under a bare question");
        let code = "fn main() { let ok = ask(\"proceed?\"); }\r\n> 1. Yes\r\n";
        assert_eq!(waiting(code), None, "no question line and no second option");
        let help = "Usage: tool [options]\r\n  Enter to select an item; Esc to cancel\r\n";
        assert_eq!(waiting(help), None, "a footer without a cursor option is help text");
    }
    #[test] fn an_answered_or_old_menu_is_not_waiting() {
        // Answered: the spinner is drawn after the menu.
        let answered = format!("{CLAUDE_BASH}\x1b[2K\x1b[1A✻ Running… (3s · esc to interrupt)\r\n");
        assert_eq!(waiting(&answered), None);
        assert!(read_screen(&lines(&answered)).busy_last());
        // Back at the input box.
        let idle = format!("{CLAUDE_EDIT}╭────╮\r\n│ >  │\r\n╰────╯\r\n  ? for shortcuts\r\n");
        assert_eq!(waiting(&idle), None);
        // Scrolled away: many lines of output after it.
        let old = format!("{CODEX_RUN}{}", "output line\r\n".repeat(40));
        assert_eq!(waiting(&old), None);
        // Codex working line.
        let codex = format!("{CODEX_RUN}• Working (4s • esc to interrupt)\r\n");
        assert_eq!(waiting(&codex), None);
    }
    #[test] fn screen_text_drops_escapes_and_a_cut_first_line() {
        let l = screen_lines(b"tail of an old li\x1b[31mne\x1b[0m\r\nnext\x1b]0;title\x07 line\r\n\x1b[1Cx", true);
        assert_eq!(l, vec!["next line".to_string(), "x".to_string()]);
    }
    #[test] fn last_line_is_redacted_and_short() {
        let l = vec!["first".to_string(), format!("export ANTHROPIC_API_KEY=sk-ant-{} and more text that goes on", "a".repeat(40)), "────".to_string()];
        let got = last_line(&l).unwrap();
        assert!(!got.contains("sk-ant-aaaa"), "{got}");
        assert!(got.chars().count() <= 80);
        assert_eq!(last_line(&["│ ╰─ │".to_string()]), None);
    }

    fn obs<'a>(idle_ms: Option<u64>, screen: ScreenRead, transcript: Option<&'a TailSummary>, hook: Option<&'a Hook>) -> Observed<'a> {
        Observed { running: true, status: "running", exit_info: None, idle_ms, screen, transcript, hook, launched: None, now: 1_000_000 }
    }
    fn tail(turn: Turn, age_s: i64) -> TailSummary { TailSummary { turn, modified: 1_000_000 - age_s, ..Default::default() } }

    #[test] fn unsure_is_working_never_needs_you() {
        let none = ScreenRead::default();
        assert_eq!(classify(&obs(Some(0), none, None, None)).0, State::Working);
        assert_eq!(classify(&obs(Some(600_000), none, None, None)).0, State::Working, "quiet but nothing says idle");
        // A menu that is still being drawn (output this very moment) is not reported yet.
        let menu = read_screen(&lines(CLAUDE_BASH));
        assert_eq!(classify(&obs(Some(100), menu, None, None)).0, State::Working);
        assert_eq!(classify(&obs(Some(2_000), menu, None, None)).0, State::NeedsYou);
        // A hook line older than the latest output is stale.
        let hook = Hook { t: 1_000_000 - 120, kind: "permission_prompt".into() };
        assert_eq!(classify(&obs(Some(30_000), none, None, Some(&hook))).0, State::Working);
        assert_eq!(classify(&obs(Some(200_000), none, None, Some(&hook))).0, State::NeedsYou);
        // A live busy marker (the spinner still redraws) beats the hook.
        let busy = read_screen(&lines("✻ Thinking… (esc to interrupt)\r\n"));
        let fresh = Hook { t: 1_000_000, kind: "permission_prompt".into() };
        assert_eq!(classify(&obs(Some(500), busy, None, Some(&fresh))).0, State::Working);
    }
    #[test] fn a_menu_the_log_has_moved_past_is_stale() {
        let menu = read_screen(&lines(CLAUDE_BASH));
        let end = tail(Turn::EndOfTurn, 60);
        assert_eq!(classify(&obs(Some(2_000), menu, Some(&end), None)).0, State::Working);
        for turn in [Turn::Replied, Turn::Working] {
            let t = tail(turn, 60);
            assert_ne!(classify(&obs(Some(2_000), menu, Some(&t), None)).0, State::NeedsYou);
        }
        // Declined with Esc: the TUI erases the menu's lines and draws a few lines and an input box whose footer is a mode
        // line, not "? for shortcuts". The erase alone is enough, with or without a log.
        let after = "  ⎿  Interrupted by user\r\n╭────╮\r\n│ >  │\r\n╰────╯\r\n  ⏵⏵ accept edits on (shift+tab to cycle)\r\n";
        let erase = format!("{}\x1b[2K\x1b[G", "\x1b[2K\x1b[1A".repeat(7));
        let declined = read_screen(&lines(&format!("{CLAUDE_BASH}{erase}{after}")));
        assert_eq!(declined.waiting(), None, "a menu erased after it was drawn is not waiting");
        assert_ne!(classify(&obs(Some(60_000), declined, None, None)).0, State::NeedsYou, "no log: still not needs_you");
        let interrupted = tail(Turn::EndOfTurn, 2);
        assert_ne!(classify(&obs(Some(2_000), declined, Some(&interrupted), None)).0, State::NeedsYou);
        assert_eq!(classify(&obs(Some(60_000), declined, Some(&tail(Turn::EndOfTurn, 60)), None)).0, State::Idle);
        // The log still shows the tool waiting (or nothing clear): the menu counts.
        for turn in [Turn::ToolRunning("Bash".into()), Turn::Unknown] {
            let t = tail(turn, 5);
            assert_eq!(classify(&obs(Some(2_000), menu, Some(&t), None)).0, State::NeedsYou);
        }
    }
    #[test] fn a_dismissed_menu_does_not_stay_needs_you() {
        // First-run trust prompt (no log yet): Esc or a choice was typed and the TUI redrew a short frame without a
        // known footer. The input written after the menu invalidates it even when nothing was erased.
        let redraw = "\r\n  Exiting…\r\n";
        let raw = format!("{CLAUDE_TRUST}{redraw}");
        let input_at = CLAUDE_TRUST.len();
        let typed = read_screen(&screen_lines_marked(raw.as_bytes(), false, input_at));
        assert_eq!(typed.waiting(), None);
        assert_eq!(classify(&obs(Some(120_000), typed, None, None)).0, State::Working);
        // Input right after the menu and nothing printed since: not waiting either.
        let just_typed = read_screen(&screen_lines_marked(CLAUDE_TRUST.as_bytes(), false, CLAUDE_TRUST.len()));
        assert_eq!(just_typed.waiting(), None);
        // Without that input the same bytes would still read as the menu (the case the input mark exists for).
        assert_eq!(read_screen(&lines(&raw)).waiting(), Some(Prompt::Permission));
        // Fresh evidence: the menu drawn anew after the input (arrow keys redraw the whole frame) counts again.
        let moved = format!("{CLAUDE_BASH}{CLAUDE_BASH}");
        let again = read_screen(&screen_lines_marked(moved.as_bytes(), false, CLAUDE_BASH.len()));
        assert_eq!(again.waiting(), Some(Prompt::Permission));
        // A redraw of the same menu (erase, then the menu) is still the menu.
        let erase = format!("{}\x1b[2K\x1b[G", "\x1b[2K\x1b[1A".repeat(7));
        assert_eq!(waiting(&format!("{CLAUDE_EDIT}{erase}{CLAUDE_EDIT}")), Some(Prompt::Permission));
        // A display erase after a menu also clears it.
        assert_eq!(waiting(&format!("{CODEX_RUN}\x1b[J")), None);
        assert_eq!(waiting(&format!("{CODEX_RUN}\x1b[2J\x1b[H")), None);
        // Erasing to the end of a line is ordinary drawing, not a clear.
        assert_eq!(waiting(&format!("{CODEX_RUN}\x1b[K")), Some(Prompt::Permission));
    }
    #[test] fn hook_lines_from_before_this_launch_are_ignored() {
        let none = ScreenRead::default();
        let hook = Hook { t: 1_000_000 - 120, kind: "permission_prompt".into() };
        let mut o = obs(Some(200_000), none, None, Some(&hook));
        o.launched = Some(1_000_000 - 60);
        assert_eq!(classify(&o).0, State::Working, "a resumed process has not asked anything yet");
        o.launched = Some(1_000_000 - 120);
        assert_eq!(classify(&o).0, State::NeedsYou, "written by this launch");
        let done = Hook { t: 1_000_000 - 300, kind: "turn_complete".into() };
        let mut o = obs(Some(200_000), none, None, Some(&done));
        o.launched = Some(1_000_000 - 10);
        assert_eq!(classify(&o).0, State::Working);
    }
    #[test] fn terminal_text_is_returned_only_for_needs_you() {
        let l = lines(CLAUDE_BASH);
        let screen = read_screen(&l);
        assert_eq!(shown_line(State::NeedsYou, &l, &screen).as_deref(), Some("Do you want to proceed?"));
        for st in [State::Working, State::Idle, State::Stuck, State::Stopped, State::Refused] {
            assert_eq!(shown_line(st, &l, &screen), None, "{st:?}");
        }
        let ask = lines(CLAUDE_ASK);
        assert_eq!(shown_line(State::NeedsYou, &ask, &read_screen(&ask)).as_deref(), Some("Which branch should I use?"));
        // A hook said needs_you and no menu is on screen: fixed words, never the last line (which no pattern may catch).
        let out = vec!["hunter2-correct-horse".to_string()];
        assert_eq!(shown_line(State::NeedsYou, &out, &read_screen(&out)).as_deref(), Some(WAITING_TEXT));
        // A menu that was dismissed (erased) no longer counts as recognised either.
        let gone = lines(&format!("{CLAUDE_BASH}\x1b[2K"));
        assert!(read_screen(&gone).waiting().is_none());
        assert_eq!(shown_line(State::NeedsYou, &gone, &read_screen(&gone)).as_deref(), Some(WAITING_TEXT));
    }
    #[test] fn a_silent_spinner_line_is_not_busy() {
        // The turn ended in a footer mode without "? for shortcuts", so the spinner line is still the last marker.
        let spinner = read_screen(&lines("✻ Thinking… (esc to interrupt)\r\n╭────╮\r\n│ >  │\r\n╰────╯\r\n  ⏵⏵ bypass permissions on\r\n"));
        assert!(spinner.busy_last());
        let end = tail(Turn::EndOfTurn, 25 * 60);
        assert_eq!(classify(&obs(Some(25 * 60_000), spinner, Some(&end), None)).0, State::Idle);
        let turn_done = Hook { t: 1_000_000 - 25 * 60, kind: "turn_complete".into() };
        assert_eq!(classify(&obs(Some(25 * 60_000), spinner, None, Some(&turn_done))).0, State::Idle);
    }
    #[test] fn idle_stuck_and_tool_running() {
        let none = ScreenRead::default();
        let end = tail(Turn::EndOfTurn, 60);
        assert_eq!(classify(&obs(Some(60_000), none, Some(&end), None)).0, State::Idle);
        assert_eq!(classify(&obs(Some(1_000), none, Some(&end), None)).0, State::Working, "still printing");
        let replied = tail(Turn::Replied, 10);
        assert_eq!(classify(&obs(Some(10_000), none, Some(&replied), None)).0, State::Working, "a reply without a stop reason needs 30 s of quiet");
        let tool = tail(Turn::ToolRunning("Bash".into()), 25 * 60);
        let (st, reason, _) = classify(&obs(Some(60_000), none, Some(&tool), None));
        assert_eq!((st, reason.as_str()), (State::Working, "running Bash"));
        assert_eq!(classify(&obs(Some(21 * 60_000), none, Some(&tool), None)).0, State::Stuck);
        let growing = tail(Turn::ToolRunning("Bash".into()), 60);
        assert_eq!(classify(&obs(Some(21 * 60_000), none, Some(&growing), None)).0, State::Working, "the log still grows");
        let input_box = read_screen(&lines("  ? for shortcuts\r\n"));
        assert_eq!(classify(&obs(Some(45_000), input_box, None, None)).0, State::Idle);
        let idle_hook = Hook { t: 1_000_000 - 100, kind: "idle_prompt".into() };
        assert_eq!(classify(&obs(Some(200_000), none, None, Some(&idle_hook))).0, State::Idle);
    }
    #[test] fn stopped_and_refused() {
        let mut o = obs(None, ScreenRead::default(), None, None);
        o.running = false;
        for (status, want) in [("launch_failed", State::Refused), ("bootstrap_unknown", State::Refused), ("exited", State::Stopped), ("stopped", State::Stopped), ("interrupted", State::Stopped)] {
            o.status = status;
            assert_eq!(classify(&o).0, want, "{status}");
        }
        o.status = "exited"; o.exit_info = Some("exit 1");
        assert!(classify(&o).1.contains("exit 1"));
    }
    #[test] fn utc_times_parse() {
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc("2026-11-24T10:00:00Z"), Some(1_795_514_400));
        assert_eq!(parse_utc("nonsense"), None);
    }

    fn seen(id: &str, state: State) -> Seen { Seen { id: id.into(), label: id.into(), state, reason: String::new(), hint: None, shown: None } }
    #[test] fn since_is_read_with_no_lock_held_and_a_lost_race_never_moves_it_back() {
        let since: Mutex<Option<Since>> = Mutex::new(Some(HashMap::from([("a".to_string(), (State::Working, 50)), ("gone".to_string(), (State::Idle, 10))])));
        // A slower read starts from Working@50; while it observes (lock free), a newer read publishes Idle@200.
        let out = stamped(&since, &[()], |_| {
            assert!(since.try_lock().is_ok(), "the since lock is held while a session is observed");
            let newer = stamped(&since, &[()], |_| seen("a", State::Idle), 200);
            assert_eq!(newer[0].since, 200);
            seen("a", State::Working)
        }, 100);
        let map = since.lock().unwrap().clone().unwrap();
        assert_eq!(map.get("a"), Some(&(State::Idle, 200)), "the newer entry stays");
        assert_eq!(map.get("gone"), None, "a session that left the roster is forgotten");
        assert_eq!((out[0].state, out[0].since), (State::Working, 100), "the slower read reports its own state, not published");
        // Without a race the state is published and its start time is kept while the state holds.
        let out = stamped(&since, &[()], |_| seen("a", State::Idle), 300);
        assert_eq!(out[0].since, 200);
        let out = stamped(&since, &[()], |_| seen("a", State::Working), 400);
        assert_eq!(out[0].since, 400);
        assert_eq!(since.lock().unwrap().as_ref().unwrap().get("a"), Some(&(State::Working, 400)));
    }
    #[test] fn hook_files_are_read_with_no_lock_held_and_a_lost_race_never_moves_back() {
        use super::super::hooksignal::Signal;
        let sig = |t: i64| Signal { t, session: "s1".into(), cwd: String::new(), kind: "permission_prompt".into(), message: String::new() };
        let tail: Mutex<Option<HookTail>> = Mutex::new(None);
        let path = PathBuf::from("/nonexistent/claude-notify.jsonl");
        // The newer read: from 0 up to 200, one line at t=200.
        let newer = |_p: &Path, off: &mut u64| { assert!(tail.try_lock().is_ok(), "the hook lock is held during a read"); if *off < 200 { *off = 200; vec![sig(200)] } else { vec![] } };
        let mut first = true;
        let got = hook_lines_in(&tail, [Some(path.clone()), None], |_| 0, |_p: &Path, off: &mut u64| {
            assert!(tail.try_lock().is_ok(), "the hook lock is held during a read");
            if !std::mem::take(&mut first) { return vec![]; }
            // While this slower read is in the file, a newer one reads further and publishes.
            hook_lines_in(&tail, [Some(path.clone()), None], |_| 0, newer);
            *off = 100;
            vec![sig(100)]
        });
        let g = tail.lock().unwrap();
        let h = g.as_ref().unwrap();
        assert_eq!(h.claude, Some((path.clone(), 200)), "the offset never goes back");
        assert_eq!(h.last.get("s1").map(|x| x.t), Some(200), "the older line does not replace the newer one");
        assert_eq!(got.get("s1").map(|x| x.t), Some(200));
        drop(g);
        // A read that was not raced continues from the stored offset and publishes.
        let got = hook_lines_in(&tail, [Some(path.clone()), None], |_| 0, |_p: &Path, off: &mut u64| if *off == 200 { *off = 300; vec![sig(300)] } else { assert_eq!(*off, 300); vec![] });
        assert_eq!(got.get("s1").map(|x| x.t), Some(300));
        assert_eq!(tail.lock().unwrap().as_ref().unwrap().claude, Some((path, 300)));
    }
}
