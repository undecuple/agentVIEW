//! Read-only overview data per registered session: process state, terminal byte counters, idle time and, for
//! Claude Code, the NAME of the latest tool it used (never prompts, arguments or output). Nothing here starts,
//! writes to or signals a process, and any problem with the provider's log simply leaves the action empty.
//!
//! Lock relief: [`SessionManager::probes`] runs under the session manager lock and only copies what it needs (one exit
//! check, one roster query, one query for the bound Codex log paths when a Codex session runs, handles to the terminal
//! buffers, the log location). Terminal tails and provider logs are read afterwards from the [`Probe`], outside that
//! lock, so a terminal read never waits behind them.
use super::transcript_tail::{TailCache, TailSummary, TranscriptRef};
use super::{codex, Provider, Result, Ring, SessionInfo, SessionManager, UsageRoots};
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Activity {
    pub id: String,
    pub display_name: String,
    pub label: String,
    pub project: String,
    /// Full project folder (the same value `live_snapshot` shows), so signals can be matched exactly.
    pub project_dir: String,
    /// The provider's own conversation id (what Claude Code calls `session_id`).
    pub native_id: Option<String>,
    pub provider: Provider,
    pub status: String,
    pub running: bool,
    /// Bytes the terminal has produced / received since this launch (monotonic counters; the UI derives rates).
    pub output_total: u64,
    pub input_total: u64,
    pub idle_ms: Option<u64>,
    pub action: Option<String>,
    pub action_at: Option<String>,
    pub exit_info: Option<String>,
    pub exit_at: Option<String>,
}

/// Latest tool name in the tail of a Claude Code session log. Names are limited to a short safe alphabet.
#[cfg(test)]
pub(crate) fn latest_tool(tail: &str) -> Option<(String, Option<String>)> { super::transcript_tail::latest_tool(tail) }

/// What was copied under the manager lock for one session. Reading through it never takes that lock.
pub struct Probe {
    pub info: SessionInfo,
    pub running: bool,
    pub input_total: u64,
    /// When this launch started (unix seconds), while it runs in this app run.
    pub started_at: Option<i64>,
    ring: Option<Arc<Mutex<Ring>>>,
    transcript: Option<TranscriptRef>,
}

impl Probe {
    /// Terminal bytes produced so far and milliseconds since the last output (locks only this session's buffer).
    pub fn output(&self) -> (u64, Option<u64>) {
        self.ring.as_ref().and_then(|r| r.lock().ok().map(|r| (r.start + r.bytes.len() as u64, r.last_output.map(|t| t.elapsed().as_millis() as u64)))).unwrap_or((0, None))
    }
    /// The last `max` bytes of this launch's terminal output (empty when it never ran in this app run).
    pub fn pty_tail(&self, max: usize) -> Vec<u8> {
        let Some(ring) = &self.ring else { return Vec::new() };
        let Ok(ring) = ring.lock() else { return Vec::new() };
        let skip = ring.bytes.len().saturating_sub(max);
        ring.bytes.iter().skip(skip).copied().collect()
    }
    /// Like [`Probe::pty_tail`], plus where in the returned bytes the output after the last terminal input begins
    /// (0 when no input was written to this launch or it was written before the returned bytes).
    pub fn pty_tail_marked(&self, max: usize) -> (Vec<u8>, usize) {
        let Some(ring) = &self.ring else { return (Vec::new(), 0) };
        let Ok(ring) = ring.lock() else { return (Vec::new(), 0) };
        let skip = ring.bytes.len().saturating_sub(max);
        let first = ring.start + skip as u64;
        let mark = ring.input_mark.map_or(0, |m| m.saturating_sub(first) as usize).min(ring.bytes.len() - skip);
        (ring.bytes.iter().skip(skip).copied().collect(), mark)
    }
    /// The provider log summary, read from the byte offset where the last look stopped.
    pub fn transcript(&self, cache: &mut TailCache) -> Option<TailSummary> {
        cache.read(&self.info.id, self.transcript.as_ref()?)
    }
    pub fn activity(&self, cache: &mut TailCache) -> Activity {
        let (output_total, idle_ms) = self.output();
        let s = &self.info;
        let (action, action_at) = if s.provider == Provider::Claude && self.running {
            self.transcript(cache).and_then(|t| t.latest_tool).unzip()
        } else { (None, None) };
        Activity {
            project: std::path::Path::new(&s.project_dir).file_name().and_then(|n| n.to_str()).unwrap_or("").chars().filter(|c| !c.is_control()).take(60).collect(),
            project_dir: s.project_dir.clone(), native_id: s.provider_session_id.clone(),
            id: s.id.clone(), display_name: s.display_name.clone(), label: s.label.clone(), provider: s.provider, status: s.status.clone(), running: self.running,
            output_total, input_total: self.input_total, idle_ms, action, action_at: action_at.flatten(), exit_info: s.exit_info.clone(), exit_at: s.exit_at.clone(),
        }
    }
}

