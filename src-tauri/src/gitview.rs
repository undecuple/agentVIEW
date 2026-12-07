//! Read-only git view. Shows branch, ahead/behind, changed files, recent commits and an identity check for the
//! repositories that contain allow-listed paths. It runs only the fixed `git` commands listed in `run()`'s callers
//! below (status, log, config reads), never with a user-chosen argument, and never writes anything: no add, commit,
//! fetch, pull, push, checkout or config change.
//!
//! Trust model, the same one git uses: the config of a repository you own is trusted (status semantics, refs, index,
//! attributes, includes). The app only stops git from starting programs that a plain read does not need, and refuses
//! what it cannot check. Every call runs one git found once in a trusted PATH folder, by absolute path, with a cleared
//! environment, in its own process group that is killed at the deadline, with size-capped non-blocking output reads.
use agent_app_core::{policy, Config};
use serde::Serialize;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const OUT_CAP: usize = 1024 * 1024;
const WAIT: Duration = Duration::from_secs(5);
const MAX_FILES: usize = 300;
const MAX_COMMITS: usize = 15;

/// Switched off on every call. `core.fsmonitor` is empty rather than `false`: Git 2.35.1 and earlier take `false` as a hook
/// path to run, while every version reads an empty value as "no fsmonitor".
const OVERRIDES: &[&str] = &["-c", "core.fsmonitor=", "-c", "core.hooksPath=/dev/null", "-c", "core.pager=cat", "-c", "diff.external=",
    "-c", "log.showSignature=false", "-c", "protocol.allow=never", "--no-optional-locks"];
/// The whole child environment (plus PATH): no system or global config, no system attributes file, no prompt, no pager, no HOME.
/// No transport at all: `GIT_ALLOW_PROTOCOL` empty overrides any `protocol.<name>.allow` in the repository config, and
/// `GIT_NO_LAZY_FETCH` (on a git that accepts `--no-lazy-fetch`, 2.45 and later) stops a partial clone from fetching a missing object through its promisor remote.
const ENV: [(&str, &str); 10] = [("LC_ALL", "C"), ("GIT_CONFIG_NOSYSTEM", "1"), ("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_ATTR_NOSYSTEM", "1"),
    ("GIT_TERMINAL_PROMPT", "0"), ("GIT_OPTIONAL_LOCKS", "0"), ("GIT_PAGER", "cat"), ("PAGER", "cat"), ("GIT_NO_LAZY_FETCH", "1"), ("GIT_ALLOW_PROTOCOL", "")];
const STATUS: [&str; 6] = ["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=normal", "--ignore-submodules=all"];

const NO_GIT: &str = "No trusted git found: no absolute PATH folder holds a git that, with every folder above it, is owned by root and closed to writes by others";
const NOT_OWNED: &str = "This repository is not shown: its folder or git folder is not owned by you";
const OUTSIDE: &str = "This repository is not shown: its .git file or commondir points outside its own git folder (only linked worktrees and submodules are followed)";
const PARTIAL: &str = "This repository is not shown: it is a partial clone, and this git (older than 2.45, no --no-lazy-fetch) cannot be stopped from fetching missing objects";
const CONFIG_GET_FAILED: &str = "The identity check is off: user.name or user.email could not be read.";
const LOG_FAILED: &str = "Commits could not be read: git log failed, timed out or printed more than 1 MB.";
const NO_CONFIG: &str = "This repository is not shown: its git config is missing or cannot be read";
const CONFIG_UNREAD: &str = "This repository is not shown: its git config could not be checked for filter commands";
const INCOMPLETE: &str = "Incomplete: git status printed more than 1 MB, so only part of the list is shown.";

#[derive(Serialize)]
pub struct RepoEntry { path: String, name: String }
#[derive(Serialize, Default, PartialEq, Debug)]
pub struct ChangedFile { path: String, state: String }
#[derive(Serialize)]
pub struct CommitRow { id: String, author: String, date: String, subject: String, identity_ok: bool }
#[derive(Serialize)]
pub struct RepoView {
    path: String, branch: String, upstream: Option<String>, ahead: Option<u32>, behind: Option<u32>, detached: bool,
    changed: Vec<ChangedFile>, changed_total: usize, hidden_by_policy: usize, untracked_total: usize, conflicted: usize,
    commits: Vec<CommitRow>, local_name: Option<String>, local_email: Option<String>, identity_mismatch: usize, note: String,
}

