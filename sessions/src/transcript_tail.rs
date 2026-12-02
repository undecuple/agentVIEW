//! Byte-offset tail of each session's provider log, read OUTSIDE the session manager lock. The first look reads at most
//! the last 256 KiB; later looks read only the bytes appended since (complete lines only). The cache starts over when
//! the file is replaced (other device or inode) or shrinks. Only a summary is kept: the latest tool NAME, whether the
//! turn looks finished or a tool is running, and the file's size and modification time. No prompt, argument or reply
//! text is kept or returned.
use super::{sys, Provider};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

pub(crate) const TAIL_BYTES: u64 = 256 * 1024;

/// What the end of the log says about the current turn. `Unknown` when nothing decisive was seen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "tool", rename_all = "snake_case")]
pub enum Turn {
    #[default]
    Unknown,
    /// A prompt or a tool result was the last record: the model is answering.
    Working,
    /// The last record asked for a tool (name only).
    ToolRunning(String),
    /// The model's last record was text without a stop reason; the turn has probably ended but it is not certain.
    Replied,
    /// The provider marked the end of the turn (or an interruption).
    EndOfTurn,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TailSummary {
    /// Latest tool name and its record time (Claude Code only).
    pub latest_tool: Option<(String, Option<String>)>,
    pub turn: Turn,
    /// File size and modification time (unix seconds) at the last look.
    pub size: u64,
    pub modified: i64,
}

#[derive(Clone)]
pub struct TranscriptRef { pub(crate) provider: Provider, pub(crate) root: PathBuf, pub(crate) relative: PathBuf }

#[derive(Clone)]
struct Entry { dev: u64, ino: u64, offset: u64, aligned: bool, root: PathBuf, relative: PathBuf, summary: TailSummary }
impl Entry {
    /// What a reader started from: the file it looked at and where it stopped.
    fn key(&self) -> (u64, u64, u64, &PathBuf, &PathBuf) { (self.dev, self.ino, self.offset, &self.root, &self.relative) }
}

/// One per app, shared by the activity list, the state list and the notifier. Its lock is held only to copy an entry
/// and to publish one, never during file IO, so a slow log mount delays only the reader of that log.
/// Keyed by app session id.
#[derive(Default)]
pub struct TailCache { entries: Mutex<HashMap<String, Entry>> }

impl TailCache {
    fn entries(&self) -> MutexGuard<'_, HashMap<String, Entry>> { self.entries.lock().unwrap_or_else(|e| e.into_inner()) }
    /// Forget sessions that are gone.
    pub fn retain(&self, ids: &[&str]) { self.entries().retain(|id, _| ids.contains(&id.as_str())); }
    #[cfg(test)]
    pub(crate) fn offset(&self, id: &str) -> Option<u64> { self.entries().get(id).map(|e| e.offset) }