/// Activity for a whole roster, outside the manager lock. The cache drops sessions that are gone.
pub fn activities(probes: &[Probe], cache: &mut TailCache) -> Vec<Activity> {
    cache.retain(&probes.iter().map(|p| p.info.id.as_str()).collect::<Vec<_>>());
    probes.iter().map(|p| p.activity(cache)).collect()
}

impl SessionManager {
    /// Under the manager lock: notice exited processes once, read the roster once (plus the bound Codex
    /// paths in one query when a Codex session runs), and copy handles. No file is read here.
    pub fn probes(&mut self, roots: &UsageRoots) -> Result<Vec<Probe>> {
        let roster = self.list()?;
        let is_live = |s: &SessionInfo| self.running.get(&s.id).is_some_and(|r| r.child.is_some());
        let codex_paths = if roster.iter().any(|s| s.provider == Provider::Codex && is_live(s)) { self.codex_paths() } else { HashMap::new() };
        let mut out = Vec::with_capacity(roster.len());
        for s in roster {
            let run = self.running.get(&s.id);
            let running = run.is_some_and(|r| r.child.is_some());
            let transcript = if running { transcript_ref(&s, roots, codex_paths.get(&s.id).map(String::as_str)) } else { None };
            let started_at = run.filter(|r| r.child.is_some()).and_then(|r| r.started.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
            out.push(Probe { running, input_total: run.map_or(0, |r| r.input_bytes), started_at, ring: run.map(|r| Arc::clone(&r.ring)), transcript, info: s });
        }
        Ok(out)
    }
    /// Roster plus activity in one call (tests and callers that already hold the lock briefly). Prefer `probes`.
    pub fn activity(&mut self, roots: &UsageRoots) -> Result<Vec<Activity>> {
        let probes = self.probes(roots)?;
        Ok(activities(&probes, &mut TailCache::default()))
    }
    /// Every bound Codex rollout path, in one query (only when a Codex session runs). A missing table reads as none.
    fn codex_paths(&self) -> HashMap<String, String> {
        let Ok(mut st) = self.connection.prepare("SELECT app_session_id,path FROM usage_sources") else { return HashMap::new() };
        st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map(|rows| rows.flatten().collect()).unwrap_or_default()
    }
}

/// Where the provider log is expected. Claude's is derived from the folder and id; Codex's was bound at bootstrap and
/// comes from the roster-wide `codex_paths` query. No IO: the root is checked (canonical, no symlinks) when the log is
/// read, outside the lock.
fn transcript_ref(s: &SessionInfo, roots: &UsageRoots, codex_path: Option<&str>) -> Option<TranscriptRef> {
    let (root, relative) = locate(s, roots, codex_path, false).ok()?;
    Some(TranscriptRef { provider: s.provider, root, relative })
}

/// The provider log of a session, without touching the file system. Codex needs the path bound when its identity was created.
/// `check_root` also resolves the root on disk (usage refresh); the tail reader does that itself, off the lock.
pub(crate) fn locate(session: &SessionInfo, roots: &UsageRoots, codex_path: Option<&str>, check_root: bool) -> std::result::Result<(PathBuf, PathBuf), &'static str> {
    if !session.attempted { return Err("not_started"); }
    let native = session.provider_session_id.as_deref().ok_or("not_started")?;
    codex::validate_uuid(native).map_err(|_| "identity_mismatch")?;
    let root = match session.provider { Provider::Claude => &roots.claude, Provider::Codex => &roots.codex }.as_ref().ok_or("missing")?;
    if !root.is_absolute() || (check_root && std::fs::canonicalize(root).map_err(|_| "missing")? != *root) { return Err("unsupported"); }
    let relative = match session.provider {
        Provider::Claude => {
            if std::env::var_os("CLAUDE_CODE_PROJECT_DIR_NAME").is_some() { return Err("unsupported"); }
            let slug: String = session.project_dir.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
            if slug.len() > 200 { return Err("unsupported"); }
            PathBuf::from("projects").join(slug).join(format!("{native}.jsonl"))
        }
        Provider::Codex => {
            let path = PathBuf::from(codex_path.ok_or("source_not_bound")?);
            let relative = path.strip_prefix(root).map_err(|_| "identity_mismatch")?.to_path_buf();
            let parts: Vec<_> = relative.components().collect();
            if parts.len() != 5 || parts.iter().any(|c| !matches!(c, std::path::Component::Normal(_)))
                || !relative.starts_with("sessions") || !path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("rollout-") && n.ends_with(&format!("-{native}.jsonl"))) {
                return Err("identity_mismatch");
            }
            let date = format!("{}-{}-{}", parts[1].as_os_str().to_string_lossy(), parts[2].as_os_str().to_string_lossy(), parts[3].as_os_str().to_string_lossy());
            chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d").map_err(|_| "identity_mismatch")?;
            relative
        }
    };
    Ok((root.clone(), relative))
}