/// How one git call ended: read to the end of its output (with its exit code), stopped at the size cap, or failed.
#[derive(Debug, PartialEq)]
enum Run { Exit(i32, Vec<u8>), Overflow(Vec<u8>), Failed(&'static str) }

/// Run `exe` with `args` in its own process group. Output is read without blocking, so a descendant that keeps the pipe open
/// cannot hold the caller past `wait`; on the deadline, overflow or a read error the whole group is killed before it is reaped.
fn run(exe: &Path, path_env: &OsStr, common: Option<&Path>, args: &[OsString], cap: usize, wait: Duration) -> Run {
    let mut cmd = Command::new(exe);
    cmd.args(args).env_clear().envs(ENV).env("PATH", path_env).current_dir("/");
    // The shared git folder the app checked: git uses this ahead of the `commondir` file, so it is not read again.
    if let Some(c) = common { cmd.env("GIT_COMMON_DIR", c); }
    cmd
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0);
    let Ok(mut child) = cmd.spawn() else { return Run::Failed("git could not be started") };
    let group = child.id() as libc::pid_t;
    let mut out = child.stdout.take().expect("piped");
    // SAFETY: fcntl on a pipe descriptor this function owns.
    unsafe { let fd = out.as_raw_fd(); libc::fcntl(fd, libc::F_SETFL, libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK); }
    let end = Instant::now() + wait;
    let (mut buf, mut chunk) = (Vec::new(), vec![0u8; 64 * 1024]);
    let stop = loop {
        match out.read(&mut chunk) {
            Ok(0) => break None,
            Ok(n) if buf.len() + n > cap => { buf.extend_from_slice(&chunk[..cap - buf.len()]); break Some(Run::Overflow(Vec::new())) }
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break Some(Run::Failed("git timed out")),
            Err(_) => break Some(Run::Failed("git output could not be read")),
        }
    };
    let (mut exited, mut wait_failed) = (false, false);
    if stop.is_none() {
        while Instant::now() < end {
            // Seen exited but not reaped (WNOWAIT), so the group can still be killed safely below, leftover descendants included.
            // SAFETY: waitid on this function's own child, into a zeroed siginfo_t.
            let mut si: libc::siginfo_t = unsafe { std::mem::zeroed() };
            if unsafe { libc::waitid(libc::P_PID, group as libc::id_t, &mut si, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) } != 0 { wait_failed = true; break }
            if unsafe { si.si_pid() } != 0 { exited = true; break }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    // SAFETY: the child is not reaped yet, so its id (the group id) cannot have been reused.
    unsafe { libc::kill(-group, libc::SIGKILL); }
    let status = child.wait();
    match stop {
        Some(Run::Overflow(_)) => Run::Overflow(buf),
        Some(r) => r,
        None if exited => status.ok().and_then(|s| s.code()).map_or(Run::Failed("git was stopped by a signal"), |c| Run::Exit(c, buf)),
        None if wait_failed => Run::Failed("git could not be waited for"),
        None => Run::Failed("git timed out"),
    }
}

/// The git the app runs, its child PATH, and whether it honours `GIT_NO_LAZY_FETCH` (it accepts the equivalent `--no-lazy-fetch`).
struct GitExe { exe: PathBuf, path: OsString, no_lazy_fetch: bool }
static GIT: OnceLock<Option<GitExe>> = OnceLock::new();

/// A folder (and every folder above it) owned by root or `owner`; the folder itself closed to group and other writes, a parent
/// only when it is closed too or sticky (as the Nix store is). The app passes root as `owner`: agents run as the user, so a
/// folder the user owns is one an agent can write.
fn trusted_dir(d: &Path, owner: u32) -> bool {
    d.ancestors().all(|a| std::fs::symlink_metadata(a).is_ok_and(|m| m.is_dir() && (m.uid() == 0 || m.uid() == owner)
        && (m.mode() & 0o022 == 0 || (a != d && m.mode() & 0o1000 != 0))))
}

/// Whether this git honours `GIT_NO_LAZY_FETCH`: git documents `--no-lazy-fetch` as its equivalent, and a git without it
/// rejects the unknown option.
fn honours_no_lazy_fetch(exe: &Path, path: &OsStr) -> bool {
    matches!(run(exe, path, None, &["--no-lazy-fetch".into(), "version".into()], 4096, WAIT), Run::Exit(0, b) if b.starts_with(b"git version "))
}

/// The first `git` on `path` whose folder is absolute, trusted (see `trusted_dir`) and not the current folder, resolved to the
/// real file. The child's PATH is that file's folder plus /usr/bin and /bin when they are trusted too, so nothing git runs by
/// name is found elsewhere.
fn find_git(path: &OsStr, cwd: Option<&Path>, owner: u32) -> Option<GitExe> {
    for dir in std::env::split_paths(path).filter(|d| d.is_absolute()) {
        let Ok(dir) = dir.canonicalize() else { continue };
        if Some(dir.as_path()) == cwd || !trusted_dir(&dir, owner) { continue }
        let Ok(exe) = dir.join("git").canonicalize() else { continue };
        let Some(bin) = exe.parent().map(Path::to_path_buf) else { continue };
        let ok = std::fs::symlink_metadata(&exe).is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0 && m.mode() & 0o022 == 0 && (m.uid() == 0 || m.uid() == owner));
        if !ok || !trusted_dir(&bin, owner) { continue }
        let mut dirs = vec![bin];
        for d in ["/usr/bin", "/bin"].map(PathBuf::from) { if d.canonicalize().is_ok_and(|c| trusted_dir(&c, owner)) && !dirs.contains(&d) { dirs.push(d) } }
        let path = std::env::join_paths(dirs).ok()?;
        let no_lazy_fetch = honours_no_lazy_fetch(&exe, &path);
        return Some(GitExe { path, exe, no_lazy_fetch });
    }
    None
}

fn me() -> u32 { unsafe { libc::geteuid() } }

/// A repository that passed `layout`: its work tree, its own git folder and the shared git folder that holds its config.
/// Every call names the first two explicitly, so git does not look at the `.git` file again or follow `core.worktree`.
pub(crate) struct Layout { work: PathBuf, git_dir: PathBuf, common: PathBuf }

/// Open without blocking (a FIFO cannot stall it) and accept only a regular file.
fn open_regular(p: &Path) -> Option<std::fs::File> {
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK).open(p).ok()?;
    f.metadata().ok()?.is_file().then_some(f)
}
/// A path named in a small git metadata file (.git file, commondir, gitdir; 4 KB at most), resolved against `base`.
fn named_path(base: &Path, file: &Path, prefix: &str) -> Option<PathBuf> {
    let mut s = String::new();
    open_regular(file)?.take(4097).read_to_string(&mut s).ok()?;
    let t = s.strip_prefix(prefix)?.trim_end_matches(['\n', '\r']);
    (s.len() <= 4096 && !t.is_empty()).then(|| base.join(t)).and_then(|p| p.canonicalize().ok())
}

/// Accept a work tree only when it, its git folder and the shared git folder are owned by `me`, and the git folder is the work
/// tree's own `.git`, a linked worktree entry (`<repo>/worktrees/<id>`) whose back-reference names this work tree, or a
/// submodule's folder under the `.git/modules` of a repository that contains this work tree, as git lays them out.
fn layout(work: &Path, me: u32) -> Result<Layout, String> {
    let work = work.canonicalize().map_err(|_| NOT_OWNED)?;
    let dotgit = work.join(".git");
    let meta = std::fs::symlink_metadata(&dotgit).map_err(|_| OUTSIDE)?;
    let git_dir = if meta.is_dir() { dotgit.clone() } else if meta.is_file() { named_path(&work, &dotgit, "gitdir: ").ok_or(OUTSIDE)? } else { return Err(OUTSIDE.into()) };
    let cd = git_dir.join("commondir");
    let common = if std::fs::symlink_metadata(&cd).is_ok() { named_path(&git_dir, &cd, "").ok_or(OUTSIDE)? } else { git_dir.clone() };
    let own = git_dir == dotgit && common == git_dir;
    let linked = git_dir.parent() == Some(common.join("worktrees").as_path()) && named_path(&git_dir, &git_dir.join("gitdir"), "").is_some_and(|b| b == dotgit);
    let submodule = common == git_dir && work.ancestors().skip(1).any(|a| a.join(".git").is_dir() && git_dir.starts_with(a.join(".git/modules")));
    if !own && !linked && !submodule { return Err(OUTSIDE.into()) }
    if ![&work, &git_dir, &common].iter().all(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.uid() == me)) { return Err(NOT_OWNED.into()) }
    if open_regular(&common.join("config")).is_none() { return Err(NO_CONFIG.into()) }
    Ok(Layout { work, git_dir, common })
}

fn git_exe() -> Option<&'static GitExe> {
    GIT.get_or_init(|| {
        let cwd = std::env::current_dir().ok().and_then(|c| c.canonicalize().ok());
        find_git(&std::env::var_os("PATH").unwrap_or_default(), cwd.as_deref(), 0)
    }).as_ref()
}

