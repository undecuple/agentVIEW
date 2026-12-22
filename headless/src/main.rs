//! agentview-headless (proof of concept): agentVIEW sessions with no window.
//!
//!   agentview-headless serve [--data-dir DIR] [--cli PATH] [--no-cap] [--agent-uid UID]   run the manager and both sockets
//!   agentview-headless agent '<json>'                                    one agent call (or use the socket directly)
//!   agentview-headless review [--watch]                                  the person approves or denies, on a terminal
//!   agentview-headless shutdown                                          stop all sessions and the server
//!
//! Sockets live in $XDG_RUNTIME_DIR/agentview-headless/ (folder 0700, sockets 0600): agent.sock and approve.sock.
//! Each connection carries one JSON line in and one JSON line out.
use agent_app_headless::{folder_problem, hidden, peer_allowed, strip_ansi, Action, Core, Sessions};
use agent_app_sessions::SessionManager;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const LINE_LIMIT: u64 = 64 * 1024;
/// A connection gets this long, in all, to send its one line; and at most this many are open on a socket at once.
const CONNECTION_DEADLINE: Duration = Duration::from_secs(10);
const MAX_CONNECTIONS: usize = 32;
/// Lines of the screen shown with typed text and key presses.
const SCREEN_LINES: usize = 12;

fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }
fn die(msg: impl std::fmt::Display) -> ! { eprintln!("agentview-headless: {msg}"); std::process::exit(1) }

/// AGENTVIEW_HEADLESS_DIR if set (needed with --agent-uid: a folder the agent's user can pass through), else a folder
/// in $XDG_RUNTIME_DIR.
fn socket_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("AGENTVIEW_HEADLESS_DIR") { return PathBuf::from(d); }
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(|| die("XDG_RUNTIME_DIR is not set"));
    base.join("agentview-headless")
}

struct Manager(SessionManager);
impl Manager {
    fn generation(&mut self, id: &str) -> Result<String, String> {
        self.0.list()?.into_iter().find(|s| s.id == id).map(|s| s.generation).ok_or_else(|| "unknown session".into())
    }
}
impl Sessions for Manager {
    fn list(&mut self) -> Result<Value, String> {
        let list = self.0.list()?;
        Ok(Value::Array(list.into_iter().map(|s| json!({"id": s.id, "label": s.label, "project_dir": s.project_dir, "status": s.status,
            "generation": s.generation, "exit_info": s.exit_info})).collect()))
    }
    fn read(&mut self, id: &str, offset: u64) -> Result<Value, String> {
        let generation = self.generation(id)?;
        let r = self.0.read(id, &generation, offset)?;
        Ok(json!({"text": strip_ansi(&r.data), "next_offset": r.next_offset, "truncated": r.truncated, "running": r.running, "status": r.status}))
    }
    fn run(&mut self, action: &Action) -> Result<Value, String> {
        match action {
            Action::Create { label, dir } => self.0.create(label, Path::new(dir)).map(|s| json!({"id": s.id, "label": s.label})),
            Action::Start { id } => self.0.start(id).map(|s| json!({"id": s.id, "status": s.status, "generation": s.generation})),
            Action::Stop { id } => { let g = self.generation(id)?; self.0.stop(id, &g).map(|s| json!({"id": s.id, "status": s.status})) },
            Action::Send { id, text } => {
                let g = self.generation(id)?;
                let n = self.0.write(id, &g, text.as_bytes())?;
                if n < text.len() { return Err(format!("only {n} of {} bytes were typed", text.len())); }
                Ok(json!({"written": n}))
            },
            Action::Remove { id } => self.0.remove(id).map(|_| json!({"removed": id})),
            Action::Key { id, key } => { let g = self.generation(id)?; self.0.write(id, &g, key.bytes()).map(|n| json!({"written": n})) },
        }
    }
    fn check(&mut self, action: &mut Action) -> Result<(), String> {
        let me = unsafe { libc::geteuid() };
        match action {
            Action::Create { dir, .. } => {
                let real = std::fs::canonicalize(&*dir).map_err(|e| format!("{dir}: {e}"))?;
                if let Some(p) = folder_problem(&real, me) { return Err(format!("refused: {p}")); }
                *dir = real.to_str().ok_or("the folder path is not UTF-8")?.to_string();
            },
            Action::Start { id } => {
                let s = self.0.list()?.into_iter().find(|s| s.id == *id).ok_or("unknown session")?;
                if let Some(p) = folder_problem(Path::new(&s.project_dir), me) { return Err(format!("refused: {p}")); }
            },
            _ => {},
        }
        Ok(())
    }
    fn screen(&mut self, id: &str) -> (String, u64) {
        let Ok(g) = self.generation(id) else { return (String::new(), 0) };
        // Read to the end of the buffer, keeping the last part.
        let (mut offset, mut tail) = (0u64, Vec::new());
        for _ in 0..256 {
            let Ok(r) = self.0.read(id, &g, offset) else { break };
            if r.data.is_empty() { break; }
            tail.extend_from_slice(&r.data);
            if tail.len() > 16384 { tail.drain(..tail.len() - 16384); }
            offset = r.next_offset;
        }
        let text = strip_ansi(&tail);
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        (lines[lines.len().saturating_sub(SCREEN_LINES)..].join("\n"), offset)
    }
    fn about(&mut self, id: &str) -> String {
        match self.0.list().ok().and_then(|l| l.into_iter().find(|s| s.id == id)) {
            Some(s) => format!("{:?} in {}", s.label, s.project_dir),
            None => "unknown session".into(),
        }
    }
}