    /// Reads what was appended since the last look and returns the updated summary. None when the log is missing,
    /// not a private regular file, or unreadable; the cached entry is then dropped. The file is read with the lock
    /// released; see [`TailCache::publish`] for what happens when another reader got there first.
    pub fn read(&self, id: &str, at: &TranscriptRef) -> Option<TailSummary> {
        let before = self.entries().get(id).cloned();
        let got = scan(before.clone(), at);
        self.publish(id, before.as_ref(), got)
    }
    /// Stores a finished read only when the cached entry is still the one the read started from (same file identity
    /// and offset, or still none). Otherwise another reader has moved on meanwhile: this caller still gets its own
    /// summary, but the cache keeps the newer entry and its offset never goes back.
    fn publish(&self, id: &str, before: Option<&Entry>, got: Option<Entry>) -> Option<TailSummary> {
        let mut map = self.entries();
        let unchanged = map.get(id).map(Entry::key) == before.map(Entry::key);
        let summary = got.as_ref().map(|e| e.summary.clone());
        if unchanged {
            match got { Some(e) => { map.insert(id.to_string(), e); } None => { map.remove(id); } }
        }
        summary
    }
}

/// The file IO of one read, on a private copy of the cached entry (no lock held). None when the log is missing, not a
/// private regular file, or unreadable.
fn scan(prev: Option<Entry>, at: &TranscriptRef) -> Option<Entry> {
    if !at.root.is_absolute() || std::fs::canonicalize(&at.root).ok()? != at.root { return None; }
    let mut file = sys::usage_file(&at.root, &at.relative).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.uid() != sys::uid() || meta.mode() & 0o022 != 0 || meta.nlink() != 1 { return None; }
    let len = meta.len();
    let mut entry = match prev {
        Some(e) if e.dev == meta.dev() && e.ino == meta.ino() && e.root == at.root && e.relative == at.relative && len >= e.offset => e,
        _ => Entry { dev: meta.dev(), ino: meta.ino(), offset: len.saturating_sub(TAIL_BYTES), aligned: len <= TAIL_BYTES, root: at.root.clone(), relative: at.relative.clone(),
            summary: TailSummary::default() },
    };
    let (mut from, mut aligned) = (entry.offset, entry.aligned);
    // More than the cap was appended since the last look: jump to the last 256 KiB (the old turn state no longer applies).
    if len - from > TAIL_BYTES { from = len - TAIL_BYTES; aligned = false; entry.summary.turn = Turn::Unknown; }
    if from < len {
        file.seek(SeekFrom::Start(from)).ok()?;
        let mut bytes = Vec::with_capacity((len - from) as usize);
        (&mut file).take(len - from).read_to_end(&mut bytes).ok()?;
        // A read that starts mid-record drops everything up to the first line break.
        let mut start = 0;
        if !aligned {
            match bytes.iter().position(|b| *b == b'\n') { Some(p) => { start = p + 1; aligned = true; } None => start = bytes.len() }
        }
        let body = &bytes[start..];
        match body.iter().rposition(|b| *b == b'\n') {
            Some(last) => {
                for line in String::from_utf8_lossy(&body[..last]).lines() { apply(&mut entry.summary, at.provider, line); }
                from += (start + last + 1) as u64;
            }
            // Only a partial line so far: wait for the rest, unless it is longer than the cap (then step over it).
            None if body.len() as u64 >= TAIL_BYTES => { from += bytes.len() as u64; aligned = false; }
            None => from += start as u64,
        }
    }
    entry.offset = from;
    entry.aligned = aligned;
    entry.summary.size = len;
    entry.summary.modified = meta.mtime();
    Some(entry)
}

fn safe_name(name: &str) -> bool { !name.is_empty() && name.len() <= 48 && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':' | '.')) }
fn safe_time(v: &Value) -> Option<String> {
    v.get("timestamp").and_then(|v| v.as_str()).filter(|s| s.len() <= 40 && s.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | ':' | 'T' | 'Z' | '.' | '+'))).map(String::from)
}