/// Run one fixed git command in the repository with the overrides above (and `extra` ones). The caller supplies only constant arguments.
fn git(l: &Layout, extra: &[String], args: &[&str]) -> Run {
    let Some(g) = git_exe() else { return Run::Failed(NO_GIT) };
    if [&l.work, &l.git_dir, &l.common].iter().any(|d| g.exe.starts_with(d)) { return Run::Failed(NO_GIT) }
    let named = |flag: &str, p: &Path| { let mut s = OsString::from(flag); s.push(p); s };
    let mut a: Vec<OsString> = vec!["-C".into(), l.work.clone().into(), named("--git-dir=", &l.git_dir), named("--work-tree=", &l.work)];
    a.extend(OVERRIDES.iter().map(OsString::from).chain(extra.iter().map(OsString::from)).chain(args.iter().map(OsString::from)));
    run(&g.exe, &g.path, Some(&l.common), &a, OUT_CAP, WAIT)
}

/// `git status` runs a `filter.<name>.clean` or `.process` command (from the repository config or a file it includes) for a
/// tracked file whose time changed. Every filter name found is emptied on the status call; a listing that fails refuses the repository.
/// A filter written between this listing and the status call is not covered (git reads its config again at start).
/// The same listing finds a partial clone (`extensions.partialClone`, `remote.<name>.promisor`): with a git too old for
/// `GIT_NO_LAZY_FETCH`, a missing object would be fetched through a program the config names, so the repository is refused.
fn filter_overrides(l: &Layout) -> Result<Vec<String>, String> {
    let names = match git(l, &[], &["config", "-z", "--name-only", "--get-regexp", r"^(filter\..+\.(clean|smudge|process|required)|extensions\.partialclone|remote\..+\.promisor)$"]) {
        Run::Exit(0, b) => b,
        Run::Exit(1, b) if b.is_empty() => Vec::new(),
        Run::Failed(e) => return Err(e.into()),
        _ => return Err(CONFIG_UNREAD.into()),
    };
    listing_overrides(&names, git_exe().is_some_and(|g| g.no_lazy_fetch))
}

/// The status overrides for a `filter_overrides` listing; a partial clone is refused unless git honours `GIT_NO_LAZY_FETCH`.
fn listing_overrides(names: &[u8], no_lazy_fetch: bool) -> Result<Vec<String>, String> {
    let mut seen: Vec<&str> = Vec::new();
    for key in names.split(|&c| c == 0).filter(|k| !k.is_empty()) {
        let Ok(key) = std::str::from_utf8(key) else { return Err(CONFIG_UNREAD.into()) };
        if !key.starts_with("filter.") {
            if !no_lazy_fetch { return Err(PARTIAL.into()) }
            continue;
        }
        let name = key.strip_prefix("filter.").and_then(|k| k.rsplit_once('.')).map(|(n, _)| n);
        match name { Some(n) if !n.contains('=') => if !seen.contains(&n) { seen.push(n) }, _ => return Err(CONFIG_UNREAD.into()) }
    }
    Ok(seen.iter().flat_map(|n| ["clean=", "smudge=", "process=", "required=false"].map(|v| ["-c".to_string(), format!("filter.{n}.{v}")])).flatten().collect())
}

/// Status output and whether it was cut at the size cap; a cut list keeps only whole records and is shown as incomplete.
fn status_out(r: Run) -> Result<(Vec<u8>, bool), String> {
    match r {
        Run::Exit(0, b) => Ok((b, false)),
        Run::Overflow(mut b) => { b.truncate(b.iter().rposition(|&c| c == 0).map_or(0, |i| i + 1)); Ok((b, true)) }
        Run::Exit(..) => Err("git status failed".into()),
        Run::Failed(e) => Err(e.into()),
    }
}
/// Log output, or None when the log did not complete. A branch with no commits yet (status `# branch.oid (initial)`) has an
/// empty log, not a failed one.
fn log_out(status: &[u8], r: Run) -> Option<Vec<u8>> {
    match r {
        Run::Exit(0, b) => Some(b),
        _ if status.split(|&c| c == 0).any(|rec| rec == b"# branch.oid (initial)") => Some(Vec::new()),
        _ => None,
    }
}
/// The view's note: what went wrong first, then the plain read-only line.
fn note(cut: bool, log_failed: bool, config_failed: bool, ok: &str) -> String {
    let parts: Vec<&str> = [(cut, INCOMPLETE), (log_failed, LOG_FAILED), (config_failed, CONFIG_GET_FAILED)].into_iter().filter(|p| p.0).map(|p| p.1).collect();
    if parts.is_empty() { ok.to_string() } else { parts.join(" ") }
}
fn status(l: &Layout) -> Result<(Vec<u8>, bool), String> { let f = filter_overrides(l)?; status_out(git(l, &f, &STATUS)) }

pub(crate) fn denied_name(path: &str, cfg: &Config) -> bool {
    path.split('/').any(|part| !part.is_empty() && cfg.deny.iter().any(|d| policy::glob_match(d, part)))
}

/// Repositories that contain an allow-listed path (looked for up to eight folders up). Each must resolve, pass the deny names and have a `.git` folder.
fn repos(cfg: &Config) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for a in &cfg.allow {
        let mut cur = std::fs::canonicalize(a).ok();
        for _ in 0..9 {
            let Some(p) = cur else { break };
            if p.join(".git").is_dir() {
                if p.to_str().is_some_and(|s| !denied_name(s, cfg)) && !out.contains(&p) { out.push(p); }
                break;
            }
            cur = p.parent().map(Path::to_path_buf);
        }
    }
    out.sort();
    out
}

#[tauri::command(async)]
pub fn git_repos(window: tauri::WebviewWindow, cfg: tauri::State<Arc<Config>>) -> Result<Vec<RepoEntry>, String> {
    super::authorized(&window)?;
    let cfg = super::docshare::viewer_config(&cfg); // allowlist.toml plus the folders shared on the Documents page
    Ok(repos(&cfg).into_iter().take(50).map(|p| { let s = p.to_string_lossy().into_owned(); RepoEntry { name: policy::short(&s), path: s } }).collect())
}
/// Parse `git status --porcelain=v2 --branch -z`.
fn parse_status(raw: &[u8]) -> (String, Option<String>, Option<u32>, Option<u32>, bool, Vec<ChangedFile>, usize, usize) {
    let text = String::from_utf8_lossy(raw);
    let (mut branch, mut upstream, mut ahead, mut behind, mut detached) = (String::new(), None, None, None, false);
    let (mut files, mut untracked, mut conflicted) = (Vec::new(), 0usize, 0usize);
    let mut it = text.split('\0');
    while let Some(rec) = it.next() {
        if let Some(h) = rec.strip_prefix("# branch.head ") { detached = h == "(detached)"; branch = h.chars().take(100).collect(); }
        else if let Some(u) = rec.strip_prefix("# branch.upstream ") { upstream = Some(u.chars().take(100).collect()); }
        else if let Some(ab) = rec.strip_prefix("# branch.ab ") {
            let mut p = ab.split(' ');
            ahead = p.next().and_then(|x| x.trim_start_matches('+').parse().ok());
            behind = p.next().and_then(|x| x.trim_start_matches('-').parse().ok());
        } else if let Some(rest) = rec.strip_prefix("1 ") {
            let f: Vec<&str> = rest.splitn(8, ' ').collect();
            if f.len() == 8 { files.push(ChangedFile { path: f[7].to_string(), state: f[0].to_string() }); }
        } else if let Some(rest) = rec.strip_prefix("2 ") {
            let f: Vec<&str> = rest.splitn(9, ' ').collect();
            let _orig = it.next(); // renamed/copied: the next record is the old path
            if f.len() == 9 { files.push(ChangedFile { path: f[8].to_string(), state: f[0].to_string() }); }
        } else if let Some(rest) = rec.strip_prefix("u ") {
            let f: Vec<&str> = rest.splitn(10, ' ').collect();
            conflicted += 1;
            if f.len() == 10 { files.push(ChangedFile { path: f[9].to_string(), state: "UU".into() }); }
        } else if let Some(p) = rec.strip_prefix("? ") { untracked += 1; files.push(ChangedFile { path: p.to_string(), state: "??".into() }); }
    }
    (branch, upstream, ahead, behind, detached, files, untracked, conflicted)
}

