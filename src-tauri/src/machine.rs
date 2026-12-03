//! The Board's machine line: load average against the CPU count, memory in use, free space on the folders the person
//! chose in Settings › Machine, the number of entries in one lock folder they chose, and the plan usage reading the app
//! already has (limits.rs). Read-only and cheap: /proc/loadavg, /proc/meminfo, one fstatvfs per folder and one directory
//! listing (names only, capped). Configured paths must be absolute, canonical and free of symlinks; a symlinked path is
//! refused, never followed. Nothing is written, nothing is deleted, no file content is read.
//!
//! A folder on a mount that stopped answering can block a filesystem call in the kernel for as long as the mount is down.
//! Every folder is therefore read on its own probe thread and waited for at most PROBE_DEADLINE; a folder that does not
//! answer in time reads as n/a. At most one probe per folder is outstanding, and at most MAX_PROBES probe threads exist at
//! once, counting ones still stuck on such a mount, so a stalled mount can never pile up threads.
use serde::Serialize;
use std::os::unix::io::AsRawFd;
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

pub const MAX_DISKS: usize = 8;
pub const MAX_LOCKS: usize = 200;
const MAX_NAME: usize = 64;
/// How long one read or save check waits for a folder.
pub const PROBE_DEADLINE: Duration = Duration::from_secs(2);
/// Probe threads alive at once, including ones a stalled mount still holds: one per folder the settings can name.
pub const MAX_PROBES: usize = MAX_DISKS + 1;
const LATE: &str = "did not answer within 2 s";

#[derive(Serialize, Debug, PartialEq)]
pub struct Load { pub one: f64, pub five: f64, pub fifteen: f64, pub cpus: u32 }
#[derive(Serialize, Debug, PartialEq)]
pub struct Memory { pub total: u64, pub used: u64 }
#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct Disk { pub path: String, pub free: Option<u64>, pub total: Option<u64>, pub problem: Option<String> }
/// `names` is filled only for a folder this account owns and nobody else can write to (checked on the open descriptor),
/// minus names that match a deny rule, each redacted and shortened. Otherwise `names_note` says why only the count is shown.
#[derive(Serialize, Debug, PartialEq, Clone)]
pub struct Locks { pub path: String, pub count: usize, pub more: bool, pub names: Vec<String>, pub names_note: Option<String>, pub problem: Option<String> }
#[derive(Serialize)]
pub struct MachineStatus {
    /// The settings revision the folders were read for; the page drops a reading older than the settings it shows.
    revision: u64,
    load: Option<Load>, memory: Option<Memory>, disks: Vec<Disk>, locks: Option<Locks>,
    /// The plan usage reading as Claude Code last reported it (None when it was never set up), and its age in seconds.
    limits: Option<super::limits::Limits>, limits_seen: bool, limits_age_s: Option<i64>,
}

pub fn parse_loadavg(s: &str) -> Option<(f64, f64, f64)> {
    let mut it = s.split_whitespace().map(|v| v.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0));
    Some((it.next()??, it.next()??, it.next()??))
}
/// Used = MemTotal - MemAvailable (what the kernel says could not be handed out without swapping).
pub fn parse_meminfo(s: &str) -> Option<Memory> {
    let field = |name: &str| s.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(':')?.split_whitespace().next()?.parse::<u64>().ok());
    let (total, avail) = (field("MemTotal")?.checked_mul(1024)?, field("MemAvailable")?.checked_mul(1024)?);
    (total > 0).then(|| Memory { total, used: total.saturating_sub(avail) })
}
fn cpus() -> u32 {
    let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
    if n > 0 { n.min(4096) as u32 } else { std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(1) }
}