/// Folds one log record into the summary. Unknown or malformed records change nothing.
pub(crate) fn apply(summary: &mut TailSummary, provider: Provider, line: &str) {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return };
    let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
    match provider {
        Provider::Claude => {
            // Subagent records belong to a running Task tool, not to the main turn.
            if v.get("isSidechain").and_then(|b| b.as_bool()) == Some(true) { return; }
            let content = v.pointer("/message/content");
            match kind {
                "assistant" => {
                    let items = content.and_then(|c| c.as_array());
                    let tool = items.and_then(|items| items.iter().rev().find_map(|i| {
                        (i.get("type").and_then(|t| t.as_str()) == Some("tool_use")).then(|| i.get("name").and_then(|n| n.as_str())).flatten().filter(|n| safe_name(n))
                    }));
                    if let Some(name) = tool {
                        summary.latest_tool = Some((name.to_string(), safe_time(&v)));
                        summary.turn = Turn::ToolRunning(name.to_string());
                        return;
                    }
                    match v.pointer("/message/stop_reason").and_then(|s| s.as_str()) {
                        Some("end_turn") | Some("stop_sequence") => summary.turn = Turn::EndOfTurn,
                        Some("tool_use") => (),
                        _ => {
                            let text = items.is_some_and(|items| items.iter().any(|i| i.get("type").and_then(|t| t.as_str()) == Some("text")));
                            if text { summary.turn = Turn::Replied; }
                        }
                    }
                }
                "user" => {
                    if v.get("isMeta").and_then(|b| b.as_bool()) == Some(true) { return; }
                    let first_text = match content {
                        Some(Value::String(s)) => Some(s.as_str()),
                        Some(Value::Array(items)) => {
                            if items.iter().any(|i| i.get("type").and_then(|t| t.as_str()) == Some("tool_result")) { summary.turn = Turn::Working; return; }
                            items.iter().find_map(|i| i.get("text").and_then(|t| t.as_str()))
                        }
                        _ => None,
                    };
                    let Some(text) = first_text else { return };
                    let text = text.trim_start();
                    if text.starts_with("[Request interrupted by user") { summary.turn = Turn::EndOfTurn; }
                    // Local slash-command echoes and their output do not start a model turn.
                    else if text.starts_with("<local-command-") || text.starts_with("<command-name>") || text.starts_with("Caveat:") {}
                    else { summary.turn = Turn::Working; }
                }
                _ => {}
            }
        }
        Provider::Codex => {
            let payload = v.get("payload");
            let ptype = payload.and_then(|p| p.get("type")).and_then(|t| t.as_str()).unwrap_or("");
            match (kind, ptype) {
                ("event_msg", "task_started") | ("event_msg", "user_message") => summary.turn = Turn::Working,
                ("event_msg", "task_complete") | ("event_msg", "turn_aborted") => summary.turn = Turn::EndOfTurn,
                ("response_item", "function_call") | ("response_item", "custom_tool_call") | ("response_item", "local_shell_call") => {
                    let name = payload.and_then(|p| p.get("name")).and_then(|n| n.as_str()).filter(|n| safe_name(n)).unwrap_or("tool");
                    summary.turn = Turn::ToolRunning(name.to_string());
                }
                ("response_item", "function_call_output") | ("response_item", "custom_tool_call_output") => summary.turn = Turn::Working,
                _ => {}
            }
        }
    }
}