#[tauri::command(async)]
pub fn git_status(window: tauri::WebviewWindow, cfg: tauri::State<Arc<Config>>, path: String) -> Result<RepoView, String> {
    super::authorized(&window)?;
    let cfg = super::docshare::viewer_config(&cfg); // allowlist.toml plus the folders shared on the Documents page
    let repo = repos(&cfg).into_iter().find(|p| p.to_string_lossy() == path).ok_or("That folder is not a repository containing an allowed path")?;
    repo_view(&repo, path, &cfg)
}

fn repo_view(repo: &Path, path: String, cfg: &Config) -> Result<RepoView, String> {
    let l = layout(repo, me())?;
    let (raw, cut) = status(&l)?;
    let (branch, upstream, ahead, behind, detached, mut files, untracked_total, conflicted) = parse_status(&raw);
    let before = files.len();
    files.retain(|f| !denied_name(&f.path, cfg));
    let hidden_by_policy = before - files.len();
    let changed_total = files.len();
    files.truncate(MAX_FILES);
    for f in &mut files { f.path = policy::redact(&f.path).chars().take(200).collect(); }
    // Exit 1 with no output is "not set"; anything else that is not a clean read turns the identity check off and says so.
    let cfg_get = |key: &str| match git(&l, &[], &["config", "--local", "--get", key]) {
        Run::Exit(0, b) => Ok(Some(String::from_utf8_lossy(&b).trim().chars().take(120).collect::<String>()).filter(|s| !s.is_empty())),
        Run::Exit(1, b) if b.is_empty() => Ok(None),
        _ => Err(()),
    };
    let (name, email) = (cfg_get("user.name"), cfg_get("user.email"));
    let cfg_failed = name.is_err() || email.is_err();
    let (local_name, local_email) = (name.ok().flatten(), email.ok().flatten().filter(|_| !cfg_failed));
    let n = format!("-n{MAX_COMMITS}");
    let log = log_out(&raw, git(&l, &[], &["log", &n, "--no-color", "--no-ext-diff", "--no-textconv", "--format=%h%x1f%an%x1f%ae%x1f%ce%x1f%as%x1f%s%x1e"]));
    let mut commits = Vec::new();
    let mut identity_mismatch = 0;
    for rec in String::from_utf8_lossy(log.as_deref().unwrap_or_default()).split('\x1e') {
        let f: Vec<&str> = rec.trim_start_matches('\n').split('\x1f').collect();
        if f.len() != 6 { continue; }
        let ok = local_email.as_deref().map_or(true, |e| f[2] == e && f[3] == e);
        if !ok { identity_mismatch += 1; }
        commits.push(CommitRow { id: f[0].chars().take(12).collect(), author: f[1].chars().take(60).collect(), date: f[4].chars().take(10).collect(),
            subject: policy::redact(f[5]).chars().take(160).collect(), identity_ok: ok });
    }
    Ok(RepoView { path, branch, upstream, ahead, behind, detached, changed: files, changed_total, hidden_by_policy, untracked_total, conflicted,
        commits, local_name, local_email, identity_mismatch,
        note: note(cut, log.is_none(), cfg_failed, "Read-only. Runs only git status, git log and three git config reads. Nothing is staged, committed, fetched or pushed.") })
}

#[derive(Serialize)]
pub struct SinceCommit { id: String, date: String, subject: String }
#[derive(Serialize)]
pub struct SessionChanges { repo: String, branch: String, files: Vec<ChangedFile>, total: usize, hidden_by_policy: usize, commits: Vec<SinceCommit>, since_s: Option<i64>, note: String }

/// Changes for a registered session's saved folder. The folder is checked the way a launch checks it (still its own
/// canonical path, no symlink swapped in) before the repository is looked up, and again afterwards: when the same
/// folder (device and inode) is no longer there, nothing read in between is returned.
pub(crate) fn saved_changes(dir: &str, cfg: &Config, since_s: Option<i64>) -> Result<SessionChanges, String> {
    let refuse = |e: String| if e.ends_with("changed") { format!("{e}; Changes are not shown") } else { e };
    let before = agent_app_sessions::saved_project_dir(dir).map_err(refuse)?;
    let r = changes_in(Path::new(dir), cfg, since_s)?;
    if agent_app_sessions::saved_project_dir(dir).map_err(refuse)? != before { return Err("Saved project directory changed; Changes are not shown".into()); }
    Ok(r)
}