/// Opens a configured folder without following a symlink anywhere in it. The path is walked from "/" one part at a
/// time, each part opened relative to the folder before it with O_NOFOLLOW | O_DIRECTORY, so a symlink at any depth is
/// refused at the moment it is opened (not checked first and opened later), and the returned descriptor is the folder
/// that walk reached. Empty, "." and ".." parts are refused: the path must be absolute and canonical.
pub fn open_dir(path: &str) -> Result<std::fs::File, String> {
    use std::os::unix::io::FromRawFd;
    let Some(rest) = path.strip_prefix('/') else { return Err("not an absolute path".into()) };
    let open = |at: libc::c_int, name: &std::ffi::CStr, last: bool| -> Result<std::fs::File, String> {
        let mode = if last { libc::O_RDONLY } else { libc::O_PATH };
        let fd = unsafe { libc::openat(at, name.as_ptr(), mode | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC) };
        if fd >= 0 { return Ok(unsafe { std::fs::File::from_raw_fd(fd) }); }
        let errno = std::io::Error::last_os_error().raw_os_error();
        // O_NOFOLLOW | O_DIRECTORY on a symlink fails with ELOOP or ENOTDIR; lstat tells a link from a plain file.
        let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
        let link = unsafe { libc::fstatat(at, name.as_ptr(), st.as_mut_ptr(), libc::AT_SYMLINK_NOFOLLOW) } == 0
            && unsafe { st.assume_init() }.st_mode & libc::S_IFMT == libc::S_IFLNK;
        Err(match errno {
            _ if link && last => "is a symlink (refused)",
            _ if link => "goes through a symlink (refused)",
            Some(libc::ENOENT) => "not found",
            Some(libc::ENOTDIR) => if last { "not a folder" } else { "not found" },
            _ => "cannot be opened",
        }.into())
    };
    let root = std::ffi::CString::new("/").unwrap();
    if rest.is_empty() { return open(libc::AT_FDCWD, &root, true); }
    let mut dir = open(libc::AT_FDCWD, &root, false)?;
    let parts: Vec<&str> = rest.split('/').collect();
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() || *part == "." || *part == ".." { return Err("not a canonical path (refused)".into()); }
        let name = std::ffi::CString::new(*part).map_err(|_| "not found".to_string())?;
        dir = open(dir.as_raw_fd(), &name, i + 1 == parts.len())?;
    }
    Ok(dir)
}

fn no_disk(path: &str, problem: &str) -> Disk { Disk { path: path.into(), free: None, total: None, problem: Some(problem.into()) } }
fn no_locks(path: &str, problem: &str) -> Locks { Locks { path: path.into(), count: 0, more: false, names: vec![], names_note: None, problem: Some(problem.into()) } }

pub fn disk(path: &str) -> Disk {
    let f = match open_dir(path) { Ok(f) => f, Err(e) => return no_disk(path, &e) };
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::fstatvfs(f.as_raw_fd(), st.as_mut_ptr()) } != 0 { return no_disk(path, "free space unavailable"); }
    let st = unsafe { st.assume_init() };
    let unit = st.f_frsize as u64;
    Disk { path: path.into(), free: Some((st.f_bavail as u64).saturating_mul(unit)), total: Some((st.f_blocks as u64).saturating_mul(unit)), problem: None }
}

fn short(name: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() { '?' } else { c }).collect();
    if clean.chars().count() <= MAX_NAME { clean } else { clean.chars().take(MAX_NAME - 1).chain(['…']).collect() }
}
/// Whether the open folder may show its entry names: it belongs to this account and neither its group nor others can
/// write to it. Checked with fstat on the descriptor that is then listed, not on the path.
fn own_private_dir(dir: &std::fs::File) -> bool {
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    if unsafe { libc::fstat(dir.as_raw_fd(), st.as_mut_ptr()) } != 0 { return false; }
    let st = unsafe { st.assume_init() };
    st.st_uid == agent_app_core::sys::euid() && st.st_mode & 0o022 == 0
}
const NOT_OWN: &str = "names are shown only for a folder you own that others cannot write to";
/// The names a lock folder may show: entries matching a deny rule are left out (they still count), the rest pass the
/// same redaction as other page text and are shortened. Returns the names and how many were left out.
fn shown_names(raw: &[String], deny: &[String]) -> (Vec<String>, usize) {
    let mut names: Vec<String> = raw.iter().filter(|n| !agent_app_core::policy::denied_name(n, deny)).map(|n| short(&agent_app_core::policy::redact(n))).collect();
    names.sort();
    let hidden = raw.len() - names.len();
    (names, hidden)
}
/// Counts the entries of the lock folder (files, folders and links alike; none is followed or opened), reading at most
/// MAX_LOCKS of them through the descriptor open_dir checked. A listing that fails part way reads as n/a, not as a count.
pub fn locks(path: &str) -> Locks {
    let dir = match open_dir(path) { Ok(f) => f, Err(e) => return no_locks(path, &e) };
    let own = own_private_dir(&dir);
    let Some((raw, more)) = list_open(dir, MAX_LOCKS) else { return no_locks(path, "cannot be listed") };
    let count = raw.len();
    if !own { return Locks { path: path.into(), count, more, names: vec![], names_note: Some(NOT_OWN.into()), problem: None }; }
    let (names, hidden) = shown_names(&raw, &agent_app_core::policy::builtin().deny);
    let names_note = (hidden > 0).then(|| format!("{hidden} {} hidden by the deny rules", if hidden == 1 { "name" } else { "names" }));
    Locks { path: path.into(), count, more, names, names_note, problem: None }
}