fn peer_uid(stream: &UnixStream) -> Option<u32> {
    let mut cred = libc::ucred { pid: 0, uid: u32::MAX, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    use std::os::fd::AsRawFd;
    let rc = unsafe { libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, &mut cred as *mut _ as *mut libc::c_void, &mut len) };
    (rc == 0).then_some(cred.uid)
}

fn bind(path: &Path, mode: u32) -> UnixListener {
    if path.exists() {
        if UnixStream::connect(path).is_ok() { die(format!("{} is in use; is another server running?", path.display())); }
        let meta = std::fs::symlink_metadata(path).unwrap_or_else(|e| die(e));
        use std::os::unix::fs::FileTypeExt;
        if !meta.file_type().is_socket() { die(format!("{} exists and is not a socket", path.display())); }
        std::fs::remove_file(path).unwrap_or_else(|e| die(e));
    }
    let l = UnixListener::bind(path).unwrap_or_else(|e| die(format!("bind {}: {e}", path.display())));
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap_or_else(|e| die(e));
    l
}

/// One request line, or None if the client is too slow, too long-winded or gone.
fn read_request(stream: &UnixStream) -> Option<String> {
    let deadline = Instant::now() + CONNECTION_DEADLINE;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        stream.set_read_timeout(Some(left.max(Duration::from_millis(1)))).ok()?;
        let n = (&*stream).read(&mut chunk).ok()?;
        if n == 0 { break; }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() as u64 > LINE_LIMIT { return None; }
        if buf.contains(&b'\n') { break; }
    }
    let end = buf.iter().position(|b| *b == b'\n').unwrap_or(buf.len());
    String::from_utf8(buf[..end].to_vec()).ok()
}

fn serve_socket(listener: UnixListener, core: Arc<Mutex<Core<Manager>>>, human: bool, agent_uid: Option<u32>) {
    let open = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming().flatten() {
        let me = unsafe { libc::geteuid() };
        if !peer_uid(&stream).is_some_and(|p| peer_allowed(human, p, me, agent_uid)) { continue; }
        if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS { open.fetch_sub(1, Ordering::SeqCst); continue; }
        let (core, open2) = (Arc::clone(&core), Arc::clone(&open));
        let spawned = std::thread::Builder::new().spawn(move || {
            struct Done(Arc<AtomicUsize>);
            impl Drop for Done { fn drop(&mut self) { self.0.fetch_sub(1, Ordering::SeqCst); } }
            let _done = Done(open2);
            let _ = stream.set_write_timeout(Some(CONNECTION_DEADLINE));
            let Some(line) = read_request(&stream) else { return };
            let reply = match serde_json::from_str::<Value>(&line) {
                Err(e) => json!({"ok": false, "error": format!("not JSON: {e}")}),
                Ok(req) if human && req["op"] == "shutdown" => {
                    let mut c = core.lock().unwrap_or_else(|p| p.into_inner());
                    let r = c.sessions.0.shutdown();
                    let _ = writeln!(&stream, "{}", json!({"ok": r.is_ok(), "error": r.err()}));
                    std::process::exit(0);
                },
                Ok(req) => {
                    let mut c = core.lock().unwrap_or_else(|p| p.into_inner());
                    if human { c.human(&req, now()) } else { c.agent(&req, now()) }
                },
            };
            let _ = writeln!(&stream, "{reply}");
        });
        if spawned.is_err() { open.fetch_sub(1, Ordering::SeqCst); }
    }
}

