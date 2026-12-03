//! Subagents a Claude Code session spawned, read from Claude Code's own files: `<claude>/projects/<slug>/<session>/subagents/`
//! holds `agent-<id>.meta.json` (type, description, depth, finished) and `agent-<id>.jsonl` (that subagent's transcript). This is an
//! observed on-disk format, not a documented one. Only the four named meta fields are read; of the transcript only its file time, and
//! for the newest few the numeric usage fields (the same reader as the Tasks card), and from its first 1 MiB only the time of the first
//! record and the model named by the first assistant record (cached per file: both never change once written). Of the meta file the
//! model field is read only to tell whether the subagent was given a model of its own; the parent session's transcript is read the
//! same way for its first reply's model, to tell whether a subagent without a model of its own runs on the main one. Prompts and
//! outputs are never read or shown. No hook is needed. Claude's folder (`CLAUDE_CONFIG_DIR` or `~/.claude`, which may be a symlink,
//! as dotfile managers make it) is the trusted anchor: it is opened following links and must be a folder owned by this user. Below it
//! the projects folder and every folder and file are opened relative to the descriptor before them without following a link; files
//! are read only when they are regular, this user's and singly linked. Sizes and counts are capped, descriptions are redacted, cut to 80 characters and path-like
//! words naming a denied folder are hidden.
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

const META_CAP: u64 = 64 * 1024;
const MAX_SESSIONS: usize = 32;
const MAX_PER_SESSION: usize = 200;
/// Directory entries looked at in one subagents folder (all of them are sorted by time before the newest 200 are kept).
const MAX_FILES_LOOKED_AT: usize = 20_000;
/// Project folders searched for a session's folder (every one up to this, not only the newest).
const MAX_PROJECT_DIRS: usize = 5000;
/// Finished subagents whose usage is summed per report (newest first); running ones never take a slot. Counted into the shared
/// transcript cache size.
pub const MAX_TOKEN_READS: usize = 8;
/// A subagent transcript bigger than this is not read for tokens here, so one refresh reads at most 8 x 8 MB.
const TOKEN_FILE_CAP: u64 = 8 * 1024 * 1024;
const RUNNING_SECS: i64 = 10 * 60;
/// Bytes read from the start of a subagent transcript to find its first record time and first assistant record's model.
const HEAD_CAP: u64 = 1024 * 1024;
/// Transcript heads read per report that are not cached yet (newest first); the rest are filled on later refreshes.
const MAX_HEAD_READS: usize = 64;
/// When a transcript's first record alone is longer than HEAD_CAP (a very long prompt), at most this many bytes are read to find its end.
const SKIP_CAP: u64 = 16 * 1024 * 1024;
/// Cached heads kept (the whole cache is dropped when it is full; it refills from the files).
const HEAD_CACHE_ENTRIES: usize = 8192;
pub const NOTE: &str = "Subagents come from Claude Code's own session folders, an observed on-disk format, not a documented one; it may change, and files that no longer match are counted as skipped. Only type, a shortened redacted description, depth, finished flag, whether a model was set, file time, the first record's time, the first reply's model name (also of the main session) and usage numbers are read.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Sub {
    pub id: String,
    pub kind: String,
    pub description: String,
    /// "running" (not finished and its transcript changed in the last 10 minutes), "finished" or "stale" (not finished, quiet longer).
    pub state: String,
    pub depth: u32,
    /// Seconds since the transcript (or, without one, the meta file) last changed.
    pub age: Option<i64>,
    pub tokens: Option<super::tasks::Tokens>,
    pub tokens_why: String,
    /// The model named by the first assistant record of its transcript (None until it has replied, or when it was not read yet).
    pub model: Option<String>,
    /// The model its spawn record asked for (meta `model`); None means it was given no model of its own and inherits the main one.
    pub requested_model: Option<String>,
    /// No model of its own, and its first reply's model is unknown or the same as the main session's first reply: it runs on the
    /// main model. False when its first reply came from another model (its type, for example Explore, chose one).
    pub inherits_main: bool,
    /// Seconds from its first transcript record to its last change (running: to now). None when the first record time is unknown.
    pub duration: Option<i64>,
}

#[derive(Debug, Default, Serialize)]
/// `truncated`: more than 200 subagents, the newest 200 are listed. `more_files`: the folder had more than 20,000 entries, only the
/// first 20,000 in folder order were looked at. `search_truncated`: Claude's projects folder has more than 5000 folders and this
/// session's folder was not among the first 5000 looked at. `found`: the session's folder was found. `main_model`: the model of the
/// session's own first reply (read only when it has subagents; None when not read or not replied yet).
pub struct SessionSubs { pub session: String, pub subs: Vec<Sub>, pub skipped: usize, pub truncated: bool, pub more_files: bool, pub search_truncated: bool, pub found: bool, pub main_model: Option<String> }

#[derive(Debug, Default, Serialize)]
/// `refused`: Claude's projects folder exists but is a symlink, or it or Claude's folder is not this user's, so nothing was read.
pub struct SubagentsReport { pub sessions: Vec<SessionSubs>, pub note: &'static str, pub refused: Option<&'static str> }
pub const REFUSED: &str = "Claude's projects folder is a symlink, or it or Claude's folder is not yours, so it is not read";

/// Only these fields are read; serde skips the rest.
#[derive(Deserialize)]
struct RawMeta {
    #[serde(rename = "agentType")] agent_type: Option<String>,
    description: Option<String>,
    #[serde(rename = "spawnDepth")] depth: Option<u32>,
    finished: Option<bool>,
    model: Option<serde_json::Value>,
}

/// A Claude session id as Claude Code writes it: a UUID.
pub fn session_id_ok(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() })
}
fn agent_id_ok(s: &str) -> bool { !s.is_empty() && s.len() <= 40 && s.bytes().all(|b| b.is_ascii_alphanumeric()) }

/// A model name as Claude Code writes it ("sonnet", "claude-opus-5-5", "claude-sonnet-4-5[1m]"); anything else is "other".
fn model_name(m: &str) -> String {
    if m.len() <= 60 && m.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'[' | b']' | b'@')) { m.to_string() } else { "other".into() }
}

fn kind_of(t: Option<String>, deny: &[String]) -> String {
    let t = t.unwrap_or_default();
    if t.is_empty() { return "subagent".into(); }
    if t.len() > 60 || !t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.')) { return "other".into(); }
    if agent_app_core::policy::denied_name(&t, deny) { return "[hidden]".into(); }
    agent_app_core::policy::redact(&t)
}