/// Lists the folder that `dir` already has open (fdopendir on that descriptor), never the path again: a folder swapped for a
/// symlink after the checks in open_dir is not followed. readdir returns null both at the end and on an error, so errno
/// is cleared before each call and checked after a null: an error gives None, never a short list.
fn list_open(dir: std::fs::File, cap: usize) -> Option<(Vec<String>, bool)> {
    use std::os::unix::io::IntoRawFd;
    struct Dir(*mut libc::DIR);
    impl Drop for Dir { fn drop(&mut self) { unsafe { libc::closedir(self.0); } } }
    let fd = dir.into_raw_fd();
    let d = unsafe { libc::fdopendir(fd) };
    if d.is_null() { unsafe { libc::close(fd); } return None; }
    let d = Dir(d);
    collect_names(|| {
        unsafe { *libc::__errno_location() = 0; }
        let entry = unsafe { libc::readdir(d.0) };
        if entry.is_null() { return match unsafe { *libc::__errno_location() } { 0 => Ok(None), e => Err(e) }; }
        Ok(Some(unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) }.to_bytes().to_vec()))
    }, cap)
}
/// Reads at most `cap` names from `next` (Ok(None) is the end, Err a failed read); "." and ".." are skipped.
fn collect_names(mut next: impl FnMut() -> Result<Option<Vec<u8>>, libc::c_int>, cap: usize) -> Option<(Vec<String>, bool)> {
    let (mut names, mut more) = (Vec::new(), false);
    loop {
        let Some(name) = next().ok()? else { break };
        if name == b"." || name == b".." { continue; }
        if names.len() == cap { more = true; break; }
        names.push(String::from_utf8_lossy(&name).into_owned());
    }
    Some((names, more))
}