fn find_cli(explicit: Option<String>) -> PathBuf {
    if let Some(p) = explicit { return std::fs::canonicalize(&p).unwrap_or_else(|_| die(format!("{p} not found"))); }
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        let p = dir.join("claude");
        if dir.is_absolute() && p.is_file() { return std::fs::canonicalize(p).unwrap_or_else(|e| die(e)); }
    }
    die("claude was not found on PATH; pass --cli")
}

fn serve(args: &[String]) {
    let mut data = None; let mut cli = None; let mut cap = true; let mut agent_uid: Option<u32> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--data-dir" => data = it.next().cloned(),
            "--cli" => cli = it.next().cloned(),
            "--no-cap" => cap = false,
            "--agent-uid" => agent_uid = Some(it.next().and_then(|v| v.parse().ok()).unwrap_or_else(|| die("--agent-uid needs a number"))),
            _ => die(format!("unknown option {a}")),
        }
    }
    // Its own store by default, so it never competes with the desktop app for the same sessions.
    let data = data.map(PathBuf::from).unwrap_or_else(|| {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| die("HOME is not set"));
        home.join(".local/share/agent-app-headless")
    });
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&data).unwrap_or_else(|e| die(e));
    let mut manager = SessionManager::open_unconfigured(&data.join("sessions")).unwrap_or_else(|e| die(e));
    let cli = find_cli(cli);
    let out = std::process::Command::new(&cli).arg("--version").stdin(std::process::Stdio::null()).output().unwrap_or_else(|e| die(e));
    let version = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || version.is_empty() { die("the CLI did not report a version"); }
    manager.configure_provider(agent_app_sessions::Provider::Claude, &cli, &version).unwrap_or_else(|e| die(e));
    manager.set_isolation(cap);
    let audit = std::fs::OpenOptions::new().create(true).append(true).mode(0o600).open(data.join("audit.jsonl")).unwrap_or_else(|e| die(e));
    let core = Arc::new(Mutex::new(Core::new(Manager(manager), Box::new(audit))));
    let me = unsafe { libc::geteuid() };
    if agent_uid.is_some_and(|a| a == me || a == 0) { die("--agent-uid must be another, non-root user"); }
    if agent_uid.is_some() && std::env::var_os("AGENTVIEW_HEADLESS_DIR").is_none() { die("--agent-uid needs AGENTVIEW_HEADLESS_DIR: a folder outside $XDG_RUNTIME_DIR that the agent's user can pass through"); }
    // With a separate agent user, the folder may be passed through (0711) and agent.sock opened by others (0666);
    // the peer's user ID is still checked on every connection. approve.sock stays 0600.
    let (dir_mode, agent_mode) = if agent_uid.is_some() { (0o711, 0o666) } else { (0o700, 0o600) };
    let dir = socket_dir();
    std::fs::DirBuilder::new().mode(dir_mode).create(&dir).or_else(|e| if e.kind() == std::io::ErrorKind::AlreadyExists { Ok(()) } else { Err(e) }).unwrap_or_else(|e| die(e));
    let meta = std::fs::symlink_metadata(&dir).unwrap_or_else(|e| die(e));
    use std::os::unix::fs::MetadataExt;
    if !meta.is_dir() || meta.uid() != me || meta.permissions().mode() & 0o777 != dir_mode {
        die(format!("{} must be a folder you own with mode {dir_mode:o}", dir.display()));
    }
    let agent = bind(&dir.join("agent.sock"), agent_mode);
    let approve = bind(&dir.join("approve.sock"), 0o600);
    eprintln!("agentview-headless: CLI {} ({version}); data {}; sockets in {}; agent user {}", cli.display(), data.display(), dir.display(), agent_uid.map_or("same as you".into(), |u| u.to_string()));
    let c2 = Arc::clone(&core);
    std::thread::spawn(move || serve_socket(approve, c2, true, agent_uid));
    serve_socket(agent, core, false, agent_uid);
}