pub fn parse_meta(bytes: &[u8], id: &str, deny: &[String], transcript_age: Option<i64>, meta_age: Option<i64>) -> Option<Sub> {
    let m: RawMeta = serde_json::from_slice(bytes).ok()?;
    let finished = m.finished == Some(true);
    let age = transcript_age.or(meta_age);
    let state = if finished { "finished" } else if age.is_some_and(|a| a <= RUNNING_SECS) { "running" } else { "stale" };
    let description = super::tasks::label_of(&m.description.unwrap_or_default(), deny);
    // Only a non-empty string other than "inherit" (what fork subagents write) counts as a model of its own; its value is shown, shape-checked.
    let requested_model = m.model.as_ref().and_then(|v| v.as_str()).map(str::trim).filter(|v| !v.is_empty() && !v.eq_ignore_ascii_case("inherit")).map(model_name);
    Some(Sub { id: id.into(), kind: kind_of(m.agent_type, deny), description, state: state.into(), depth: m.depth.unwrap_or(1).min(99), age, tokens: None, tokens_why: String::new(), model: None, requested_model, inherits_main: false, duration: None })
}

/// What the start of a transcript says: the time of its first record and the model of its first assistant record.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Head { pub first_t: Option<i64>, pub model: Option<String>, final_: bool }

/// Only these fields of a transcript line are read; serde skips the rest (content included).
#[derive(Deserialize)]
struct HeadLine { #[serde(rename = "type")] kind: Option<String>, timestamp: Option<String>, message: Option<HeadMsg> }
#[derive(Deserialize)]
struct HeadMsg { model: Option<String> }

/// Scans the first bytes of a transcript. The result is final (never read again) once a model is found or, with `capped`, when the
/// read stopped at HEAD_CAP; otherwise the file is read again when its size changes.
pub fn parse_head(bytes: &[u8], capped: bool) -> Head {
    let mut h = Head::default();
    // The last line may still be being written: only lines ending in a newline count.
    let upto = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    for line in bytes[..upto].split(|b| *b == b'\n') {
        if line.iter().all(|b| b.is_ascii_whitespace()) { continue; }
        let Ok(l) = serde_json::from_slice::<HeadLine>(line) else { continue };
        if h.first_t.is_none() { h.first_t = l.timestamp.as_deref().and_then(super::tasks::parse_ts); }
        if l.kind.as_deref() == Some("assistant") {
            // "<synthetic>" marks a record Claude Code wrote itself (an error notice), not a model's reply.
            if let Some(m) = l.message.and_then(|m| m.model).filter(|m| !m.is_empty() && m != "<synthetic>") { h.model = Some(model_name(&m)); h.final_ = true; break; }
        }
    }
    if capped { h.final_ = true; }
    h
}

/// Descriptor-relative access below Claude's folder. Every step opens one name relative to the folder before it with
/// O_NOFOLLOW, so a symlink anywhere is refused and a folder renamed or swapped during a read cannot redirect a later open.
mod at {
    use std::ffi::{CStr, CString};
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    /// What `stat` reports of one name (a link is reported as itself, never followed).
    pub struct St { pub file: bool, pub len: u64, pub mtime: SystemTime, pub dev: u64, pub ino: u64 }

    fn name_c(name: &str) -> Option<CString> {
        if name.is_empty() || name == "." || name == ".." || name.contains('/') { return None; }
        CString::new(name).ok()
    }
    fn fstat(fd: &OwnedFd) -> Option<libc::stat> {
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: fd is open; st is written in full when fstat returns 0.
        (unsafe { libc::fstat(fd.as_raw_fd(), st.as_mut_ptr()) } == 0).then(|| unsafe { st.assume_init() })
    }
    fn kind(st: &libc::stat, k: libc::mode_t) -> bool { st.st_mode & libc::S_IFMT == k }
    fn mine(st: &libc::stat) -> bool { st.st_uid == unsafe { libc::geteuid() } }
    /// One name below `dir`, never through a symlink, never blocking, closed on exec.
    fn open(dir: &OwnedFd, name: &str, flags: libc::c_int) -> Option<OwnedFd> {
        let c = name_c(name)?;
        // SAFETY: dir is open and c is NUL-terminated; a non-negative result is a new descriptor we own.
        let fd = unsafe { libc::openat(dir.as_raw_fd(), c.as_ptr(), flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NOCTTY | libc::O_NONBLOCK) };
        (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) })
    }
    fn step(dir: &OwnedFd, name: &str, flags: libc::c_int) -> Option<(OwnedFd, libc::stat)> {
        let fd = open(dir, name, flags | libc::O_DIRECTORY)?;
        let st = fstat(&fd).filter(|st| kind(st, libc::S_IFDIR))?;
        Some((fd, st))
    }

    /// A folder one name below `dir`, not a symlink. `list`: opened for reading (needed by `names`), else a path-only handle.
    /// `owned`: refused unless this user owns it.
    pub fn dir(dir: &OwnedFd, name: &str, list: bool, owned: bool) -> Option<OwnedFd> {
        let (fd, st) = step(dir, name, if list { libc::O_RDONLY } else { libc::O_PATH })?;
        (!owned || mine(&st)).then_some(fd)
    }

    /// A file one name below `dir`, opened read-only. Refused unless it is a regular file owned by this user with a single link
    /// (a hard link could bring in a file from elsewhere); a FIFO or device is never read.
    pub fn file(dir: &OwnedFd, name: &str) -> Option<File> {
        let fd = open(dir, name, libc::O_RDONLY)?;
        let st = fstat(&fd)?;
        (kind(&st, libc::S_IFREG) && mine(&st) && st.st_nlink == 1).then(|| File::from(fd))
    }

    pub fn stat(dir: &OwnedFd, name: &str) -> Option<St> {
        let c = name_c(name)?;
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        // SAFETY: as in fstat; AT_SYMLINK_NOFOLLOW reports a link as itself.
        if unsafe { libc::fstatat(dir.as_raw_fd(), c.as_ptr(), st.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) } != 0 { return None; }
        let st = unsafe { st.assume_init() };
        let mtime = if st.st_mtime >= 0 { UNIX_EPOCH + Duration::new(st.st_mtime as u64, st.st_mtime_nsec.clamp(0, 999_999_999) as u32) } else { UNIX_EPOCH };
        Some(St { file: kind(&st, libc::S_IFREG), len: st.st_size.max(0) as u64, mtime, dev: st.st_dev as u64, ino: st.st_ino as u64 })
    }

    /// Up to `max` entry names of a folder opened by `dir(.., true, ..)` with their d_type, and whether there were more. Names that
    /// are not UTF-8 are skipped.
    pub fn names(dir: &OwnedFd, max: usize) -> Option<(Vec<(String, u8)>, bool)> {
        // SAFETY: the duplicate is handed to fdopendir, which owns it until closedir; entries are read before the next readdir.
        unsafe {
            let fd = libc::fcntl(dir.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0);
            if fd < 0 { return None; }
            let d = libc::fdopendir(fd);
            if d.is_null() { libc::close(fd); return None; }
            libc::rewinddir(d);
            let (mut out, mut more) = (Vec::new(), false);
            loop {
                let e = libc::readdir(d);
                if e.is_null() { break; }
                let Ok(n) = CStr::from_ptr((*e).d_name.as_ptr()).to_str() else { continue };
                if n == "." || n == ".." { continue; }
                if out.len() >= max { more = true; break; }
                out.push((n.to_string(), (*e).d_type));
            }
            libc::closedir(d);
            Some((out, more))
        }
    }

    /// The trusted anchor: `path` opened as a path-only handle, following symlinks (Claude's folder may be one), refused unless it
    /// is a folder owned by this user.
    pub fn anchor(path: &Path) -> Option<OwnedFd> {
        let a = CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: a is NUL-terminated; a non-negative result is a new descriptor we own.
        let fd = unsafe { libc::open(a.as_ptr(), libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC) };
        if fd < 0 { return None; }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let st = fstat(&fd)?;
        (kind(&st, libc::S_IFDIR) && mine(&st)).then_some(fd)
    }
}