/// The probe threads: which folders have one outstanding (finished or not), at most `cap` at once.
pub struct Probes { busy: Mutex<Vec<String>>, cap: usize }
static PROBES: Probes = Probes::new(MAX_PROBES);
impl Probes {
    pub const fn new(cap: usize) -> Self { Probes { busy: Mutex::new(Vec::new()), cap } }
    /// Starts `work` for `folder` on its own thread, unless that folder still has one outstanding or the cap is reached.
    /// The folder is released when `work` returns, however late; a caller that gave up waiting does not release it.
    fn start<T: Send + 'static>(&'static self, folder: &str, work: impl FnOnce() -> T + Send + 'static) -> Result<mpsc::Receiver<T>, &'static str> {
        let mut busy = self.busy.lock().map_err(|_| "cannot be read")?;
        if busy.iter().any(|f| f == folder) { return Err("still not answering an earlier read"); }
        if busy.len() >= self.cap { return Err("not read: too many folders are not answering"); }
        let (tx, rx) = mpsc::sync_channel(1);
        let key = folder.to_string();
        busy.push(key.clone());
        let spawned = std::thread::Builder::new().name("machine-probe".into()).spawn(move || {
            let out = work();
            if let Ok(mut b) = self.busy.lock() { b.retain(|f| *f != key); }
            let _ = tx.send(out);
        });
        if spawned.is_err() { busy.retain(|f| f != folder); return Err("cannot be read"); }
        Ok(rx)
    }
    #[cfg(test)]
    fn outstanding(&self) -> usize { self.busy.lock().unwrap().len() }
}
/// Waits for a started probe until `until`.
fn wait<T>(rx: Result<mpsc::Receiver<T>, &'static str>, until: Instant) -> Result<T, &'static str> {
    rx?.recv_timeout(until.saturating_duration_since(Instant::now())).map_err(|_| LATE)
}

/// What one probe of a folder found: free space when it is a disk entry, the listing when it is the lock folder.
type Reading = (Option<Disk>, Option<Locks>);
fn read_folder(path: &str, as_disk: bool, as_lock: bool) -> Reading {
    (as_disk.then(|| disk(path)), as_lock.then(|| locks(path)))
}
/// Reads every chosen folder at once, one probe per distinct folder, each waited for until `deadline` from now.
fn folders(probes: &'static Probes, deadline: Duration, disks: &[String], lock_dir: &str, read: fn(&str, bool, bool) -> Reading) -> (Vec<Disk>, Option<Locks>) {
    let disks: Vec<&String> = disks.iter().take(MAX_DISKS).collect();
    let mut todo: Vec<&str> = disks.iter().map(|d| d.as_str()).collect();
    if !lock_dir.is_empty() && !todo.contains(&lock_dir) { todo.push(lock_dir); }
    let until = Instant::now() + deadline;
    let started: Vec<_> = todo.iter().map(|&p| {
        let (owned, d, l) = (p.to_string(), disks.iter().any(|x| *x == p), p == lock_dir);
        (p, probes.start(p, move || read(&owned, d, l)))
    }).collect();
    let (mut disk_out, mut lock_out) = (Vec::new(), None);
    let mut got: Vec<(&str, Result<Reading, &'static str>)> = started.into_iter().map(|(p, rx)| (p, wait(rx, until))).collect();
    for d in &disks {
        let i = got.iter().position(|(p, _)| *p == d.as_str()).unwrap();
        disk_out.push(match &mut got[i].1 { Ok((x, _)) => x.take().unwrap_or_else(|| no_disk(d, "cannot be read")), Err(e) => no_disk(d, e) });
    }
    if !lock_dir.is_empty() {
        let i = got.iter().position(|(p, _)| *p == lock_dir).unwrap();
        lock_out = Some(match &mut got[i].1 { Ok((_, x)) => x.take().unwrap_or_else(|| no_locks(lock_dir, "cannot be read")), Err(e) => no_locks(lock_dir, e) });
    }
    (disk_out, lock_out)
}

pub fn status(revision: u64, disks: &[String], lock_dir: &str) -> MachineStatus {
    let load = std::fs::read_to_string("/proc/loadavg").ok().as_deref().and_then(parse_loadavg).map(|(one, five, fifteen)| Load { one, five, fifteen, cpus: cpus() });
    let memory = std::fs::read_to_string("/proc/meminfo").ok().as_deref().and_then(parse_meminfo);
    let (disks, locks) = folders(&PROBES, PROBE_DEADLINE, disks, lock_dir, read_folder);
    let limits = super::limits::read();
    let limits_seen = limits.is_some() || super::limits::file().map(|f| std::fs::symlink_metadata(f).is_ok()).unwrap_or(false);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    MachineStatus { revision, load, memory, disks, locks, limits, limits_seen, limits_age_s: limits.map(|l| (now - l.t).max(0)) }
}

/// Checks the Machine paths a save adds (paths already stored are not re-checked, so a folder that went away does not
/// block saving other preferences). The settings schema has already checked their shape. Each folder is opened on a
/// probe thread and waited for at most `deadline`, so a stalled mount fails the save instead of holding it.
fn check_new_with(probes: &'static Probes, deadline: Duration, old: &agent_app_workspace::AppSettings, new: &agent_app_workspace::AppSettings, open: fn(&str) -> Result<(), String>) -> Result<(), String> {
    let lock = (!new.machine_lock_dir.is_empty() && new.machine_lock_dir != old.machine_lock_dir).then_some(&new.machine_lock_dir);
    let mut todo: Vec<&String> = Vec::new();
    for p in new.machine_disks.iter().filter(|p| !old.machine_disks.contains(p)).chain(lock) { if !todo.contains(&p) { todo.push(p); } }
    let until = Instant::now() + deadline;
    let started: Vec<_> = todo.iter().map(|p| { let owned = p.to_string(); (*p, probes.start(p, move || open(&owned))) }).collect();
    for (p, rx) in started {
        wait(rx, until).map_err(|e| e.to_string()).and_then(|r| r).map_err(|e| format!("Machine: {} {e}", short(p)))?;
    }
    Ok(())
}
pub fn check_new(old: &agent_app_workspace::AppSettings, new: &agent_app_workspace::AppSettings) -> Result<(), String> {
    check_new_with(&PROBES, PROBE_DEADLINE, old, new, |p| open_dir(p).map(|_| ()))
}

/// The machine line for the Board: read the settings under the store lock, then do every read after it is released,
/// off the async runtime. No session manager lock is taken.
#[tauri::command]
pub async fn machine_status(window: tauri::WebviewWindow, state: tauri::State<'_, super::WorkspaceState>) -> Result<MachineStatus, String> {
    super::authorized(&window)?;
    let snap = super::with_store(&window, &state, |s| s.settings_snapshot())?;
    let (revision, s) = (snap.revision, snap.settings);
    tauri::async_runtime::spawn_blocking(move || status(revision, &s.machine_disks, &s.machine_lock_dir)).await.map_err(|_| "The machine line could not be read".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_app_workspace::AppSettings;
    fn canon(d: &tempfile::TempDir) -> String { std::fs::canonicalize(d.path()).unwrap().to_string_lossy().into_owned() }

    #[test] fn parses_proc_files() {
        assert_eq!(parse_loadavg("9.80 7.12 6.00 3/1200 4242\n"), Some((9.8, 7.12, 6.0)));
        for bad in ["", "x y z", "1.0 2.0", "-1 2 3", "NaN 1 1"] { assert_eq!(parse_loadavg(bad), None, "{bad}"); }
        let m = parse_meminfo("MemTotal:       16000000 kB\nMemFree:  100 kB\nMemAvailable:    4000000 kB\n").unwrap();
        assert_eq!(m, Memory { total: 16_000_000 * 1024, used: 12_000_000 * 1024 });
        assert_eq!(parse_meminfo("MemTotal: 10 kB\n"), None);
        assert_eq!(parse_meminfo("MemTotalX: 10 kB\nMemAvailable: 1 kB\n"), None);
    }
    #[test] fn reads_free_space_and_refuses_symlinks_and_odd_paths() {
        let d = tempfile::tempdir().unwrap();
        let root = canon(&d);
        let ok = disk(&root);
        assert!(ok.problem.is_none() && ok.total.unwrap() > 0 && ok.free.unwrap() <= ok.total.unwrap(), "{ok:?}");
        std::fs::create_dir(d.path().join("real")).unwrap();
        std::os::unix::fs::symlink(d.path().join("real"), d.path().join("link")).unwrap();
        let link = format!("{root}/link");
        assert!(disk(&link).problem.unwrap().contains("symlink"));
        assert!(disk(&format!("{root}/link/")).problem.unwrap().contains("symlink"), "a trailing slash does not get past the check");
        std::fs::create_dir(d.path().join("real/sub")).unwrap();
        assert!(disk(&format!("{root}/link/sub")).problem.unwrap().contains("symlink"), "a symlinked parent is refused too");
        assert!(disk(&format!("{root}/real/../real")).problem.is_some(), "a path that is not canonical is refused");
        assert!(disk("relative/path").problem.unwrap().contains("absolute"));
        assert_eq!(disk(&format!("{root}/missing")).problem.as_deref(), Some("not found"));
        std::fs::write(d.path().join("file"), b"x").unwrap();
        assert_eq!(disk(&format!("{root}/file")).problem.as_deref(), Some("not a folder"));
    }
    #[test] fn counts_lock_entries_by_name_only_with_a_cap() {
        let d = tempfile::tempdir().unwrap();
        let root = canon(&d);
        let empty = locks(&root);
        assert_eq!((empty.count, empty.more, empty.problem), (0, false, None));
        std::fs::write(d.path().join("build.lock"), b"SECRET_CONTENT").unwrap();
        std::fs::create_dir(d.path().join("gpu.lock")).unwrap();
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), d.path().join("held-by-link")).unwrap();
        std::fs::write(d.path().join("x".repeat(200)), b"").unwrap();
        let l = locks(&root);
        assert_eq!(l.count, 4);
        assert!(l.names.contains(&"build.lock".to_string()) && l.names.contains(&"gpu.lock".to_string()));
        assert!(l.names.iter().all(|n| n.chars().count() <= MAX_NAME && !n.contains("SECRET")), "names shortened, contents never read");
        for i in 0..MAX_LOCKS { std::fs::write(d.path().join(format!("f{i:03}")), b"").unwrap(); }
        let big = locks(&root);
        assert_eq!((big.count, big.more), (MAX_LOCKS, true));
        std::os::unix::fs::symlink(d.path(), other.path().join("locks")).unwrap();
        let refused = locks(&format!("{}/locks", canon(&other)));
        assert!(refused.problem.unwrap().contains("symlink") && refused.names.is_empty(), "a symlinked lock folder is not listed");
    }
    #[test] fn lists_the_opened_folder_not_whatever_the_path_points_to_later() {
        let d = tempfile::tempdir().unwrap();
        let root = canon(&d);
        std::fs::create_dir(d.path().join("locks")).unwrap();
        std::fs::write(d.path().join("locks/real.lock"), b"").unwrap();
        std::fs::create_dir(d.path().join("elsewhere")).unwrap();
        std::fs::write(d.path().join("elsewhere/swapped-in"), b"").unwrap();
        let opened = open_dir(&format!("{root}/locks")).unwrap();
        // Between the checks and the listing, the folder is moved away and a symlink to another folder takes its place.
        std::fs::rename(d.path().join("locks"), d.path().join("moved")).unwrap();
        std::os::unix::fs::symlink(d.path().join("elsewhere"), d.path().join("locks")).unwrap();
        let (names, more) = list_open(opened, MAX_LOCKS).unwrap();
        assert_eq!((names, more), (vec!["real.lock".to_string()], false), "the listing follows the open descriptor, not the swapped path");
        let (capped, more) = list_open(open_dir(&format!("{root}/elsewhere")).unwrap(), 0).unwrap();
        assert!(capped.is_empty() && more, "the cap applies to the descriptor listing too");
    }
    #[test] fn every_part_of_the_path_is_opened_without_following_a_symlink() {
        let d = tempfile::tempdir().unwrap();
        let root = canon(&d);
        std::fs::create_dir_all(d.path().join("a/b/c")).unwrap();
        std::os::unix::fs::symlink(d.path().join("a"), d.path().join("hop")).unwrap();
        assert!(open_dir(&format!("{root}/a/b/c")).is_ok());
        assert_eq!(open_dir(&format!("{root}/hop/b/c")).unwrap_err(), "goes through a symlink (refused)");
        assert_eq!(open_dir(&format!("{root}/hop")).unwrap_err(), "is a symlink (refused)");
        // A parent replaced by a symlink after the folder was configured: the next read refuses it at that part.
        std::fs::rename(d.path().join("a"), d.path().join("a-old")).unwrap();
        std::os::unix::fs::symlink(d.path().join("a-old"), d.path().join("a")).unwrap();
        assert_eq!(open_dir(&format!("{root}/a/b/c")).unwrap_err(), "goes through a symlink (refused)");
        assert_eq!(open_dir(&format!("{root}/a-old/missing/c")).unwrap_err(), "not found");
        std::fs::write(d.path().join("file"), b"").unwrap();
        assert_eq!(open_dir(&format!("{root}/file/c")).unwrap_err(), "not found");
        for odd in [format!("{root}//a-old"), format!("{root}/./a-old"), format!("{root}/a-old/")] {
            assert!(open_dir(&odd).unwrap_err().contains("canonical"), "{odd}");
        }
        assert!(disk("/").problem.is_none(), "the root itself can be watched");
    }
    #[test] fn save_checks_only_new_paths() {
        let d = tempfile::tempdir().unwrap();
        let root = canon(&d);
        std::os::unix::fs::symlink(d.path(), d.path().join("link")).unwrap();
        let old = AppSettings::default();
        assert!(old.machine_disks.is_empty() && old.machine_lock_dir.is_empty(), "nothing is watched by default");
        let good = AppSettings { machine_disks: vec![root.clone()], machine_lock_dir: root.clone(), ..AppSettings::default() };
        check_new(&old, &good).unwrap();
        let bad = AppSettings { machine_disks: vec![format!("{root}/link")], ..AppSettings::default() };
        assert!(check_new(&old, &bad).unwrap_err().contains("symlink"));
        let bad_lock = AppSettings { machine_lock_dir: format!("{root}/link"), ..AppSettings::default() };
        assert!(check_new(&old, &bad_lock).is_err());
        let gone = AppSettings { machine_disks: vec![format!("{root}/gone")], ..AppSettings::default() };
        assert!(check_new(&old, &gone).is_err(), "a new path must exist");
        check_new(&gone, &AppSettings { theme: "light".into(), ..gone.clone() }).unwrap();
        let s = status(7, &good.machine_disks, &good.machine_lock_dir);
        assert!(s.revision == 7 && s.disks.len() == 1 && s.disks[0].problem.is_none() && s.locks.unwrap().count == 1);
    }

    // A stalled mount, simulated: the probe for any path under /stalled blocks until the test lets it go.
    static STALL_A: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    fn stall_until(flag: &std::sync::atomic::AtomicBool) { while !flag.load(std::sync::atomic::Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(5)); } }
    fn fake_read(p: &str, d: bool, l: bool) -> Reading {
        if p.starts_with("/stalled") { stall_until(&STALL_A); }
        (d.then(|| Disk { path: p.into(), free: Some(1), total: Some(2), problem: None }), l.then(|| Locks { path: p.into(), count: 3, more: false, names: vec![], names_note: None, problem: None }))
    }
    #[test] fn a_folder_that_does_not_answer_reads_as_late_and_never_piles_up_probes() {
        let probes: &'static Probes = Box::leak(Box::new(Probes::new(3)));
        let short_wait = Duration::from_millis(150);
        let disks = vec!["/stalled/a".to_string(), "/fine".to_string()];
        let t = Instant::now();
        let (d, l) = folders(probes, short_wait, &disks, "/stalled/a", fake_read);
        assert!(t.elapsed() < Duration::from_millis(1500), "waited only about the deadline: {:?}", t.elapsed());
        assert_eq!(d[0].problem.as_deref(), Some(LATE));
        assert_eq!((d[1].free, d[1].problem.as_deref()), (Some(1), None), "a folder that answers is read in the same pass");
        assert_eq!(l.unwrap().problem.as_deref(), Some(LATE), "the same folder as disk and lock folder is one probe, and it is late");
        assert_eq!(probes.outstanding(), 1, "one probe is still stuck; the finished one was released");
        // The next read does not start a second probe for the stuck folder.
        let (d, _) = folders(probes, short_wait, &disks, "", fake_read);
        assert_eq!(d[0].problem.as_deref(), Some("still not answering an earlier read"));
        assert_eq!(probes.outstanding(), 1);
        // More stuck folders than the cap: the rest are not even started.
        let many: Vec<String> = (0..4).map(|i| format!("/stalled/{i}")).collect();
        let (d, _) = folders(probes, short_wait, &many, "", fake_read);
        let problems: Vec<_> = d.iter().map(|x| x.problem.clone().unwrap()).collect();
        assert_eq!(problems.iter().filter(|p| p.as_str() == LATE).count(), 2, "{problems:?}");
        assert_eq!(problems.iter().filter(|p| p.contains("too many")).count(), 2, "{problems:?}");
        assert_eq!(probes.outstanding(), 3, "never more probe threads than the cap");
        // A save check on a stuck folder fails in time instead of holding the save.
        let new = AppSettings { machine_disks: vec!["/stalled/new".into()], ..AppSettings::default() };
        let other: &'static Probes = Box::leak(Box::new(Probes::new(3)));
        let t = Instant::now();
        let e = check_new_with(other, short_wait, &AppSettings::default(), &new, |p| { fake_read(p, true, false); Ok(()) }).unwrap_err();
        assert!(e.contains(LATE) && t.elapsed() < Duration::from_millis(1500), "{e}");
        // The mount comes back: the stuck probes finish, free their folders, and the next read works.
        STALL_A.store(true, std::sync::atomic::Ordering::SeqCst);
        let t = Instant::now();
        while probes.outstanding() + other.outstanding() > 0 { assert!(t.elapsed() < Duration::from_secs(5)); std::thread::sleep(Duration::from_millis(5)); }
        let (d, l) = folders(probes, short_wait, &disks, "/stalled/a", fake_read);
        assert!(d.iter().all(|x| x.problem.is_none()) && l.unwrap().count == 3);
    }
    #[test] fn lock_names_only_for_a_private_folder_of_this_account_checked_on_the_descriptor() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let root = canon(&d);
        let dir = d.path().join("locks");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        // A token-shaped name, put together here so the source holds no token shape.
        let token = format!("gh{}_{}", "p", "abcdefghij".repeat(4));
        for n in ["gpu.lock", ".env", "id_rsa", "deploy.key", token.as_str()] { std::fs::write(dir.join(n), b"").unwrap(); }
        let path = format!("{root}/locks");
        let own = locks(&path);
        assert_eq!(own.count, 5, "every entry counts");
        assert_eq!(own.names, vec!["[redacted]".to_string(), "gpu.lock".to_string()], "deny-rule names are left out, token shapes redacted");
        assert_eq!(own.names_note.as_deref(), Some("3 names hidden by the deny rules"));
        // Group or others can write to it: a shared folder, so only the count.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o770)).unwrap();
        let shared = locks(&path);
        assert!(shared.names.is_empty() && shared.count == 5 && shared.names_note.as_deref() == Some(NOT_OWN) && shared.problem.is_none(), "{shared:?}");
        // Owned by another account (the root folder, unless the tests run as root): only the count.
        if agent_app_core::sys::euid() != 0 {
            let other = locks("/");
            assert!(other.problem.is_none() && other.count > 0 && other.names.is_empty() && other.names_note.as_deref() == Some(NOT_OWN), "{other:?}");
        }
        // The check is made on the open descriptor: the folder opened is judged, not whatever the path names later.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let opened = open_dir(&path).unwrap();
        std::fs::rename(&dir, d.path().join("moved")).unwrap();
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(own_private_dir(&opened), "the opened folder is still private");
        std::fs::set_permissions(d.path().join("moved"), std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(!own_private_dir(&opened), "a mode change on the opened folder itself is seen");
        assert!(!own_private_dir(&open_dir(&path).unwrap()), "the new folder at that path is shared");
    }
    #[test] fn a_failed_directory_read_is_not_a_count() {
        let names = |v: &[&str]| v.iter().map(|s| s.as_bytes().to_vec()).collect::<Vec<_>>();
        let mut ok = names(&[".", "a", "..", "b"]).into_iter();
        assert_eq!(collect_names(|| Ok(ok.next()), 10), Some((vec!["a".to_string(), "b".to_string()], false)));
        assert_eq!(collect_names(|| Err(libc::EIO), 10), None, "an error on the first read is not an empty folder");
        let mut part = names(&["a", "b"]).into_iter();
        assert_eq!(collect_names(|| part.next().map(Some).ok_or(libc::ESTALE), 10), None, "an error part way is not a partial count");
        let mut capped = names(&["a", "b", "c"]).into_iter();
        assert_eq!(collect_names(|| Ok(capped.next()), 2), Some((vec!["a".to_string(), "b".to_string()], true)), "the cap stops before any error could matter");
        // A stale errno from before the listing is not taken for a failure at the end of the folder.
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("x.lock"), b"").unwrap();
        unsafe { *libc::__errno_location() = libc::EIO; }
        assert_eq!(list_open(open_dir(&canon(&d)).unwrap(), MAX_LOCKS), Some((vec!["x.lock".to_string()], false)));
        // And the page sees a failed listing as a problem, never as a count.
        let l = no_locks("/x", "cannot be listed");
        assert!(l.problem.is_some() && l.names.is_empty());
    }
}