/// Latest tool name in a log tail (kept for callers that have text in hand).
#[cfg(test)]
pub(crate) fn latest_tool(tail: &str) -> Option<(String, Option<String>)> {
    let mut s = TailSummary::default();
    for line in tail.lines() { apply(&mut s, Provider::Claude, line); }
    s.latest_tool
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn setup() -> (tempfile::TempDir, TranscriptRef, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(d.path()).unwrap();
        std::fs::create_dir_all(root.join("projects/p")).unwrap();
        let at = TranscriptRef { provider: Provider::Claude, root: root.clone(), relative: PathBuf::from("projects/p/s.jsonl") };
        let file = root.join("projects/p/s.jsonl");
        (d, at, file)
    }
    fn append(path: &std::path::Path, text: &str) { std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap().write_all(text.as_bytes()).unwrap(); }
    const TOOL: &str = "{\"type\":\"assistant\",\"timestamp\":\"2026-11-24T10:00:00Z\",\"message\":{\"stop_reason\":\"tool_use\",\"content\":[{\"type\":\"tool_use\",\"name\":\"Bash\",\"input\":{\"command\":\"secret\"}}]}}\n";
    const RESULT: &str = "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"content\":\"private output\"}]}}\n";
    const END: &str = "{\"type\":\"assistant\",\"message\":{\"stop_reason\":\"end_turn\",\"content\":[{\"type\":\"text\",\"text\":\"done\"}]}}\n";

    #[test] fn reads_only_appended_lines_and_follows_the_turn() {
        let (_d, at, file) = setup();
        let cache = TailCache::default();
        assert!(cache.read("a", &at).is_none(), "a missing log is no summary");
        append(&file, TOOL);
        let s = cache.read("a", &at).unwrap();
        assert_eq!(s.turn, Turn::ToolRunning("Bash".into()));
        assert_eq!(s.latest_tool, Some(("Bash".into(), Some("2026-11-24T10:00:00Z".into()))));
        assert_eq!(cache.offset("a"), Some(TOOL.len() as u64));
        // Half a record is not read until its line ends.
        append(&file, &RESULT[..20]);
        assert_eq!(cache.read("a", &at).unwrap().turn, Turn::ToolRunning("Bash".into()));
        assert_eq!(cache.offset("a"), Some(TOOL.len() as u64));
        append(&file, &RESULT[20..]);
        assert_eq!(cache.read("a", &at).unwrap().turn, Turn::Working);
        append(&file, END);
        let s = cache.read("a", &at).unwrap();
        assert_eq!(s.turn, Turn::EndOfTurn);
        assert_eq!(s.latest_tool.as_ref().unwrap().0, "Bash", "the tool name survives later records");
        assert_eq!(cache.offset("a"), Some((TOOL.len() + RESULT.len() + END.len()) as u64));
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("secret") && !json.contains("private") && !json.contains("done"), "no content leaves the reader: {json}");
    }
    #[test] fn a_read_that_lost_a_race_never_moves_the_cache_back() {
        let (_d, at, file) = setup();
        append(&file, TOOL);
        let cache = TailCache::default();
        cache.read("a", &at).unwrap();
        // Two readers copy the same entry; the slow one scanned before RESULT was appended and publishes last.
        let start = cache.entries().get("a").cloned();
        let slow = scan(start.clone(), &at);
        append(&file, RESULT);
        let fast = scan(start.clone(), &at);
        assert_eq!(cache.publish("a", start.as_ref(), fast).unwrap().turn, Turn::Working);
        let newer = Some((TOOL.len() + RESULT.len()) as u64);
        assert_eq!(cache.offset("a"), newer);
        // The slow reader still gets its own answer, but the cache keeps the newer entry.
        assert_eq!(cache.publish("a", start.as_ref(), slow).unwrap().turn, Turn::ToolRunning("Bash".into()));
        assert_eq!(cache.offset("a"), newer);
        // A slow read that failed does not drop the newer entry either.
        assert!(cache.publish("a", start.as_ref(), None).is_none());
        assert_eq!(cache.offset("a"), newer);
        // With no race, a read publishes as before.
        append(&file, END);
        assert_eq!(cache.read("a", &at).unwrap().turn, Turn::EndOfTurn);
        assert_eq!(cache.offset("a"), Some((TOOL.len() + RESULT.len() + END.len()) as u64));
    }
    #[test] fn starts_over_when_the_file_shrinks_or_is_replaced() {
        let (_d, at, file) = setup();
        let cache = TailCache::default();
        append(&file, &format!("{TOOL}{RESULT}"));
        assert_eq!(cache.read("a", &at).unwrap().turn, Turn::Working);
        // Truncated and rewritten shorter: read again from the start.
        std::fs::write(&file, END).unwrap();
        assert_eq!(cache.read("a", &at).unwrap().turn, Turn::EndOfTurn);
        assert_eq!(cache.offset("a"), Some(END.len() as u64));
        // Replaced by a new file (new inode) that is longer than the old offset: still read from the start.
        let tmp = file.with_extension("new");
        std::fs::write(&tmp, format!("{END}{END}{TOOL}")).unwrap();
        std::fs::rename(&tmp, &file).unwrap();
        let s = cache.read("a", &at).unwrap();
        assert_eq!(s.turn, Turn::ToolRunning("Bash".into()));
        assert_eq!(cache.offset("a"), Some((2 * END.len() + TOOL.len()) as u64));
        // A symlinked log is refused and forgotten.
        std::fs::remove_file(&file).unwrap();
        let elsewhere = at.root.join("elsewhere.jsonl");
        std::fs::write(&elsewhere, END).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        assert!(cache.read("a", &at).is_none());
        assert_eq!(cache.offset("a"), None);
    }
    #[test] fn a_large_log_is_read_from_its_last_256_kib_only() {
        let (_d, at, file) = setup();
        let filler = format!("{{\"type\":\"progress\",\"x\":\"{}\"}}\n", "y".repeat(1000));
        append(&file, &format!("{TOOL}{}", filler.repeat(300)));
        let cache = TailCache::default();
        let s = cache.read("a", &at).unwrap();
        assert_eq!(s.turn, Turn::Unknown, "the tool record is older than the window");
        assert_eq!(s.size, (TOOL.len() + filler.len() * 300) as u64);
        // More than the window appended at once: jump, skip the partial first line, keep going.
        append(&file, &format!("{}{END}", filler.repeat(300)));
        assert_eq!(cache.read("a", &at).unwrap().turn, Turn::EndOfTurn);
        assert_eq!(cache.offset("a"), std::fs::metadata(&file).ok().map(|m| m.len()));
    }
    #[test] fn claude_records_map_to_turn_states() {
        let mut s = TailSummary::default();
        let apply_c = |s: &mut TailSummary, l: &str| apply(s, Provider::Claude, l);
        apply_c(&mut s, r#"{"type":"user","message":{"content":"please do it"}}"#); assert_eq!(s.turn, Turn::Working);
        apply_c(&mut s, r#"{"type":"assistant","message":{"stop_reason":null,"content":[{"type":"text","text":"ok"}]}}"#); assert_eq!(s.turn, Turn::Replied);
        apply_c(&mut s, r#"{"type":"assistant","isSidechain":true,"message":{"content":[{"type":"tool_use","name":"Grep"}]}}"#); assert_eq!(s.turn, Turn::Replied, "subagent records are ignored");
        apply_c(&mut s, r#"{"type":"user","message":{"content":[{"type":"text","text":"[Request interrupted by user]"}]}}"#); assert_eq!(s.turn, Turn::EndOfTurn);
        apply_c(&mut s, r#"{"type":"user","isMeta":true,"message":{"content":"Caveat: local"}}"#); assert_eq!(s.turn, Turn::EndOfTurn);
        apply_c(&mut s, r#"{"type":"user","message":{"content":"<local-command-stdout>x</local-command-stdout>"}}"#); assert_eq!(s.turn, Turn::EndOfTurn);
        apply_c(&mut s, r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"rm -rf /"}]}}"#); assert_eq!(s.turn, Turn::EndOfTurn, "unsafe tool names are ignored");
        apply_c(&mut s, "not json"); assert_eq!(s.turn, Turn::EndOfTurn);
    }
    #[test] fn codex_records_map_to_turn_states() {
        let mut s = TailSummary::default();
        let apply_x = |s: &mut TailSummary, l: &str| apply(s, Provider::Codex, l);
        apply_x(&mut s, r#"{"type":"event_msg","payload":{"type":"task_started"}}"#); assert_eq!(s.turn, Turn::Working);
        apply_x(&mut s, r#"{"type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{}"}}"#); assert_eq!(s.turn, Turn::ToolRunning("shell".into()));
        apply_x(&mut s, r#"{"type":"response_item","payload":{"type":"function_call_output","output":"x"}}"#); assert_eq!(s.turn, Turn::Working);
        apply_x(&mut s, r#"{"type":"event_msg","payload":{"type":"task_complete"}}"#); assert_eq!(s.turn, Turn::EndOfTurn);
        assert!(s.latest_tool.is_none(), "Codex tool names are not reported as Claude actions");
    }
}