/// Claude's projects folder, pinned: Claude's folder is the anchor (links followed, must be this user's folder), and `projects`
/// below it must be a real folder of this user's. A symlinked projects folder is refused, not followed.
fn pin_projects(root: &Path) -> Option<std::os::fd::OwnedFd> {
    at::dir(&at::anchor(root)?, "projects", true, true)
}

/// A subagent transcript: its folder (pinned), its name there, and its lexical path (a cache key only, never opened).
#[derive(Clone)]
struct Tp { dir: std::rc::Rc<std::os::fd::OwnedFd>, name: String, key: PathBuf }

type HeadKey = (PathBuf, u64, u64);
static HEADS: std::sync::Mutex<Option<std::collections::HashMap<HeadKey, (u64, Head)>>> = std::sync::Mutex::new(None);

/// The head of one transcript, from the cache when it is final or the file has not grown; otherwise opened below its pinned
/// folder (see `at::file`). `budget` counts reads that miss the cache; at zero, None is returned and nothing is read.
fn head_of(tp: &Tp, budget: &mut usize) -> Option<Head> {
    use std::os::unix::fs::MetadataExt;
    let m = at::stat(&tp.dir, &tp.name).filter(|m| m.file)?;
    let key: HeadKey = (tp.key.clone(), m.dev, m.ino);
    if let Ok(c) = HEADS.lock() { if let Some((len, h)) = c.as_ref().and_then(|c| c.get(&key)) { if h.final_ || *len == m.len { return Some(h.clone()); } } }
    if *budget == 0 { return None; }
    // A file that is refused (not regular, not this user's, linked twice) costs no slot, so it cannot starve the readable ones.
    let f = at::file(&tp.dir, &tp.name)?;
    *budget -= 1;
    let fm = f.metadata().ok()?;
    let key: HeadKey = (tp.key.clone(), fm.dev(), fm.ino());
    let mut buf = Vec::new();
    (&f).take(HEAD_CAP).read_to_end(&mut buf).ok()?;
    let h = if buf.len() as u64 >= HEAD_CAP && !buf.contains(&b'\n') {
        // The first record alone fills the cap (a very long prompt): scan from the end of that record instead. The start time then
        // comes from the second record.
        match skip_first_line(&f) {
            Skip::After(rest) => parse_head(&rest, rest.len() as u64 >= HEAD_CAP),
            Skip::Eof => Head::default(),
            Skip::Cap => Head { final_: true, ..Head::default() },
        }
    } else { parse_head(&buf, buf.len() as u64 >= HEAD_CAP) };
    if let Ok(mut c) = HEADS.lock() {
        let c = c.get_or_insert_with(Default::default);
        if c.len() >= HEAD_CACHE_ENTRIES { c.clear(); }
        c.insert(key, (fm.len(), h.clone()));
    }
    Some(h)
}

enum Skip { After(Vec<u8>), Eof, Cap }
/// Reads on from HEAD_CAP to the end of the first record (at most SKIP_CAP in all) and returns up to HEAD_CAP bytes after it.
/// `Eof`: the file ends first (the record is still being written; read again when it grows). `Cap`: no end within SKIP_CAP (final).
fn skip_first_line(mut f: &std::fs::File) -> Skip {
    let mut chunk = vec![0u8; 64 * 1024];
    let mut seen = HEAD_CAP;
    while seen < SKIP_CAP {
        let n = match f.read(&mut chunk) { Ok(0) | Err(_) => return Skip::Eof, Ok(n) => n };
        seen += n as u64;
        if let Some(i) = chunk[..n].iter().position(|b| *b == b'\n') {
            let mut rest = chunk[i + 1..n].to_vec();
            if f.take(HEAD_CAP.saturating_sub(rest.len() as u64)).read_to_end(&mut rest).is_err() { return Skip::Eof; }
            return Skip::After(rest);
        }
    }
    Skip::Cap
}

fn read_meta(dir: &std::os::fd::OwnedFd, name: &str) -> Option<Vec<u8>> {
    let f = at::file(dir, name)?;
    if f.metadata().ok()?.len() > META_CAP { return None; }
    let mut buf = Vec::new();
    f.take(META_CAP).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn age_of(t: std::time::SystemTime, now: std::time::SystemTime) -> i64 { now.duration_since(t).map(|d| d.as_secs() as i64).unwrap_or(0) }

/// This session's `<slug>/<session>` folder below the pinned projects folder (neither a symlink) with its project folder, searching
/// every project folder (up to 5000); the bool says the search stopped at that limit without finding it.
fn session_dir(projects: &std::os::fd::OwnedFd, session: &str) -> (Option<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)>, bool) {
    let Some((names, more)) = at::names(projects, MAX_PROJECT_DIRS) else { return (None, false) };
    for (name, ty) in names {
        if !super::tasks::dir_name_ok(&name) || !matches!(ty, libc::DT_DIR | libc::DT_UNKNOWN) { continue; }
        let Some(p) = at::dir(projects, &name, false, true) else { continue };
        if let Some(d) = at::dir(&p, session, false, true) { return (Some((p, d)), false); }
    }
    (None, more)
}