/// On the person's side (`review`, `shutdown`) the client checks the server too: the socket folder must be theirs
/// and closed to others' writes, and the process on the other end must run as them. Otherwise someone else's server
/// could pose as this one. The agent's side (`agent`) may run as another user, so it is not checked there.
fn call(sock: &str, req: &Value) -> Value {
    let dir = socket_dir();
    let person = sock == "approve.sock";
    let me = unsafe { libc::geteuid() };
    use std::os::unix::fs::MetadataExt;
    if person {
        let meta = std::fs::symlink_metadata(&dir).unwrap_or_else(|e| die(format!("{}: {e}", dir.display())));
        if !meta.is_dir() || meta.uid() != me || meta.mode() & 0o022 != 0 { die(format!("{} is not a folder only you can change; not talking to it", dir.display())); }
    }
    let mut s = UnixStream::connect(dir.join(sock)).unwrap_or_else(|e| die(format!("server not reachable: {e}")));
    if person && peer_uid(&s) != Some(me) { die("the server on that socket is not running as you; not talking to it"); }
    writeln!(s, "{req}").unwrap_or_else(|e| die(e));
    let mut line = String::new();
    BufReader::new(s.take(16 * 1024 * 1024)).read_line(&mut line).unwrap_or_else(|e| die(e));
    serde_json::from_str(&line).unwrap_or_else(|e| die(format!("bad reply: {e}")))
}

/// Text for the person's terminal: line breaks kept, every other hidden character shown as `?`, so nothing from the
/// server can move the cursor, change colours or fake a prompt.
fn shown(s: &str) -> String { s.chars().map(|c| if c != '\n' && hidden(c) { '?' } else { c }).collect() }

/// One answer typed after the question. Anything typed before the question was shown is thrown away first.
fn answer(tty: &std::fs::File) -> String {
    use std::os::fd::AsRawFd;
    unsafe { libc::tcflush(tty.as_raw_fd(), libc::TCIFLUSH); }
    let mut line = Vec::new();
    let mut b = [0u8; 1];
    while let Ok(1) = (&*tty).read(&mut b) { if b[0] == b'\n' || line.len() > 64 { break; } line.push(b[0]); }
    String::from_utf8_lossy(&line).into_owned()
}

/// The person's side. Questions go to /dev/tty, so a decision needs a terminal and is not read from a pipe.
fn review(watch: bool) {
    let tty = std::fs::OpenOptions::new().read(true).write(true).open("/dev/tty").unwrap_or_else(|_| die("review needs a terminal"));
    let mut out = tty.try_clone().unwrap_or_else(|e| die(e));
    loop {
        // One request at a time, fetched just before asking, so its screen is current. The approval names the screen
        // it was given; if the screen moved on meanwhile, the server refuses and the request is shown again.
        let pending = call("approve.sock", &json!({"op": "pending"}));
        let list = pending["data"].as_array().cloned().unwrap_or_default();
        if let Some(p) = list.first() {
            if let Some(screen) = p["screen"].as_str().filter(|s| !s.is_empty()) {
                let _ = writeln!(out, "\nThe session's screen now (last lines):");
                for l in shown(screen).lines() { let _ = writeln!(out, "  : {l}"); }
            }
            if let Some(about) = p["session"].as_str().filter(|s| !s.is_empty()) { let _ = writeln!(out, "\nSession: {}", shown(about)); }
            let _ = writeln!(out, "\nRequest {}: the agent asks to {}", p["request"], shown(p["describe"].as_str().unwrap_or("")));
            if let Some(r) = p["reason"].as_str().filter(|r| !r.is_empty()) { let _ = writeln!(out, "Reason given: {}", shown(r)); }
            let _ = write!(out, "Approve? [y/N] "); let _ = out.flush();
            let answer = answer(&tty);
            let op = if answer.trim().eq_ignore_ascii_case("y") { "approve" } else { "deny" };
            let r = call("approve.sock", &json!({"op": op, "request": p["request"], "seen": p["screen_offset"]}));
            let _ = writeln!(out, "{} -> {}", op, shown(r["data"]["state"].as_str().unwrap_or(r["error"].as_str().unwrap_or("?"))));
            if let Some(e) = r["data"]["error"].as_str() { let _ = writeln!(out, "error: {}", shown(e)); }
        }
        if list.is_empty() {
            if !watch { let _ = writeln!(out, "nothing is waiting"); return; }
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => serve(&args[1..]),
        Some("agent") => {
            let req: Value = serde_json::from_str(args.get(1).map(String::as_str).unwrap_or("")).unwrap_or_else(|e| die(format!("agent needs one JSON argument: {e}")));
            println!("{}", call("agent.sock", &req));
        },
        Some("review") => review(args.get(1).map(String::as_str) == Some("--watch")),
        Some("shutdown") => println!("{}", call("approve.sock", &json!({"op": "shutdown"}))),
        _ => { eprintln!("usage: agentview-headless serve [--data-dir DIR] [--cli PATH] [--no-cap] [--agent-uid UID] | agent '<json>' | review [--watch] | shutdown"); std::process::exit(2) },
    }
}