/// Changes in the folder of one registered session: the repository above it (up to eight folders), the changed files now and the commits made since
/// `since_s` seconds ago (when known). Same fixed read-only git commands as the Git view; file names that match the deny names are counted, not listed.
pub(crate) fn changes_in(dir: &Path, cfg: &Config, since_s: Option<i64>) -> Result<SessionChanges, String> {
    let mut cur = std::fs::canonicalize(dir).ok();
    let mut repo = None;
    for _ in 0..9 { let Some(p) = cur else { break }; let g = p.join(".git"); if g.is_file() || g.join("HEAD").is_file() { repo = Some(p); break; } cur = p.parent().map(Path::to_path_buf); }
    let repo = repo.ok_or("This session's folder is not inside a git repository")?;
    if repo.to_str().is_none_or(|s| denied_name(s, cfg)) { return Err("This repository is not shown (its path matches a deny rule)".into()); }
    let l = layout(&repo, me())?;
    let (raw, cut) = status(&l)?;
    let (branch, _, _, _, _, mut files, _, _) = parse_status(&raw);
    let before = files.len();
    files.retain(|f| !denied_name(&f.path, cfg));
    let hidden_by_policy = before - files.len();
    let total = files.len();
    files.truncate(MAX_FILES);
    for f in &mut files { f.path = policy::redact(&f.path).chars().take(200).collect(); }
    let mut args: Vec<String> = vec!["log".into(), "-n30".into(), "--no-color".into(), "--no-ext-diff".into(), "--no-textconv".into(), "--format=%h%x1f%as%x1f%s%x1e".into()];
    match since_s { Some(s) => args.push(format!("--since={}.seconds.ago", s.max(1))), None => args[1] = "-n5".into() }
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let log = log_out(&raw, git(&l, &[], &a));
    let mut commits = Vec::new();
    for rec in String::from_utf8_lossy(log.as_deref().unwrap_or_default()).split('\x1e') {
        let f: Vec<&str> = rec.trim_start_matches('\n').split('\x1f').collect();
        if f.len() != 3 { continue; }
        commits.push(SinceCommit { id: f[0].chars().take(12).collect(), date: f[1].chars().take(10).collect(), subject: policy::redact(f[2]).chars().take(160).collect() });
    }
    Ok(SessionChanges { repo: policy::short(&repo.to_string_lossy()), branch, files, total, hidden_by_policy, commits, since_s,
        note: note(cut, log.is_none(), false, "Read-only: git status and git log only. Nothing is staged, committed or changed.") })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn parses_branch_ahead_behind_and_entries() {
        let raw = b"# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
1 .M N... 100644 100644 100644 a b src/a.rs\0\
2 R. N... 100644 100644 100644 a b R100 new.rs\0old.rs\0\
u UU N... 1 2 3 4 a b c conflict.txt\0? new file.txt\0";
        let (b, u, a, bh, d, files, untracked, conflicted) = parse_status(raw);
        assert_eq!((b.as_str(), u.as_deref(), a, bh, d, untracked, conflicted), ("main", Some("origin/main"), Some(2), Some(1), false, 1, 1));
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["src/a.rs", "new.rs", "conflict.txt", "new file.txt"]);
    }
    #[test] fn detached_head_and_no_upstream() {
        let (b, u, a, _, d, files, ..) = parse_status(b"# branch.oid abc\0# branch.head (detached)\0");
        assert_eq!((b.as_str(), u, a, d, files.len()), ("(detached)", None, None, true, 0));
    }
    #[test] fn session_changes_lists_files_and_commits_since() {
        let d = std::env::temp_dir().join(format!("av-chg-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap();
        let g = |a: &[&str]| { let s = std::process::Command::new("git").arg("-C").arg(&d).args(["-c", "user.name=t", "-c", "user.email=125844332+test@users.noreply.github.com"]).args(a).output().unwrap(); assert!(s.status.success(), "{a:?}"); };
        g(&["init", "-q", "-b", "main"]); std::fs::write(d.join("a.txt"), "1").unwrap(); g(&["add", "."]); g(&["commit", "-q", "-m", "first commit"]);
        std::fs::write(d.join("b.txt"), "2").unwrap(); std::fs::write(d.join(".env"), "SECRET=1").unwrap();
        let cfg = Config { deny: vec![".env".into()], ..Default::default() };
        let r = changes_in(&d, &cfg, Some(3600)).unwrap();
        assert_eq!(r.branch, "main"); assert_eq!(r.commits.len(), 1); assert_eq!(r.commits[0].subject, "first commit");
        let names: Vec<&str> = r.files.iter().map(|f| f.path.as_str()).collect(); assert_eq!(names, vec!["b.txt"]); assert_eq!(r.hidden_by_policy, 1);
        assert!(changes_in(&std::env::temp_dir().join("av-no-such-dir-zz"), &cfg, None).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
    fn test_repo(tag: &str) -> (PathBuf, impl Fn(&[&str]) -> String) {
        let d = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("av-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d); let _ = std::fs::remove_dir_all(d.with_extension("x")); std::fs::create_dir_all(&d).unwrap();
        let d2 = d.clone();
        let g = move |a: &[&str]| { let s = Command::new("git").arg("-C").arg(&d2).args(["-c", "user.name=t", "-c", "user.email=125844332+test@users.noreply.github.com"]).args(a).output().unwrap();
            assert!(s.status.success(), "{a:?}"); String::from_utf8(s.stdout).unwrap().trim().to_string() };
        g(&["init", "-q", "-b", "main"]); std::fs::write(d.join("a.txt"), "1").unwrap(); std::fs::write(d.join("b.txt"), "b").unwrap(); g(&["add", "."]); g(&["commit", "-q", "-m", "first"]);
        (d, g)
    }
    /// A script outside the repository that records its own run in `<tools>/<name>.ran` (a shell builtin, so the fixed child PATH does not matter).
    fn helper(tools: &Path, name: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(tools).unwrap();
        let p = tools.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n: > '{}'\nexit 1\n", tools.join(format!("{name}.ran")).display())).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.to_str().unwrap().to_string()
    }
    fn ran(tools: &Path, name: &str) -> bool { tools.join(format!("{name}.ran")).exists() }
    fn plain(d: &Path, a: &[&str]) { let _ = Command::new("git").arg("-C").arg(d).args(a).stdin(Stdio::null()).output().unwrap(); }
    fn stat_dirty(d: &Path) { std::thread::sleep(Duration::from_millis(1100)); std::fs::write(d.join("a.txt"), "3").unwrap(); let b = std::fs::read(d.join("b.txt")).unwrap(); std::fs::write(d.join("b.txt"), b).unwrap(); }

    /// The app's reads for both views: Git view (status, config, log with author/committer format) and Changes (status, log since).
    fn app_reads(d: &Path) -> (RepoView, SessionChanges) {
        (repo_view(d, d.to_string_lossy().into(), &Config::default()).expect("Git view"), changes_in(d, &Config::default(), Some(3600 * 24 * 365 * 10)).expect("Changes"))
    }
    const HELPERS: [&str; 6] = ["fsmonitor", "hook", "pager", "external", "textconv", "gpg"];

    #[test] fn hostile_repository_config_starts_no_helper() {
        let (d, g) = test_repo("hostile"); let tools = d.with_extension("x");
        // Second commit changes a.txt and is rewritten with a signature header, so `log -p` has a diff and a verifying log starts gpg.program.
        std::fs::write(d.join("a.txt"), "2").unwrap(); g(&["commit", "-qam", "second"]);
        let body = format!("tree {}\nparent {}\nauthor t <t@x> 1700000000 +0000\ncommitter t <t@x> 1700000000 +0000\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n -----END PGP SIGNATURE-----\n\nsigned\n", g(&["rev-parse", "HEAD^{tree}"]), g(&["rev-parse", "HEAD~1"]));
        let mut h = Command::new("git").arg("-C").arg(&d).args(["hash-object", "-t", "commit", "-w", "--stdin"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        std::io::Write::write_all(h.stdin.as_mut().unwrap(), body.as_bytes()).unwrap();
        let id = String::from_utf8(h.wait_with_output().unwrap().stdout).unwrap(); g(&["update-ref", "refs/heads/main", id.trim()]);
        let hooks = tools.join("hooks"); std::fs::create_dir_all(&hooks).unwrap();
        std::fs::copy(helper(&tools, "hook"), hooks.join("post-index-change")).unwrap();
        for (k, v) in [("core.fsmonitor", helper(&tools, "fsmonitor")), ("core.hooksPath", hooks.to_str().unwrap().into()), ("core.pager", helper(&tools, "pager")),
                       ("diff.external", helper(&tools, "external")), ("diff.evil.textconv", helper(&tools, "textconv")), ("gpg.program", helper(&tools, "gpg")), ("log.showSignature", "true".into())] {
            g(&["config", k, &v]);
        }
        std::fs::write(d.join(".gitattributes"), "*.txt diff=evil\n").unwrap();
        stat_dirty(&d);
        // Positive controls: each helper runs from a plain git command that reaches it.
        plain(&d, &["status", "--porcelain"]);
        assert!(ran(&tools, "fsmonitor"), "plain status runs core.fsmonitor"); assert!(ran(&tools, "hook"), "plain status writes the index and runs post-index-change");
        plain(&d, &["log", "-n1"]); assert!(ran(&tools, "gpg"), "plain log with log.showSignature runs gpg.program");
        let _ = Command::new("script").args(["-qec", &format!("git -C '{}' log -n1", d.display()), "/dev/null"]).stdin(Stdio::null()).output().unwrap();
        assert!(ran(&tools, "pager"), "plain log on a terminal runs core.pager");
        plain(&d, &["diff"]); assert!(ran(&tools, "external"), "plain diff runs diff.external");
        plain(&d, &["log", "-p", "-n1"]); assert!(ran(&tools, "textconv"), "plain log -p runs the textconv driver from .gitattributes");
        for n in HELPERS { std::fs::remove_file(tools.join(format!("{n}.ran"))).unwrap(); }
        stat_dirty(&d);
        let (v, c) = app_reads(&d);
        assert!(c.files.contains(&ChangedFile { path: "a.txt".into(), state: ".M".into() }), "{:?}", c.files);
        assert_eq!((v.commits[0].subject.as_str(), c.commits[0].subject.as_str()), ("signed", "signed"));
        for n in HELPERS { assert!(!ran(&tools, n), "{n} must not run from the app's reads"); }
        let _ = std::fs::remove_dir_all(&d); let _ = std::fs::remove_dir_all(&tools);
    }
    #[test] fn filter_drivers_are_emptied_for_status() {
        let (d, g) = test_repo("filter"); let tools = d.with_extension("x");
        std::fs::write(d.join("c.dat"), "c").unwrap(); g(&["add", "."]); g(&["commit", "-qm", "dat"]);
        for (k, v) in [("filter.pwn.clean", helper(&tools, "clean")), ("filter.pwn.smudge", helper(&tools, "smudge")), ("filter.pwp.process", helper(&tools, "process"))] { g(&["config", k, &v]); }
        std::fs::write(d.join(".gitattributes"), "*.txt filter=pwn\n*.dat filter=pwp\n").unwrap();
        stat_dirty(&d); std::fs::write(d.join("c.dat"), "d").unwrap();
        plain(&d, &["status", "--porcelain"]);
        assert!(ran(&tools, "clean") && ran(&tools, "process"), "plain status runs the clean and process filters on stat-dirty tracked files");
        for n in ["clean", "process"] { std::fs::remove_file(tools.join(format!("{n}.ran"))).unwrap(); }
        stat_dirty(&d); std::fs::write(d.join("c.dat"), "e").unwrap();
        let (_, c) = app_reads(&d);
        assert!(c.files.iter().any(|f| f.path == "a.txt") && c.files.iter().any(|f| f.path == "c.dat"), "{:?}", c.files);
        for n in ["clean", "smudge", "process"] { assert!(!ran(&tools, n), "{n} must not run"); }
        let _ = std::fs::remove_dir_all(&d); let _ = std::fs::remove_dir_all(&tools);
    }
    #[test] fn another_owner_is_refused() {
        let (d, _) = test_repo("owner");
        assert!(layout(&d, me()).is_ok());
        assert_eq!(layout(&d, me() + 1).err().as_deref(), Some(NOT_OWNED));
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn gitfile_or_commondir_outside_is_refused() {
        let (d, _) = test_repo("gitfile"); let (other, _) = test_repo("gitfile-other");
        let sub = d.join("sub"); std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join(".git"), format!("gitdir: {}\n", other.join(".git").display())).unwrap();
        assert_eq!(changes_in(&sub, &Config::default(), None).err().as_deref(), Some(OUTSIDE));
        std::fs::write(d.join(".git/commondir"), format!("{}\n", other.join(".git").display())).unwrap();
        assert_eq!(layout(&d, me()).err().as_deref(), Some(OUTSIDE));
        let _ = std::fs::remove_dir_all(&d); let _ = std::fs::remove_dir_all(&other);
    }
    #[test] fn commondir_fifo_does_not_block() {
        let (d, _) = test_repo("fifo");
        let c = std::ffi::CString::new(d.join(".git/commondir").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel(); let d2 = d.clone();
        std::thread::spawn(move || { let _ = tx.send(layout(&d2, me()).err()); });
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).expect("returns without blocking").as_deref(), Some(OUTSIDE));
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn missing_config_refuses() {
        let (d, _) = test_repo("nocfg");
        std::fs::remove_file(d.join(".git/config")).unwrap();
        assert_eq!(changes_in(&d, &Config::default(), None).err().as_deref(), Some(NO_CONFIG));
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn unreadable_config_refuses() {
        use std::os::unix::fs::PermissionsExt;
        if me() == 0 { return } // root reads any file
        let (d, _) = test_repo("unreadcfg");
        std::fs::set_permissions(d.join(".git/config"), std::fs::Permissions::from_mode(0)).unwrap();
        assert_eq!(changes_in(&d, &Config::default(), None).err().as_deref(), Some(NO_CONFIG));
        std::fs::set_permissions(d.join(".git/config"), std::fs::Permissions::from_mode(0o600)).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn config_listing_failure_refuses() {
        let (d, _) = test_repo("badcfg");
        std::fs::write(d.join(".git/config"), "[core\n\tbroken").unwrap();
        assert_eq!(changes_in(&d, &Config::default(), None).err().as_deref(), Some(CONFIG_UNREAD));
        let _ = std::fs::remove_dir_all(&d);
    }
    /// A stand-in for git run through `sh -c` (no script file, so no "text file busy" from parallel tests).
    fn sh(body: &str) -> Vec<OsString> { vec!["-c".into(), body.into()] }
    #[test] fn end_of_output_overflow_and_failure_are_distinct() {
        let path = std::env::var_os("PATH").unwrap();
        assert_eq!(run(Path::new("/bin/sh"), &path, None, &sh("printf abc; exit 3"), 1000, WAIT), Run::Exit(3, b"abc".to_vec()));
        match run(Path::new("/bin/sh"), &path, None, &sh("head -c 100000 /dev/zero"), 1000, WAIT) { Run::Overflow(b) => assert_eq!(b.len(), 1000), r => panic!("{r:?}") }
        assert_eq!(run(Path::new("/nonexistent/git"), &path, None, &[], 1000, WAIT), Run::Failed("git could not be started"));
        // A cut status list keeps whole records only and is marked incomplete.
        assert_eq!(status_out(Run::Overflow(b"? one\0? tw".to_vec())), Ok((b"? one\0".to_vec(), true)));
        assert_eq!(status_out(Run::Exit(0, b"? one\0".to_vec())), Ok((b"? one\0".to_vec(), false)));
        assert!(status_out(Run::Exit(128, Vec::new())).is_err());
    }
    #[test] fn deadline_kills_the_process_group() {
        let path = std::env::var_os("PATH").unwrap();
        let pid = std::env::temp_dir().join(format!("av-fake-pid-{}", std::process::id()));
        let gone = |pid: &Path| { let p = std::fs::read_to_string(pid).unwrap(); let stat = format!("/proc/{}/stat", p.trim());
            (0..100).any(|_| { let s = std::fs::read_to_string(&stat).unwrap_or_default(); if s.is_empty() || s.contains(") Z ") { return true } std::thread::sleep(Duration::from_millis(20)); false }) };
        for (tag, body) in [("hang", format!("sleep 30 & echo $! > '{}'; exec sleep 30", pid.display())), ("linger", format!("sleep 30 & echo $! > '{}'; exit 0", pid.display()))] {
            let t = Instant::now();
            assert_eq!(run(Path::new("/bin/sh"), &path, None, &sh(&body), 1000, Duration::from_millis(400)), Run::Failed("git timed out"), "{tag}");
            assert!(t.elapsed() < Duration::from_secs(2), "{tag}: returned at the deadline");
            assert!(gone(&pid), "{tag}: the descendant was killed with the group");
        }
    }
    #[test] fn trusted_git_search_skips_open_folders() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("av-path-{}", std::process::id())); let _ = std::fs::remove_dir_all(&base);
        let (open, closed, later) = (base.join("open"), base.join("closed"), base.join("later"));
        // A distinct real file in each folder, so the result shows which folder was chosen.
        for d in [&open, &closed, &later] {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join("git"), "#!/bin/sh\nexit 0\n").unwrap(); std::fs::set_permissions(d.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        for d in [&closed, &later] { std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755)).unwrap(); }
        let p = std::env::join_paths(["relative".into(), open.clone(), closed.clone(), later.clone()]).unwrap();
        assert_eq!(find_git(&p, None, me()).map(|g| g.exe), Some(closed.join("git")), "the open folder is skipped, the first closed one is used");
        assert_eq!(find_git(&p, Some(&closed), me()).map(|g| g.exe), Some(later.join("git")), "the current folder is skipped");
        if me() != 0 { assert!(find_git(&p, None, 0).is_none(), "the app's own search accepts only root-owned folders"); }
        assert!(!find_git(&p, None, me()).unwrap().no_lazy_fetch, "a git whose version cannot be read is treated as old");
        let _ = std::fs::remove_dir_all(&base);
    }
    #[test] fn lazy_fetch_switch_is_detected_from_the_option() {
        let path = std::env::var_os("PATH").unwrap();
        let dir = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("av-lazy-{}", std::process::id())); std::fs::create_dir_all(&dir).unwrap();
        let script = |name: &str, body: &str| { use std::os::unix::fs::PermissionsExt; let p = dir.join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap(); std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap(); p };
        let old = script("old", r#"[ "$1" = --no-lazy-fetch ] && { echo "unknown option: $1" >&2; exit 129; }; echo "git version 2.44.2""#);
        let new = script("new", r#"echo "git version 2.56.0""#);
        assert!(!honours_no_lazy_fetch(&old, &path), "a git that rejects --no-lazy-fetch is treated as old");
        assert!(honours_no_lazy_fetch(&new, &path));
        assert!(!honours_no_lazy_fetch(&script("silent", "exit 0"), &path), "no version line counts as old");
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test] fn partial_clone_listing_is_refused_only_without_the_switch() {
        let listing = b"filter.lfs.clean\0extensions.partialclone\0remote.origin.promisor\0";
        assert_eq!(listing_overrides(listing, false).err().as_deref(), Some(PARTIAL));
        let o = listing_overrides(listing, true).unwrap();
        assert!(o.contains(&"filter.lfs.clean=".to_string()) && o.len() == 8, "{o:?}");
        assert_eq!(listing_overrides(b"", false), Ok(Vec::new()));
        assert_eq!(listing_overrides(b"filter.a=b.clean\0", true).err().as_deref(), Some(CONFIG_UNREAD));
    }
    #[test] fn a_descendant_left_after_a_normal_exit_is_killed() {
        let path = std::env::var_os("PATH").unwrap();
        let pid = std::env::temp_dir().join(format!("av-fake-left-{}", std::process::id()));
        let body = format!("sleep 30 >/dev/null 2>&1 & echo $! > '{}'; printf done; exit 0", pid.display());
        assert_eq!(run(Path::new("/bin/sh"), &path, None, &sh(&body), 1000, WAIT), Run::Exit(0, b"done".to_vec()));
        let stat = format!("/proc/{}/stat", std::fs::read_to_string(&pid).unwrap().trim());
        assert!((0..100).any(|_| { let s = std::fs::read_to_string(&stat).unwrap_or_default(); if s.is_empty() || s.contains(") Z ") { return true } std::thread::sleep(Duration::from_millis(20)); false }));
        let _ = std::fs::remove_file(&pid);
    }
    /// A partial clone whose promisor remote names a program: plain git status runs it to fetch the missing HEAD tree, the app's reads do not.
    #[test] fn partial_clone_does_not_fetch_a_missing_object() {
        let (d, g) = test_repo("promisor"); let tools = d.with_extension("x");
        let tree = g(&["rev-parse", "HEAD^{tree}"]);
        for (k, v) in [("core.repositoryformatversion", "1".to_string()), ("extensions.partialClone", "origin".into()), ("remote.origin.promisor", "true".into()),
                       ("remote.origin.url", d.to_str().unwrap().into()), ("remote.origin.uploadpack", helper(&tools, "fetch")), ("protocol.file.allow", "always".into())] {
            g(&["config", k, &v]);
        }
        std::fs::remove_file(d.join(".git/objects").join(&tree[..2]).join(&tree[2..])).unwrap();
        plain(&d, &["status", "--porcelain"]);
        assert!(ran(&tools, "fetch"), "plain status fetches the missing tree through the promisor remote's upload-pack");
        std::fs::remove_file(tools.join("fetch.ran")).unwrap();
        let expected = if git_exe().unwrap().no_lazy_fetch { "git status failed" } else { PARTIAL };
        assert_eq!(changes_in(&d, &Config::default(), None).err().as_deref(), Some(expected));
        assert!(!ran(&tools, "fetch"), "the app's reads must not fetch");
        let _ = std::fs::remove_dir_all(&d); let _ = std::fs::remove_dir_all(&tools);
    }
    /// `core.worktree` in the repository config cannot point the app's status at another folder.
    #[test] fn core_worktree_does_not_move_the_read() {
        let (d, g) = test_repo("corewt"); let other = d.with_extension("x");
        std::fs::create_dir_all(&other).unwrap(); std::fs::write(other.join("elsewhere.txt"), "x").unwrap();
        g(&["config", "core.worktree", other.to_str().unwrap()]);
        let o = Command::new("git").arg("-C").arg(&d).args(STATUS).output().unwrap();
        assert!(parse_status(&o.stdout).5.iter().any(|f| f.path == "elsewhere.txt"), "plain status follows core.worktree");
        let c = changes_in(&d, &Config::default(), None).unwrap();
        assert!(c.files.is_empty(), "the app reads this work tree only: {:?}", c.files);
        let _ = std::fs::remove_dir_all(&d); let _ = std::fs::remove_dir_all(&other);
    }
    #[test] fn submodule_is_read_and_a_separate_git_dir_is_refused() {
        let (sup, g) = test_repo("super"); let (lib, _) = test_repo("sublib");
        g(&["-c", "protocol.file.allow=always", "submodule", "add", "-q", lib.to_str().unwrap(), "lib"]);
        std::fs::write(sup.join("lib/a.txt"), "in submodule").unwrap();
        let c = changes_in(&sup.join("lib"), &Config::default(), None).unwrap();
        assert_eq!(c.files, vec![ChangedFile { path: "a.txt".into(), state: ".M".into() }]);
        let sep = sup.with_extension("sep"); let store = sup.with_extension("store"); let _ = std::fs::remove_dir_all(&sep); let _ = std::fs::remove_dir_all(&store);
        let s = Command::new("git").args(["init", "-q", "--separate-git-dir"]).arg(&store).arg(&sep).output().unwrap(); assert!(s.status.success());
        assert_eq!(changes_in(&sep, &Config::default(), None).err().as_deref(), Some(OUTSIDE));
        for d in [&sup, &lib, &sep, &store] { let _ = std::fs::remove_dir_all(d); }
    }
    #[test] fn status_matches_plain_git_for_modified_sparse_filemode_and_linked_worktree() {
        let plain_files = |d: &Path| { let o = Command::new("git").arg("-C").arg(d).args(STATUS).output().unwrap(); parse_status(&o.stdout).5 };
        let (d, g) = test_repo("same");
        std::fs::write(d.join("a.txt"), "changed").unwrap();
        let c = changes_in(&d, &Config::default(), None).unwrap();
        assert_eq!(c.files, vec![ChangedFile { path: "a.txt".into(), state: ".M".into() }]); assert_eq!(c.files, plain_files(&d));
        g(&["checkout", "-q", "--", "a.txt"]);
        // core.fileMode=false: a mode change is not a change.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(d.join("b.txt"), std::fs::Permissions::from_mode(0o755)).unwrap(); g(&["config", "core.fileMode", "false"]);
        assert_eq!(changes_in(&d, &Config::default(), None).unwrap().files, plain_files(&d)); assert!(plain_files(&d).is_empty());
        // Sparse checkout: only the cone is checked out; a change inside it is listed as plain git lists it.
        std::fs::create_dir_all(d.join("in")).unwrap(); std::fs::create_dir_all(d.join("out")).unwrap();
        std::fs::write(d.join("in/x"), "x").unwrap(); std::fs::write(d.join("out/y"), "y").unwrap(); g(&["add", "."]); g(&["commit", "-qm", "dirs"]);
        g(&["sparse-checkout", "set", "in"]); std::fs::write(d.join("in/x"), "x2").unwrap();
        assert!(!d.join("out/y").exists());
        assert_eq!(changes_in(&d, &Config::default(), None).unwrap().files, plain_files(&d)); assert_eq!(plain_files(&d).len(), 1);
        g(&["sparse-checkout", "disable"]);
        // Linked worktree.
        let wt = d.with_extension("wt"); let _ = std::fs::remove_dir_all(&wt);
        g(&["worktree", "add", "-q", "-b", "side", wt.to_str().unwrap()]); std::fs::write(wt.join("w.txt"), "w").unwrap(); std::fs::write(wt.join("a.txt"), "wa").unwrap();
        let r = changes_in(&wt, &Config::default(), Some(3600)).unwrap();
        assert_eq!(r.branch, "side"); assert_eq!(r.files, plain_files(&wt)); assert_eq!(r.files.len(), 2);
        let _ = std::fs::remove_dir_all(&wt); let _ = std::fs::remove_dir_all(&d);
    }
    #[test] fn a_saved_folder_replaced_by_a_symlink_is_refused() {
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("av-swap-{}", std::process::id())); let _ = std::fs::remove_dir_all(&base);
        let (saved, other) = (base.join("saved"), base.join("other"));
        for d in [&saved, &other] {
            std::fs::create_dir_all(d).unwrap();
            let s = std::process::Command::new("git").arg("-C").arg(d).args(["init", "-q", "-b", "main"]).output().unwrap(); assert!(s.status.success());
        }
        std::fs::write(other.join("replacement.txt"), "x").unwrap();
        let cfg = Config::default();
        let dir = saved.to_str().unwrap();
        assert!(saved_changes(dir, &cfg, None).is_ok(), "the registered folder itself is read");
        std::fs::rename(&saved, base.join("moved")).unwrap();
        std::os::unix::fs::symlink(&other, &saved).unwrap();
        // Without the check, the replacement repository would be read through the saved path.
        assert!(changes_in(&saved, &cfg, None).unwrap().files.iter().any(|f| f.path == "replacement.txt"));
        let e = saved_changes(dir, &cfg, None).err().expect("refused");
        assert_eq!(e, "Saved project directory changed; Changes are not shown");
        let _ = std::fs::remove_dir_all(&base);
    }
    #[test] fn deny_names_hide_files() {
        let cfg = Config { deny: vec![".env".into(), "*.key".into()], ..Default::default() };
        assert!(denied_name("a/.env", &cfg) && denied_name("x.key", &cfg) && !denied_name("src/main.rs", &cfg));
    }
}