/// Subagents of one session, newest first. Returns their transcripts alongside so tokens can be filled for the newest few, and the
/// session's own transcript (`<slug>/<session>.jsonl`, next to its folder) for the main model.
fn scan_session(projects: Option<&std::os::fd::OwnedFd>, session: &str, deny: &[String], now: std::time::SystemTime) -> (SessionSubs, Vec<Option<Tp>>, Option<Tp>) {
    let mut out = SessionSubs { session: session.into(), ..Default::default() };
    let Some(projects) = projects else { return (out, vec![], None) };
    let (dir, cut) = session_dir(projects, session);
    out.search_truncated = cut;
    let Some((pdir, dir)) = dir else { return (out, vec![], None) };
    out.found = true;
    let main = Tp { dir: std::rc::Rc::new(pdir), name: format!("{session}.jsonl"), key: PathBuf::from(format!("{session}.jsonl")) };
    let Some(sd) = at::dir(&dir, "subagents", true, true) else { return (out, vec![], None) };
    let Some((names, more)) = at::names(&sd, MAX_FILES_LOOKED_AT) else { return (out, vec![], None) };
    out.more_files = more;
    let sd = std::rc::Rc::new(sd);
    let mut found: Vec<(std::time::SystemTime, String, String)> = Vec::new();
    for (name, _) in names {
        let Some(id) = name.strip_prefix("agent-").and_then(|r| r.strip_suffix(".meta.json")).filter(|i| agent_id_ok(i)) else { continue };
        let Some(m) = at::stat(&sd, &name) else { continue };
        if !m.file { out.skipped += 1; continue; }
        found.push((m.mtime, id.to_string(), name.clone()));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    if found.len() > MAX_PER_SESSION { out.truncated = true; found.truncate(MAX_PER_SESSION); }
    let mut paths = Vec::new();
    for (meta_t, id, meta_name) in found {
        let tname = format!("agent-{id}.jsonl");
        let tm = at::stat(&sd, &tname).filter(|m| m.file);
        match read_meta(&sd, &meta_name).and_then(|b| parse_meta(&b, &id, deny, tm.as_ref().map(|m| age_of(m.mtime, now)), Some(age_of(meta_t, now)))) {
            Some(s) => { out.subs.push(s); paths.push(tm.map(|_| Tp { dir: sd.clone(), key: PathBuf::from(session).join(&tname), name: tname })); }
            None => out.skipped += 1,
        }
    }
    // Running first, then newest.
    let mut idx: Vec<usize> = (0..out.subs.len()).collect();
    idx.sort_by_key(|&i| (out.subs[i].state != "running", out.subs[i].age.unwrap_or(i64::MAX)));
    let subs = idx.iter().map(|&i| out.subs[i].clone()).collect();
    let paths = idx.iter().map(|&i| paths[i].clone()).collect();
    out.subs = subs;
    let main = (!out.subs.is_empty()).then_some(main);
    (out, paths, main)
}

pub fn report(root: &Path, sessions: &[String], deny: &[String]) -> SubagentsReport {
    let mut rep = SubagentsReport { note: NOTE, ..Default::default() };
    let projects = pin_projects(root);
    if projects.is_none() && std::fs::symlink_metadata(root.join("projects")).is_ok() { rep.refused = Some(REFUSED); }
    let now = std::time::SystemTime::now();
    // Token slots go to finished or stale subagents only (newest first); running ones are counted once they finish.
    let mut all: Vec<(usize, usize, i64, Tp)> = Vec::new();
    let mut heads: Vec<Vec<Option<Tp>>> = Vec::new();
    let mut mains: Vec<Option<Tp>> = Vec::new();
    for s in sessions.iter().filter(|s| session_id_ok(s)).take(MAX_SESSIONS) {
        let (ss, paths, main) = scan_session(projects.as_ref(), s, deny, now);
        mains.push(main);
        let si = rep.sessions.len();
        for (i, p) in paths.iter().enumerate() { if let Some(p) = p { if ss.subs[i].state != "running" { all.push((si, i, ss.subs[i].age.unwrap_or(i64::MAX), p.clone())); } } }
        heads.push(paths);
        rep.sessions.push(ss);
    }
    // Model and start time from each transcript's head: cached ones always, new ones newest first up to MAX_HEAD_READS per report.
    let now_s = now.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let mut order: Vec<(i64, usize, usize, Tp)> = Vec::new();
    for (si, paths) in heads.into_iter().enumerate() { for (i, p) in paths.into_iter().enumerate() { if let Some(p) = p { order.push((rep.sessions[si].subs[i].age.unwrap_or(i64::MAX), si, i, p)); } } }
    order.sort_by_key(|o| o.0);
    let mut budget = MAX_HEAD_READS;
    for (_, si, i, p) in order {
        let Some(h) = head_of(&p, &mut budget) else { continue };
        let s = &mut rep.sessions[si].subs[i];
        s.model = h.model;
        s.duration = h.first_t.map(|t| { let end = if s.state == "running" { now_s } else { now_s - s.age.unwrap_or(0) }; (end - t).max(0) });
    }
    // The main session's first reply model (its own budget: one read per session at most), then which subagents run on it.
    let mut main_budget = MAX_SESSIONS;
    for (ss, main) in rep.sessions.iter_mut().zip(mains) {
        ss.main_model = main.and_then(|m| head_of(&m, &mut main_budget)).and_then(|h| h.model);
        for s in ss.subs.iter_mut() { s.inherits_main = s.requested_model.is_none() && (s.model.is_none() || s.model == ss.main_model); }
    }
    for ss in rep.sessions.iter_mut() { for s in ss.subs.iter_mut() { s.tokens_why = if s.state == "running" { "running; counted when it finishes".into() } else { "not counted: only the 8 newest finished subagents' usage is read".into() }; } }
    all.sort_by_key(|a| a.2);
    for (k, (si, i, _, p)) in all.into_iter().enumerate() {
        let sub = &mut rep.sessions[si].subs[i];
        if k >= MAX_TOKEN_READS { continue; }
        let Some(f) = at::file(&p.dir, &p.name) else { sub.tokens_why = "the transcript is not a plain file of yours, so it is not read".into(); continue };
        if f.metadata().map(|m| m.len() > TOKEN_FILE_CAP).unwrap_or(true) { sub.tokens_why = "its transcript is over 8 MB, so it is not counted here".into(); continue; }
        match super::tasks::load_cached_file(&p.key, f) {
            Err(why) => sub.tokens_why = why.into(),
            Ok(l) if l.tail_only => sub.tokens_why = "the transcript is over 32 MB, so its total is not known".into(),
            Ok(l) => { sub.tokens = Some(super::tasks::sum_all(&l)); sub.tokens_why.clear(); }
        }
    }
    for ss in rep.sessions.iter_mut() { for s in ss.subs.iter_mut() { if s.tokens.is_none() && s.tokens_why.is_empty() { s.tokens_why = "no usage numbers".into(); } } }
    rep
}

/// Subagents of the given Claude sessions (their session ids), running first, then newest. Read-only; never prompts or outputs.
#[tauri::command(async)]
pub fn subagents_report(window: tauri::WebviewWindow, sessions: Vec<String>) -> Result<SubagentsReport, String> {
    super::authorized(&window)?;
    if sessions.len() > 200 { return Err("Too many sessions".into()); }
    let root = super::claude_settings::root().ok_or("Home folder unknown")?;
    Ok(report(&root, &sessions, &agent_app_core::policy::builtin().deny))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn deny() -> Vec<String> { agent_app_core::policy::builtin().deny }
    const SID: &str = "0b0e5a5e-1c2d-4e5f-8a9b-0c1d2e3f4a5b";
    struct Home { _d: tempfile::TempDir, root: PathBuf, sub: PathBuf }
    fn home() -> Home {
        let d = tempfile::tempdir().unwrap(); let root = std::fs::canonicalize(d.path()).unwrap();
        let sub = root.join("projects").join("-srv-example-project").join(SID).join("subagents");
        std::fs::create_dir_all(&sub).unwrap();
        Home { _d: d, root, sub }
    }
    fn meta(h: &Home, id: &str, json: &str) { std::fs::write(h.sub.join(format!("agent-{id}.meta.json")), json).unwrap(); }
    fn tline(sid: &str, id: &str, i: u64, o: u64) -> String {
        format!(r#"{{"timestamp":"2026-11-20T10:00:00Z","sessionId":"{sid}","message":{{"id":"{id}","content":"never read","usage":{{"input_tokens":{i},"output_tokens":{o},"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}}}}"#)
    }
    fn set_old(p: &Path) { let t = std::time::SystemTime::now() - std::time::Duration::from_secs(3600); std::fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap(); }

    #[test] fn reads_type_description_depth_state_and_tokens_without_content() {
        let h = home();
        meta(&h, "a1", r#"{"agentType":"general-purpose","description":"Review the parser\nsecond line never shown","spawnDepth":1,"finished":true,"prompt":"never read"}"#);
        std::fs::write(h.sub.join("agent-a1.jsonl"), [tline(SID, "m1", 10, 5), tline(SID, "m2", 1, 2)].join("\n") + "\n").unwrap();
        meta(&h, "b2", r#"{"agentType":"Explore","description":"Find callers","spawnDepth":2,"finished":false}"#);
        std::fs::write(h.sub.join("agent-b2.jsonl"), tline(SID, "m3", 7, 7) + "\n").unwrap();
        let r = report(&h.root, &[SID.to_string()], &deny());
        let s = &r.sessions[0].subs;
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].id.as_str(), s[0].kind.as_str(), s[0].state.as_str(), s[0].depth), ("b2", "Explore", "running", 2), "running first");
        assert_eq!(s[0].tokens, None); assert!(s[0].tokens_why.contains("running"));
        assert_eq!((s[1].description.as_str(), s[1].state.as_str()), ("Review the parser", "finished"));
        assert_eq!(s[1].tokens.map(|t| (t.input, t.output)), Some((11, 7)));
        let js = serde_json::to_string(&r).unwrap();
        assert!(!js.contains("never read") && !js.contains("second line") && !js.contains("example-project"), "{js}");
    }
    #[test] fn a_quiet_unfinished_subagent_is_stale() {
        let h = home();
        meta(&h, "c3", r#"{"agentType":"Plan","description":"x","finished":false}"#);
        let j = h.sub.join("agent-c3.jsonl"); std::fs::write(&j, "\n").unwrap(); set_old(&j);
        assert_eq!(report(&h.root, &[SID.to_string()], &deny()).sessions[0].subs[0].state, "stale");
    }
    #[test] fn descriptions_are_redacted_and_denied_paths_hidden() {
        let h = home();
        let tok = format!("sk-ant-{}", "a1b2c3d4e5".repeat(4));
        meta(&h, "d4", &format!(r#"{{"agentType":"general-purpose","description":"use {tok} and read /srv/u/.ssh/id_ed25519","finished":true}}"#));
        let d = &report(&h.root, &[SID.to_string()], &deny()).sessions[0].subs[0].description;
        assert!(!d.contains(&tok) && !d.contains(".ssh") && d.contains("[hidden]"), "{d}");
        assert!(d.chars().count() <= 80);
    }
    #[test] fn odd_types_are_not_passed_through() {
        assert_eq!(kind_of(Some("a b<script>".into()), &deny()), "other");
        assert_eq!(kind_of(None, &deny()), "subagent");
        assert_eq!(kind_of(Some(".ssh".into()), &deny()), "[hidden]");
    }
    #[test] fn symlinks_bad_names_big_and_malformed_files_are_refused() {
        let h = home();
        let outside = h.root.join("outside.json"); std::fs::write(&outside, r#"{"agentType":"x","description":"leak","finished":true}"#).unwrap();
        std::os::unix::fs::symlink(&outside, h.sub.join("agent-e5.meta.json")).unwrap();
        meta(&h, "f6", &format!(r#"{{"description":"{}"}}"#, "y".repeat(70_000)));
        meta(&h, "g7", "not json");
        meta(&h, "bad.id", r#"{"finished":true}"#);
        let r = report(&h.root, &[SID.to_string()], &deny());
        assert!(r.sessions[0].subs.is_empty());
        assert_eq!(r.sessions[0].skipped, 3);
        assert!(!serde_json::to_string(&r).unwrap().contains("leak"));
    }
    #[test] fn a_symlinked_session_or_subagents_folder_is_not_followed() {
        let h = home();
        let other = tempfile::tempdir().unwrap();
        let osub = other.path().join("subagents"); std::fs::create_dir(&osub).unwrap();
        std::fs::write(osub.join("agent-h8.meta.json"), r#"{"finished":true}"#).unwrap();
        let sid2 = "1b0e5a5e-1c2d-4e5f-8a9b-0c1d2e3f4a5b";
        std::os::unix::fs::symlink(other.path(), h.root.join("projects").join("-srv-example-project").join(sid2)).unwrap();
        assert!(report(&h.root, &[sid2.to_string()], &deny()).sessions[0].subs.is_empty());
        let sid3 = "2b0e5a5e-1c2d-4e5f-8a9b-0c1d2e3f4a5b";
        let d3 = h.root.join("projects").join("-srv-example-project").join(sid3); std::fs::create_dir(&d3).unwrap();
        std::os::unix::fs::symlink(&osub, d3.join("subagents")).unwrap();
        assert!(report(&h.root, &[sid3.to_string()], &deny()).sessions[0].subs.is_empty());
    }
    #[test] fn caps_and_session_id_checks() {
        let h = home();
        for i in 0..(MAX_PER_SESSION + 5) { meta(&h, &format!("x{i}"), r#"{"finished":true}"#); }
        let r = report(&h.root, &[SID.to_string(), "../etc".into(), "not-a-uuid".into()], &deny());
        assert_eq!(r.sessions.len(), 1, "ids that are not UUIDs are ignored");
        assert_eq!(r.sessions[0].subs.len(), MAX_PER_SESSION); assert!(r.sessions[0].truncated);
        let many: Vec<String> = (0..40).map(|i| format!("{:08x}-1c2d-4e5f-8a9b-0c1d2e3f4a5b", i)).collect();
        assert_eq!(report(&h.root, &many, &deny()).sessions.len(), MAX_SESSIONS);
        assert!(session_id_ok(SID) && !session_id_ok("0b0e5a5e_1c2d-4e5f-8a9b-0c1d2e3f4a5b"));
    }
    #[test] fn the_newest_are_kept_by_time_not_folder_order() {
        let h = home();
        for i in 0..(MAX_PER_SESSION + 20) {
            meta(&h, &format!("y{i}"), r#"{"finished":true}"#);
            let p = h.sub.join(format!("agent-y{i}.meta.json"));
            // y0 is the newest; later names are older, so folder order and time order differ.
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(10 + i as u64)).unwrap();
        }
        let r = report(&h.root, &[SID.to_string()], &deny());
        let ids: Vec<&str> = r.sessions[0].subs.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids.len(), MAX_PER_SESSION); assert!(ids.contains(&"y0") && !ids.contains(&format!("y{}", MAX_PER_SESSION + 19).as_str()));
        assert!(r.sessions[0].truncated && !r.sessions[0].more_files && r.sessions[0].found);
    }
    #[test] fn a_session_in_an_older_project_folder_is_still_found() {
        let h = home();
        for i in 0..320 { std::fs::create_dir(h.root.join("projects").join(format!("-srv-p{i}"))).unwrap(); }
        meta(&h, "z1", r#"{"finished":true}"#);
        let old = h.root.join("projects").join("-srv-example-project");
        std::fs::File::open(&old).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(86400 * 30)).unwrap();
        let r = report(&h.root, &[SID.to_string()], &deny());
        assert_eq!(r.sessions[0].subs.len(), 1); assert!(r.sessions[0].found && !r.sessions[0].search_truncated);
    }
    #[test] fn running_subagents_take_no_token_slot_and_big_transcripts_are_not_read() {
        let h = home();
        for i in 0..(MAX_TOKEN_READS + 3) { meta(&h, &format!("r{i}"), r#"{"finished":false}"#); std::fs::write(h.sub.join(format!("agent-r{i}.jsonl")), tline(SID, &format!("r{i}"), 1, 1) + "\n").unwrap(); }
        meta(&h, "f1", r#"{"finished":true}"#); let f1 = h.sub.join("agent-f1.jsonl"); std::fs::write(&f1, tline(SID, "f1", 4, 6) + "\n").unwrap(); set_old(&f1);
        meta(&h, "big", r#"{"finished":true}"#); let big = h.sub.join("agent-big.jsonl");
        std::fs::File::create(&big).unwrap().set_len(TOKEN_FILE_CAP + 1).unwrap(); set_old(&big);
        let r = report(&h.root, &[SID.to_string()], &deny());
        let by = |id: &str| r.sessions[0].subs.iter().find(|s| s.id == id).unwrap().clone();
        assert_eq!(by("f1").tokens.map(|t| (t.input, t.output)), Some((4, 6)), "a finished one still gets a slot behind many running ones");
        assert!(by("big").tokens.is_none() && by("big").tokens_why.contains("8 MB"));
        assert!(by("r0").tokens.is_none() && by("r0").tokens_why.contains("running"));
    }
    fn aline(t: &str, kind: &str, model: Option<&str>) -> String {
        let m = model.map(|m| format!(r#","model":"{m}""#)).unwrap_or_default();
        format!(r#"{{"type":"{kind}","timestamp":"{t}","message":{{"role":"x","content":"never read"{m}}}}}"#)
    }
    #[test] fn model_comes_from_the_first_assistant_record_and_a_missing_or_inherit_meta_model_means_inherited() {
        let h = home();
        meta(&h, "m1", r#"{"agentType":"general-purpose","description":"own model","finished":true,"model":"sonnet"}"#);
        let lines = [aline("2026-11-20T10:00:00Z", "user", None), r#"{"type":"attachment","content":"never read"}"#.to_string(), aline("2026-11-20T10:00:05Z", "assistant", Some("claude-sonnet-5-5")), aline("2026-11-20T10:01:00Z", "assistant", Some("claude-opus-5-5"))];
        let j = h.sub.join("agent-m1.jsonl"); std::fs::write(&j, lines.join("\n") + "\n").unwrap(); set_old(&j);
        meta(&h, "m2", r#"{"agentType":"Explore","description":"no model","finished":false,"model":null}"#);
        std::fs::write(h.sub.join("agent-m2.jsonl"), [aline("2026-11-20T10:00:00Z", "user", None), aline("2026-11-20T10:00:01Z", "assistant", Some("claude-opus-5-5"))].join("\n") + "\n").unwrap();
        meta(&h, "m3", r#"{"agentType":"Plan","description":"odd","finished":true,"model":"a b<script>"}"#);
        meta(&h, "m4", r#"{"agentType":"general-purpose","description":"fork","finished":true,"model":"Inherit","isFork":true}"#);
        let r = report(&h.root, &[SID.to_string()], &deny());
        let by = |id: &str| r.sessions[0].subs.iter().find(|s| s.id == id).unwrap().clone();
        let m1 = by("m1");
        assert_eq!((m1.model.as_deref(), m1.requested_model.as_deref()), (Some("claude-sonnet-5-5"), Some("sonnet")), "the first assistant record wins");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let start = super::super::tasks::parse_ts("2026-11-20T10:00:00Z").unwrap();
        assert!(m1.duration.is_some_and(|d| (d - (now - 3600 - start)).abs() <= 5), "finished: first record to last change {:?}", m1.duration);
        let m2 = by("m2");
        assert_eq!((m2.model.as_deref(), m2.requested_model.as_deref(), m2.state.as_str()), (Some("claude-opus-5-5"), None, "running"), "null model is no model of its own");
        assert!(m2.duration.is_some_and(|d| (d - (now - start)).abs() <= 5), "running: first record to now");
        let m3 = by("m3");
        assert_eq!((m3.model, m3.requested_model.as_deref(), m3.duration), (None, Some("other"), None), "no transcript: nothing read; odd names are not passed through");
        assert_eq!(by("m4").requested_model, None, "a fork's \"inherit\" is no model of its own");
        assert!(!serde_json::to_string(&r).unwrap().contains("never read"));
    }
    #[test] fn head_parsing_stops_at_the_first_model_and_ignores_an_unfinished_last_line() {
        let a = aline("2026-11-20T10:00:00Z", "assistant", Some("claude-haiku-5-5"));
        let h = parse_head(a.as_bytes(), false);
        assert_eq!((h.model, h.final_), (None, false), "a line without its newline may still be being written");
        let h = parse_head(format!("{a}\n").as_bytes(), false);
        assert_eq!((h.model.as_deref(), h.first_t.is_some(), h.final_), (Some("claude-haiku-5-5"), true, true));
        let h = parse_head(format!("{}\nnot json\n", aline("2026-11-20T10:00:00Z", "user", None)).as_bytes(), false);
        assert_eq!((h.model, h.final_), (None, false), "no reply yet: read again when the file grows");
        assert!(parse_head(b"", true).final_, "a read that stopped at the cap is final");
        assert_eq!(model_name(&"x".repeat(61)), "other");
    }
    #[test] fn head_reads_are_cached_and_capped_per_report() {
        let h = home();
        for i in 0..(MAX_HEAD_READS + 6) {
            meta(&h, &format!("h{i}"), r#"{"finished":true}"#);
            let j = h.sub.join(format!("agent-h{i}.jsonl"));
            std::fs::write(&j, aline("2026-11-20T10:00:00Z", "assistant", Some("claude-sonnet-5-5")) + "\n").unwrap();
            std::fs::File::options().write(true).open(&j).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(100 + i as u64)).unwrap();
        }
        let r = report(&h.root, &[SID.to_string()], &deny());
        let with = r.sessions[0].subs.iter().filter(|s| s.model.is_some()).count();
        assert_eq!(with, MAX_HEAD_READS, "only so many new heads are read per report");
        assert!(r.sessions[0].subs.iter().find(|s| s.id == "h0").unwrap().model.is_some(), "the newest are read first");
        let r2 = report(&h.root, &[SID.to_string()], &deny());
        assert!(r2.sessions[0].subs.iter().all(|s| s.model.is_some()), "cached heads cost nothing, so the rest are filled on the next refresh");
    }
    fn sub_in(projects: &Path, sid: &str) -> PathBuf {
        let sub = projects.join("-srv-example-project").join(sid).join("subagents"); std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("agent-k1.meta.json"), r#"{"agentType":"Explore","description":"elsewhere","finished":true}"#).unwrap();
        std::fs::write(sub.join("agent-k1.jsonl"), aline("2026-11-20T10:00:00Z", "assistant", Some("claude-sonnet-5-5")) + "\n").unwrap();
        sub
    }
    #[test] fn a_symlinked_projects_folder_is_refused_not_followed() {
        let d = tempfile::tempdir().unwrap(); let base = std::fs::canonicalize(d.path()).unwrap();
        let elsewhere = base.join("elsewhere"); sub_in(&elsewhere, SID);
        let root = base.join("claude"); std::fs::create_dir(&root).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join("projects")).unwrap();
        let r = report(&root, &[SID.to_string()], &deny());
        assert!(r.sessions[0].subs.is_empty() && !r.sessions[0].found, "the session folder behind the link is not looked at");
        assert_eq!(r.refused, Some(REFUSED));
        assert!(!serde_json::to_string(&r).unwrap().contains("elsewhere"));
        // The same tree through a real folder is read, and a missing projects folder is not called refused.
        let missing = report(&base.join("missing"), &[SID.to_string()], &deny());
        assert_eq!((missing.refused, missing.sessions[0].found), (None, false));
        std::fs::rename(&elsewhere, base.join("claude2")).unwrap(); std::fs::create_dir(base.join("c")).unwrap(); std::fs::rename(base.join("claude2"), base.join("c").join("projects")).unwrap();
        let ok = report(&base.join("c"), &[SID.to_string()], &deny());
        assert_eq!((ok.refused, ok.sessions[0].subs.len()), (None, 1));
    }
    #[test] fn a_symlinked_claude_folder_is_the_anchor_but_a_link_below_it_is_refused() {
        let d = tempfile::tempdir().unwrap(); let home = std::fs::canonicalize(d.path()).unwrap().join("home");
        let real = home.join("dotfiles").join("claude"); sub_in(&real.join("projects"), SID);
        // ~/.claude -> dotfiles/claude, as dotfile managers make it: followed, it is Claude's folder.
        let root = home.join(".claude"); std::os::unix::fs::symlink(&real, &root).unwrap();
        let r = report(&root, &[SID.to_string()], &deny());
        assert_eq!((r.refused, r.sessions[0].subs.len()), (None, 1), "a symlinked Claude folder is read");
        // A folder above Claude's folder may be a link too (a symlinked home or mount).
        let hl = home.parent().unwrap().join("homelink"); std::os::unix::fs::symlink(&home, &hl).unwrap();
        let r = report(&hl.join(".claude"), &[SID.to_string()], &deny());
        assert_eq!((r.refused, r.sessions[0].subs.len()), (None, 1), "links above the anchor are followed");
        // Below the anchor, a symlinked project folder is not followed.
        let sid2 = "4b0e5a5e-1c2d-4e5f-8a9b-0c1d2e3f4a5b";
        let other = home.join("other"); sub_in(&other, sid2);
        std::os::unix::fs::symlink(other.join("-srv-example-project"), real.join("projects").join("-srv-linked-project")).unwrap();
        let r = report(&root, &[sid2.to_string()], &deny());
        assert!(r.sessions[0].subs.is_empty() && !r.sessions[0].found, "a symlinked project folder below the anchor is refused");
        // A Claude folder that is a file (or a link to one) is no anchor; nothing is read and nothing is called refused.
        let file = home.join("not-a-folder"); std::fs::write(&file, "x").unwrap();
        assert!(at::anchor(&file).is_none());
        let r = report(&file, &[SID.to_string()], &deny());
        assert_eq!((r.refused, r.sessions[0].found), (None, false));
    }
    /// The main session's own transcript, `<slug>/<session>.jsonl` next to its folder.
    fn main_transcript(h: &Home, model: &str) {
        let p = h.root.join("projects").join("-srv-example-project").join(format!("{SID}.jsonl"));
        std::fs::write(p, [aline("2026-11-20T09:00:00Z", "user", None), aline("2026-11-20T09:00:01Z", "assistant", Some("<synthetic>")), aline("2026-11-20T09:00:02Z", "assistant", Some(model))].join("\n") + "\n").unwrap();
    }
    #[test] fn inherits_main_only_when_the_first_reply_is_unknown_or_the_main_sessions_model() {
        let h = home();
        main_transcript(&h, "claude-opus-5-5");
        let sub = |id: &str, meta_json: &str, model: Option<&str>| {
            meta(&h, id, meta_json);
            if let Some(m) = model { std::fs::write(h.sub.join(format!("agent-{id}.jsonl")), aline("2026-11-20T10:00:00Z", "assistant", Some(m)) + "\n").unwrap(); }
        };
        sub("i1", r#"{"agentType":"general-purpose","finished":true}"#, Some("claude-opus-5-5"));
        sub("i2", r#"{"agentType":"Explore","finished":true,"model":null}"#, Some("claude-haiku-4-5"));
        sub("i3", r#"{"agentType":"general-purpose","finished":true}"#, None);
        sub("i4", r#"{"agentType":"general-purpose","finished":true,"model":"opus"}"#, Some("claude-opus-5-5"));
        let r = report(&h.root, &[SID.to_string()], &deny());
        assert_eq!(r.sessions[0].main_model.as_deref(), Some("claude-opus-5-5"), "the main session's first real reply (a synthetic record is skipped)");
        let by = |id: &str| r.sessions[0].subs.iter().find(|s| s.id == id).unwrap().clone();
        assert!(by("i1").inherits_main, "no model of its own and the main model");
        assert!(!by("i2").inherits_main, "its type chose another model (Explore on Haiku): not flagged");
        assert!(by("i3").inherits_main, "no reply read yet: unknown, flagged");
        assert!(!by("i4").inherits_main, "a model of its own is never flagged");
        // Without the main session's transcript the main model is unknown; only an unknown first reply is flagged then.
        let h2 = home(); meta(&h2, "j1", r#"{"finished":true}"#);
        std::fs::write(h2.sub.join("agent-j1.jsonl"), aline("2026-11-20T10:00:00Z", "assistant", Some("claude-haiku-4-5")) + "\n").unwrap();
        let r = report(&h2.root, &[SID.to_string()], &deny());
        assert_eq!((r.sessions[0].main_model.clone(), r.sessions[0].subs[0].inherits_main), (None, false));
    }
    #[test] fn refused_transcripts_cost_no_head_read() {
        let h = home();
        let shared = h.root.join("shared.jsonl"); std::fs::write(&shared, aline("2026-11-20T10:00:00Z", "assistant", Some("claude-leaked-model")) + "\n").unwrap();
        for i in 0..(MAX_HEAD_READS + 2) {
            meta(&h, &format!("n{i}"), r#"{"finished":true}"#);
            let j = h.sub.join(format!("agent-n{i}.jsonl")); std::fs::hard_link(&shared, &j).unwrap();
        }
        // All the links share one file time; make it newer than the readable one so the refused files come first.
        std::fs::File::options().write(true).open(&shared).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(100)).unwrap();
        meta(&h, "ok", r#"{"finished":true}"#);
        let j = h.sub.join("agent-ok.jsonl"); std::fs::write(&j, aline("2026-11-20T10:00:00Z", "assistant", Some("claude-sonnet-5-5")) + "\n").unwrap(); set_old(&j);
        let r = report(&h.root, &[SID.to_string()], &deny());
        let ok = r.sessions[0].subs.iter().find(|s| s.id == "ok").unwrap();
        assert_eq!(ok.model.as_deref(), Some("claude-sonnet-5-5"), "the readable head is read in the first report");
        assert!(!serde_json::to_string(&r).unwrap().contains("leaked"));
    }
    #[test] fn a_first_record_over_the_head_cap_is_skipped_not_final() {
        let h = home();
        meta(&h, "p1", r#"{"finished":true}"#);
        let long = format!(r#"{{"type":"user","timestamp":"2026-11-20T10:00:00Z","message":{{"content":"{}"}}}}"#, "z".repeat(HEAD_CAP as usize + 300_000));
        let j = h.sub.join("agent-p1.jsonl");
        std::fs::write(&j, [long.clone(), aline("2026-11-20T10:00:07Z", "assistant", Some("claude-sonnet-5-5"))].join("\n") + "\n").unwrap(); set_old(&j);
        let s = report(&h.root, &[SID.to_string()], &deny()).sessions[0].subs[0].clone();
        assert_eq!(s.model.as_deref(), Some("claude-sonnet-5-5"), "the model after a record over 1 MiB is found");
        assert!(s.duration.is_some(), "the start time comes from the second record");
        // A first record still being written (no newline yet) is not final: it is read again once it ends.
        meta(&h, "p2", r#"{"finished":true}"#);
        let j2 = h.sub.join("agent-p2.jsonl"); std::fs::write(&j2, &long).unwrap(); set_old(&j2);
        let s2 = || report(&h.root, &[SID.to_string()], &deny()).sessions[0].subs.iter().find(|s| s.id == "p2").unwrap().clone();
        assert_eq!(s2().model, None);
        std::fs::write(&j2, [long, aline("2026-11-20T10:00:07Z", "assistant", Some("claude-haiku-4-5"))].join("\n") + "\n").unwrap(); set_old(&j2);
        assert_eq!(s2().model.as_deref(), Some("claude-haiku-4-5"));
    }
    #[test] fn a_fifo_is_never_read_even_when_opened_by_name() {
        let h = home();
        let fifo = std::ffi::CString::new(h.sub.join("agent-q2.jsonl").as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let sd = at::dir(&at::anchor(&h.root).unwrap(), "projects", false, true).and_then(|p| at::dir(&p, "-srv-example-project", false, true)).and_then(|p| at::dir(&p, SID, false, true)).and_then(|p| at::dir(&p, "subagents", false, true)).unwrap();
        // O_NONBLOCK makes the open return at once with no writer; the type check then refuses it.
        let t = std::time::Instant::now();
        assert!(at::file(&sd, "agent-q2.jsonl").is_none());
        assert!(t.elapsed() < std::time::Duration::from_secs(2));
    }
    #[test] fn a_symlinked_or_hard_linked_subagent_transcript_is_not_read() {
        let h = home();
        let other = tempfile::tempdir().unwrap();
        let outside = other.path().join("t.jsonl");
        std::fs::write(&outside, [aline("2026-11-20T10:00:00Z", "assistant", Some("claude-leaked-model")), tline(SID, "o1", 50, 50)].join("\n") + "\n").unwrap();
        meta(&h, "s1", r#"{"agentType":"Explore","description":"linked","finished":true}"#);
        let j = h.sub.join("agent-s1.jsonl"); std::os::unix::fs::symlink(&outside, &j).unwrap();
        meta(&h, "s2", r#"{"agentType":"Explore","description":"hard","finished":true}"#);
        let hard = h.root.join("hard.jsonl"); std::fs::copy(&outside, &hard).unwrap(); std::fs::hard_link(&hard, h.sub.join("agent-s2.jsonl")).unwrap();
        set_old(&hard);
        let r = report(&h.root, &[SID.to_string()], &deny());
        let by = |id: &str| r.sessions[0].subs.iter().find(|s| s.id == id).unwrap().clone();
        let (s1, s2) = (by("s1"), by("s2"));
        assert_eq!((s1.model, s1.tokens, s1.duration), (None, None, None), "a symlinked transcript is not opened");
        assert_eq!((s2.model, s2.tokens), (None, None), "a transcript with a second link is not read");
        assert!(!serde_json::to_string(&r).unwrap().contains("leaked"));
        // A meta file that is a FIFO is skipped, never opened for a blocking read.
        let fifo = std::ffi::CString::new(h.sub.join("agent-q1.meta.json").as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        assert_eq!(report(&h.root, &[SID.to_string()], &deny()).sessions[0].skipped, 1);
    }
    #[test] fn an_unknown_session_gives_an_empty_list() {
        let h = home();
        let r = report(&h.root, &["3b0e5a5e-1c2d-4e5f-8a9b-0c1d2e3f4a5b".to_string()], &deny());
        assert!(r.sessions[0].subs.is_empty() && r.sessions[0].skipped == 0);
    }
}
