use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};
use tempfile::TempDir;

// Tests alone use a fixed synthetic executable. Production never depends on
// Python or starts a shell. The fixture opens /dev/tty to prove controlling-PTY
// semantics, reports argv/cwd and accepts bounded commands over its native TTY.
const FIXTURE: &str = r#"
import os,sys,json,termios,fcntl,struct,tty,subprocess
tty.setraw(0)
t=os.open('/dev/tty',os.O_RDWR)
if sys.argv[1]=='--resume' and os.path.exists('reject-resume'):
 print('RESUME_REJECTED',flush=True)
 sys.exit(3)
print('READY:'+json.dumps({'argv':sys.argv[1:],'cwd':os.getcwd(),'tty':os.isatty(t),'group':os.getpgrp()==os.getpid(),'term':os.environ.get('TERM'),'cgroup':open('/proc/self/cgroup').read().strip()}),flush=True)
buf=b''
while True:
 data=os.read(0,4096)
 if not data:break
 buf+=data
 while b'\n' in buf:
  line,buf=buf.split(b'\n',1)
  if line==b'size':
   rows,cols,_,_=struct.unpack('HHHH',fcntl.ioctl(t,termios.TIOCGWINSZ,b'\0'*8))
   print('SIZE:'+str(cols)+':'+str(rows),flush=True)
  elif line==b'exit3':
   sys.exit(3)
  elif line==b'flood':
   sys.stdout.write('x'*600000+'\nFLOOD_DONE\n');sys.stdout.flush()
  elif line==b'spawn':
   p=subprocess.Popen([sys.executable,'-c','import signal,time;signal.signal(signal.SIGTERM,signal.SIG_IGN);time.sleep(60)'])
   print('DESC:'+str(p.pid),flush=True)
  else:print('ECHO:'+line.decode('utf8',errors='replace'),flush=True)
"#;

struct Fixture { _dir: TempDir, dir: PathBuf, executable: PathBuf, a: PathBuf, b: PathBuf }
impl Fixture {
    fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("agentview-session-test-").tempdir().unwrap();
        let path = fs::canonicalize(dir.path()).unwrap();
        let python = Command::new("python3").args(["-c", "import sys;print(sys.executable)"]).output().unwrap();
        assert!(python.status.success());
        let executable = path.join("fixture-cli");
        fs::write(&executable, format!("#!{}\n{}", String::from_utf8(python.stdout).unwrap().trim(), FIXTURE)).unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
        let (a,b) = (path.join("project-a"),path.join("project-b"));
        fs::create_dir(&a).unwrap();fs::create_dir(&b).unwrap();
        Self { _dir:dir, dir:path, executable, a, b }
    }
    fn manager(&self) -> SessionManager { SessionManager::open(&self.dir.join("sessions"), &self.executable, "fixture-1").unwrap() }
}

fn output(manager: &mut SessionManager, info: &SessionInfo, marker: &str) -> String {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let result = manager.read(&info.id, &info.generation, 0).unwrap();
        let text = String::from_utf8_lossy(&result.data).into_owned();
        if text.contains(marker) { return text; }
        assert!(Instant::now() < until, "Missing fixture marker {marker}; bytes={}", text.len());
        thread::sleep(Duration::from_millis(10));
    }
}
fn ready(manager: &mut SessionManager, info: &SessionInfo) -> serde_json::Value {
    let text = output(manager,info,"READY:");
    let line = text.lines().find_map(|s|s.strip_prefix("READY:")).unwrap();
    serde_json::from_str(line).unwrap()
}

#[test]
fn two_projects_exact_ids_and_controlling_terminals() {
    let fixture = Fixture::new();let mut manager = fixture.manager();
    let a = manager.create("Project A",&fixture.a).unwrap();
    let b = manager.create("Project B",&fixture.b).unwrap();
    assert_ne!(a.id,b.id);
    for (record,cwd) in [(a,&fixture.a),(b,&fixture.b)] {
        assert!(!record.attempted);
        let live = manager.start(&record.id).unwrap();
        let observed = ready(&mut manager,&live);
        assert_eq!(observed["argv"],serde_json::json!(["--session-id",live.id]));
        assert_eq!(observed["cwd"],cwd.to_str().unwrap());
        assert_eq!(observed["tty"],true);assert_eq!(observed["group"],true);
        assert_eq!(observed["term"],"xterm-256color");
        manager.write(&live.id,&live.generation,b"hello\n").unwrap();
        assert!(output(&mut manager,&live,"ECHO:hello").contains("ECHO:hello"));
        manager.resize(&live.id,&live.generation,132,43).unwrap();
        manager.write(&live.id,&live.generation,b"size\n").unwrap();
        assert!(output(&mut manager,&live,"SIZE:132:43").contains("SIZE:132:43"));
    }
    assert_eq!(MAX_ACTIVE,30,"the live-session limit is 30");
    manager.set_max_active(2); // the limit check itself, without starting 30 processes
    let c=manager.create("Third",&fixture.a).unwrap();
    assert!(manager.start(&c.id).unwrap_err().contains("Live session limit reached (2 at once)"));
    // Stopped by hand: no marker. Stopped because the app closed: marked, so a resume at the next start can tell them apart.
    let first=manager.list().unwrap().into_iter().find(|s|s.label=="Project A").unwrap();
    let stopped=manager.stop(&first.id,&first.generation).unwrap();
    assert_eq!((stopped.status.as_str(),stopped.exit_info.as_deref()),("stopped",None));
    // At the limit, resuming a stopped session (as Resume all and the resume at startup do) is refused with the limit as the
    // reason, and the record keeps its saved ID and status, so it can be resumed once a slot is free.
    manager.set_max_active(1);
    let refused=manager.start(&first.id).unwrap_err();
    assert!(refused.contains("Live session limit reached (1 at once)"),"{refused}");
    let kept=manager.get(&first.id).unwrap();
    assert_eq!((kept.status.as_str(),kept.provider_session_id.as_deref()),("stopped",stopped.provider_session_id.as_deref()));
    manager.shutdown().unwrap();
    assert!(manager.list().unwrap().iter().all(|s|s.status=="stopped" || !s.attempted));
    let marks:Vec<(String,Option<String>)>=manager.list().unwrap().into_iter().filter(|s|s.attempted).map(|s|(s.label,s.exit_info)).collect();
    assert_eq!(marks,vec![("Project A".to_string(),None),("Project B".to_string(),Some(crate::CLOSED_WITH_APP.to_string()))]);
}

#[test]
fn close_marker_and_interruption_count_only_for_the_last_close() {
    let fixture=Fixture::new();let mut manager=fixture.manager();
    let crashed=manager.create("Crashed",&fixture.a).unwrap();
    let closed=manager.create("Closed",&fixture.b).unwrap();
    let c=manager.start(&crashed.id).unwrap();ready(&mut manager,&c);
    drop(manager); // a crash or reboot: found interrupted at the next start
    let mut manager=fixture.manager();
    let state=|m:&mut SessionManager,id:&str|{let s=m.get(id).unwrap();(s.status,s.exit_info)};
    assert_eq!(state(&mut manager,&crashed.id),("interrupted".into(),None));
    let d=manager.start(&closed.id).unwrap();ready(&mut manager,&d);
    manager.shutdown().unwrap();drop(manager); // run 1: "Closed" was running; "Crashed" was left alone
    let mut manager=fixture.manager();
    assert_eq!(state(&mut manager,&closed.id),("stopped".into(),Some(CLOSED_WITH_APP.into())));
    assert_eq!(state(&mut manager,&crashed.id),("stopped".into(),None),"an interruption not resumed in that run is no longer one");
    manager.shutdown().unwrap();drop(manager); // run 2: nothing started
    let mut manager=fixture.manager();
    assert_eq!(state(&mut manager,&closed.id),("stopped".into(),None),"the marker of an earlier close is cleared");
    assert!(manager.list().unwrap().iter().all(|s|s.provider_session_id.is_some()),"both stay resumable by hand");
}

#[test]
fn a_second_shutdown_keeps_the_close_marks_and_shutdown_rewrites_only_what_it_stopped() {
    let fixture=Fixture::new();let mut manager=fixture.manager();
    let kept=manager.create("Kept running",&fixture.a).unwrap();
    let ended=manager.create("Ended by itself",&fixture.b).unwrap();
    let by_hand=manager.create("Stopped by hand",&fixture.a).unwrap();
    let k=manager.start(&kept.id).unwrap();ready(&mut manager,&k);
    let e=manager.start(&ended.id).unwrap();ready(&mut manager,&e);
    let h=manager.start(&by_hand.id).unwrap();ready(&mut manager,&h);
    manager.stop(&h.id,&h.generation).unwrap();
    manager.write(&e.id,&e.generation,b"exit3\n").unwrap();
    let until=Instant::now()+Duration::from_secs(5);
    while manager.list().unwrap().iter().find(|s|s.id==ended.id).unwrap().status!="exited" {
        assert!(Instant::now()<until,"session did not exit");thread::sleep(Duration::from_millis(20));
    }
    let state=|m:&mut SessionManager,id:&str|{let s=m.get(id).unwrap();(s.status,s.exit_info)};
    manager.shutdown().unwrap();
    // A deferred close stops the sessions, then closes the window again; that second request must not undo the first close.
    manager.shutdown().unwrap();
    assert_eq!(state(&mut manager,&kept.id),("stopped".into(),Some(CLOSED_WITH_APP.into())),"the second shutdown keeps the mark");
    assert_eq!(state(&mut manager,&ended.id),("exited".into(),Some("exit 3".into())),"a session that ended by itself keeps its exit");
    assert_eq!(state(&mut manager,&by_hand.id),("stopped".into(),None),"a session stopped by hand stays unmarked");
    drop(manager);
    let mut manager=fixture.manager();
    assert_eq!(state(&mut manager,&kept.id),("stopped".into(),Some(CLOSED_WITH_APP.into())),"the next start still sees it");
    assert_eq!(state(&mut manager,&ended.id),("exited".into(),Some("exit 3".into())));
}

#[test]
fn alive_count_does_not_depend_on_recording_exits() {
    let fixture=Fixture::new();let mut manager=fixture.manager();
    let kept=manager.create("Kept running",&fixture.a).unwrap();
    let ended=manager.create("Ended by itself",&fixture.b).unwrap();
    let k=manager.start(&kept.id).unwrap();ready(&mut manager,&k);
    let e=manager.start(&ended.id).unwrap();ready(&mut manager,&e);
    // Every metadata write fails from here on, as when the database is locked or the disk refuses.
    manager.connection.execute_batch("PRAGMA query_only=1").unwrap();
    manager.write(&e.id,&e.generation,b"exit3\n").unwrap();
    // Wait for the exit without counting (the wait does not reap), so the first count below is the first to see it.
    let pid=manager.running[&e.id].child.as_ref().unwrap().id();
    let until=Instant::now()+Duration::from_secs(5);
    while !sys::exited(pid).unwrap() { assert!(Instant::now()<until,"session did not exit");thread::sleep(Duration::from_millis(20)); }
    assert_eq!(manager.alive_count(),1,"a failed exit write does not hide the session that still runs");
    assert!(manager.running_count().is_err(),"recording the exit fails while writes are refused");
    manager.connection.execute_batch("PRAGMA query_only=0").unwrap();
    assert_eq!(manager.running_count().unwrap(),1);
    manager.shutdown().unwrap();
    assert_eq!(manager.alive_count(),0);
}

#[test]
fn restart_is_idle_and_exact_resume_never_replays_input() {
    let fixture=Fixture::new();let mut manager=fixture.manager();
    let record=manager.create("Durable",&fixture.a).unwrap();
    let first=manager.start(&record.id).unwrap();ready(&mut manager,&first);
    manager.write(&first.id,&first.generation,b"NEVER_REPLAY_ME\n").unwrap();
    output(&mut manager,&first,"ECHO:NEVER_REPLAY_ME");
    drop(manager);
    let mut manager=fixture.manager();
    let saved=manager.list().unwrap().remove(0);
    assert!(saved.attempted);assert_ne!(saved.status,"running");
    assert!(manager.read(&saved.id,&saved.generation,0).unwrap().data.is_empty());
    let second=manager.start(&saved.id).unwrap();
    assert_ne!(first.generation,second.generation);
    let observed=ready(&mut manager,&second);
    assert_eq!(observed["argv"],serde_json::json!(["--resume",first.id]));
    assert!(!output(&mut manager,&second,"READY:").contains("NEVER_REPLAY_ME"));
    assert!(manager.write(&first.id,&first.generation,b"stale\n").is_err());
    assert!(manager.read(&first.id,&first.generation,0).is_err());
    assert!(manager.resize(&first.id,&first.generation,80,24).is_err());
    assert!(manager.stop(&first.id,&first.generation).is_err());
    manager.stop(&second.id,&second.generation).unwrap();
}

#[test]
fn rejected_resume_exits_without_new_conversation_fallback() {
    let fixture=Fixture::new();let mut manager=fixture.manager();
    let record=manager.create("Reject recovery",&fixture.a).unwrap();
    let first=manager.start(&record.id).unwrap();ready(&mut manager,&first);
    manager.stop(&first.id,&first.generation).unwrap();
    fs::write(fixture.a.join("reject-resume"),"").unwrap();
    let second=manager.start(&record.id).unwrap();
    let text=output(&mut manager,&second,"RESUME_REJECTED");
    assert!(!text.contains("READY:"));
    let until=Instant::now()+Duration::from_secs(15);
    while manager.list().unwrap()[0].status=="running" {
        assert!(Instant::now()<until);thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(manager.list().unwrap().len(),1);
    assert_eq!(manager.list().unwrap()[0].status,"exited");
}

#[test]
fn bounded_ring_discards_old_output_and_metadata_has_no_transcript() {
    let fixture=Fixture::new();let mut manager=fixture.manager();
    let record=manager.create("Bounded",&fixture.a).unwrap();
    let live=manager.start(&record.id).unwrap();ready(&mut manager,&live);
    manager.write(&live.id,&live.generation,b"flood\n").unwrap();
    let until=Instant::now()+Duration::from_secs(5);
    loop {
        let r=manager.read(&live.id,&live.generation,0).unwrap();
        if r.start_offset>300000 { break; }
        assert!(Instant::now()<until);thread::sleep(Duration::from_millis(10));
    }
    let first=manager.read(&live.id,&live.generation,0).unwrap();
    assert!(first.truncated);assert!(first.data.len()<=READ_BYTES);
    let mut offset=first.next_offset;let mut bytes=first.data;
    let until=Instant::now()+Duration::from_secs(5);
    while !bytes.ends_with(b"FLOOD_DONE\n") {
        let r=manager.read(&live.id,&live.generation,offset).unwrap();
        offset=r.next_offset;
        assert!(r.data.len()<=READ_BYTES);
        bytes.extend(r.data);
        assert!(Instant::now()<until,"Flood fixture did not finish");
        thread::sleep(Duration::from_millis(10));
    }
    manager.stop(&live.id,&live.generation).unwrap();
    let stored=fs::read(fixture.dir.join("sessions/sessions.sqlite3")).unwrap();
    assert!(!stored.windows(128).any(|s|s==[b'x';128]));
}

#[test]
fn storage_lock_symlinks_permissions_and_future_schema_are_refused() {
    let fixture=Fixture::new();let manager=fixture.manager();
    assert!(SessionManager::open(&fixture.dir.join("sessions"),&fixture.executable,"fixture-1").is_err());
    let lock = fixture.dir.join("sessions/manager.lock");
    let attempted = Command::new("python3").args(["-c", "import fcntl,sys; f=open(sys.argv[1],'r+'); fcntl.flock(f,fcntl.LOCK_EX|fcntl.LOCK_NB)"])
        .arg(lock).output().unwrap();
    assert!(!attempted.status.success(), "A second process acquired the active manager lease");
    drop(manager);
    let link=fixture.dir.join("linked");symlink(fixture.dir.join("sessions"),&link).unwrap();
    assert!(SessionManager::open(&link,&fixture.executable,"fixture-1").is_err());
    let path=fixture.dir.join("sessions/sessions.sqlite3");
    let c=Connection::open(&path).unwrap();c.execute_batch("PRAGMA user_version=99").unwrap();drop(c);
    assert!(SessionManager::open(&fixture.dir.join("sessions"),&fixture.executable,"fixture-1").is_err());
    let c=Connection::open(&path).unwrap();assert_eq!(c.query_row("PRAGMA user_version",[],|r|r.get::<_,i64>(0)).unwrap(),99);
    let public=fixture.dir.join("public");fs::create_dir(&public).unwrap();
    fs::set_permissions(&public,fs::Permissions::from_mode(0o755)).unwrap();
    assert!(SessionManager::open(&public,&fixture.executable,"fixture-1").is_err());
}

#[test]
fn transient_dispatch_thread_does_not_own_provider_lifetime() {
    let fixture=Fixture::new();let manager=fixture.manager();
    let project=fixture.a.clone();
    let (mut manager,live)=thread::spawn(move || {
        let mut manager=manager;
        let info=manager.create("Dispatch lifetime",&project).unwrap();
        let live=manager.start(&info.id).unwrap();
        (manager,live)
    }).join().unwrap();
    thread::sleep(Duration::from_millis(100));
    ready(&mut manager,&live);
    assert!(manager.read(&live.id,&live.generation,0).unwrap().running);
    manager.write(&live.id,&live.generation,b"after-dispatch-exit\n").unwrap();
    output(&mut manager,&live,"ECHO:after-dispatch-exit");
}

#[test]
fn post_exec_storage_failure_stops_owned_process() {
    let fixture=Fixture::new();let mut manager=fixture.manager();
    let info=manager.create("Storage failure",&fixture.a).unwrap();
    manager.connection.execute_batch("CREATE TRIGGER fail_running BEFORE UPDATE OF status ON sessions
        WHEN NEW.status='running' BEGIN SELECT RAISE(FAIL,'synthetic state write failure'); END;").unwrap();
    assert!(manager.start(&info.id).unwrap_err().contains("owned process was stopped"));
    assert!(manager.running.get(&info.id).unwrap().child.is_none());
    assert_eq!(manager.list().unwrap()[0].status,"launch_failed");
    assert!(manager.list().unwrap()[0].attempted);
}

#[test]
fn manager_crash_helper() {
    let Some(directory)=std::env::var_os("AGENTVIEW_SESSION_TEST_HELPER_DIR") else{return;};
    let executable=PathBuf::from(std::env::var_os("AGENTVIEW_SESSION_TEST_HELPER_EXE").unwrap());
    let project=PathBuf::from(std::env::var_os("AGENTVIEW_SESSION_TEST_HELPER_PROJECT").unwrap());
    let mut manager=SessionManager::open(&PathBuf::from(&directory).join("sessions"),&executable,"fixture-1").unwrap();
    let record=manager.create("Parent death",&project).unwrap();
    let live=manager.start(&record.id).unwrap();ready(&mut manager,&live);
    let pid=manager.running[&live.id].child.as_ref().unwrap().id();
    let directory=PathBuf::from(directory);
    fs::write(directory.join("helper-child.pid.tmp"),pid.to_string()).unwrap();
    fs::rename(directory.join("helper-child.pid.tmp"),directory.join("helper-child.pid")).unwrap();
    thread::sleep(Duration::from_secs(60));
}

#[test]
fn abrupt_manager_process_death_kills_provider_leader() {
    let fixture=Fixture::new();
    let mut helper=Command::new(std::env::current_exe().unwrap())
        .args(["--exact","tests::manager_crash_helper","--test-threads=1"])
        .env("AGENTVIEW_SESSION_TEST_HELPER_DIR",&fixture.dir)
        .env("AGENTVIEW_SESSION_TEST_HELPER_EXE",&fixture.executable)
        .env("AGENTVIEW_SESSION_TEST_HELPER_PROJECT",&fixture.a)
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let until=Instant::now()+Duration::from_secs(5);
    let path=fixture.dir.join("helper-child.pid");
    while !path.exists() {
        if Instant::now()>=until || helper.try_wait().unwrap().is_some() {
            let _=helper.kill();let _=helper.wait();panic!("Manager helper failed to launch fixture");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let pid:u32=fs::read_to_string(path).unwrap().parse().unwrap();
    helper.kill().unwrap();helper.wait().unwrap();
    let until=Instant::now()+Duration::from_secs(15);
    loop {
        let stat=fs::read_to_string(format!("/proc/{pid}/stat"));
        if stat.is_err() || stat.unwrap().split_whitespace().nth(2)==Some("Z"){break;}
        assert!(Instant::now()<until,"Provider leader survived app process death");
        thread::sleep(Duration::from_millis(10));
    }
    // Metadata remains recoverable, without launching anything automatically.
    let mut manager=fixture.manager();
    assert_eq!(manager.list().unwrap()[0].status,"interrupted");
}

#[test]
fn spawn_failure_is_durable_and_recipe_or_version_changes_refuse_resume() {
    let fixture=Fixture::new();
    fs::write(&fixture.executable,"#!/missing-agentview-test-interpreter\n").unwrap();
    let mut manager=fixture.manager();
    let record=manager.create("Exec failure",&fixture.a).unwrap();
    assert!(manager.start(&record.id).unwrap_err().contains("--resume"));
    let info=manager.list().unwrap().remove(0);
    assert!(info.attempted);assert_eq!(info.status,"launch_failed");
    drop(manager);
    let mut changed=SessionManager::open(&fixture.dir.join("sessions"),&fixture.executable,"fixture-2").unwrap();
    assert!(changed.start(&record.id).unwrap_err().contains("changed"));
}

#[test]
fn follow_updates_adopts_the_inspected_cli_and_resumes_the_same_id() {
    let fixture=Fixture::new();
    let mut manager=fixture.manager();
    let record=manager.create("Updated CLI",&fixture.a).unwrap();
    let live=manager.start(&record.id).unwrap();ready(&mut manager,&live);
    manager.stop(&live.id,&live.generation).unwrap();
    drop(manager);
    let saved_version=|m:&mut SessionManager|m.list().unwrap().into_iter().find(|s|s.id==record.id).unwrap().version;
    // No inspected CLI: refuses whatever the setting says.
    let mut bare=SessionManager::open_unconfigured(&fixture.dir.join("sessions")).unwrap();
    assert!(bare.start_with(&record.id,true).unwrap_err().contains("Inspect"));
    drop(bare);
    let mut updated=SessionManager::open(&fixture.dir.join("sessions"),&fixture.executable,"fixture-2").unwrap();
    // Setting off: the strict refusal, record untouched.
    assert!(updated.start(&record.id).unwrap_err().contains("changed"));
    assert!(updated.start_with(&record.id,false).unwrap_err().contains("changed"));
    assert_eq!(saved_version(&mut updated),"fixture-1");
    // Setting on, project folder missing: refuses and the record is not changed.
    let moved=fixture.dir.join("moved-a");fs::rename(&fixture.a,&moved).unwrap();
    assert!(updated.start_with(&record.id,true).unwrap_err().contains("project directory"));
    assert_eq!(saved_version(&mut updated),"fixture-1");
    fs::rename(&moved,&fixture.a).unwrap();
    // Setting on, launch recipe changed: still refuses, record not changed.
    updated.connection.execute("UPDATE sessions SET recipe='older-recipe' WHERE id=?1",[&record.id]).unwrap();
    assert!(updated.start_with(&record.id,true).unwrap_err().contains("changed"));
    assert_eq!(saved_version(&mut updated),"fixture-1");
    updated.connection.execute("UPDATE sessions SET recipe=?1 WHERE id=?2",[RECIPE,&record.id]).unwrap();
    // Setting on, only the CLI changed: adopts the inspected one and resumes the same ID.
    let live=updated.start_with(&record.id,true).unwrap();
    assert_eq!(live.version,"fixture-2");assert_eq!(live.id,record.id);
    let observed=ready(&mut updated,&live);
    assert_eq!(observed["argv"],serde_json::json!(["--resume",record.id]));
    updated.shutdown().unwrap();
}

#[test]
fn scope_arguments_keep_the_process_and_cap_ram_and_swap() {
    assert_eq!(sys::scope_args(None), ["--user","--scope","--quiet","--collect","-p","OOMPolicy=continue","--"]);
    assert_eq!(sys::scope_args(Some(8<<30)), ["--user","--scope","--quiet","--collect","-p","OOMPolicy=continue",
        "-p","MemoryMax=8589934592","-p","MemorySwapMax=4294967296","--"]);
    assert!(sys::half_of_ram().is_some_and(|b| b > 0));
}

/// Needs a systemd user manager; skipped (with a note) where there is none, such as CI containers.
#[test]
fn an_isolated_session_runs_in_its_own_scope_with_the_same_terminal_and_stop() {
    let Some(_) = sys::scope_runner() else { eprintln!("no systemd user manager; scope test skipped"); return; };
    let fixture=Fixture::new();let mut manager=fixture.manager();
    let own=fs::read_to_string("/proc/self/cgroup").unwrap();
    for cap in [true,false] {
        manager.set_isolation(cap);
        let record=manager.create("Scoped",&fixture.a).unwrap();
        let live=manager.start(&record.id).unwrap();
        let seen=ready(&mut manager,&live);
        assert_eq!(seen["argv"],serde_json::json!(["--session-id",live.id]));
        assert_eq!((seen["tty"].as_bool(),seen["group"].as_bool()),(Some(true),Some(true)));
        let cgroup=seen["cgroup"].as_str().unwrap().to_string();
        assert!(cgroup.ends_with(".scope")&&cgroup!=own.trim(),"{cgroup}");
        let unit=cgroup.rsplit('/').next().unwrap();
        let shown=Command::new(sys::scope_runner().unwrap().with_file_name("systemctl"))
            .args(["--user","show","-p","OOMPolicy,MemoryMax",unit]).output().unwrap();
        let shown=String::from_utf8(shown.stdout).unwrap();
        assert!(shown.contains("OOMPolicy=continue"),"{shown}");
        let max=if cap {format!("MemoryMax={}",sys::half_of_ram().unwrap())} else {"MemoryMax=infinity".into()};
        assert!(shown.contains(&max),"{shown}");
        manager.write(&live.id,&live.generation,b"hello\n").unwrap();
        output(&mut manager,&live,"ECHO:hello");
        assert_eq!(manager.stop(&live.id,&live.generation).unwrap().status,"stopped");
    }
}

#[test]
fn stop_cleans_descendants_and_releases_store_after_drop() {
    let fixture=Fixture::new();let mut manager=fixture.manager();
    let record=manager.create("Cleanup",&fixture.a).unwrap();
    let live=manager.start(&record.id).unwrap();ready(&mut manager,&live);
    manager.write(&live.id,&live.generation,b"spawn\n").unwrap();
    let text=output(&mut manager,&live,"DESC:");
    let pid:u32=text.lines().find_map(|s|s.strip_prefix("DESC:")).unwrap().parse().unwrap();
    manager.stop(&live.id,&live.generation).unwrap();
    let until=Instant::now()+Duration::from_secs(15);
    loop {
        let stat=fs::read_to_string(format!("/proc/{pid}/stat"));
        if stat.is_err() || stat.unwrap().split_whitespace().nth(2)==Some("Z"){break;}
        assert!(Instant::now()<until,"Descendant still running after group stop");thread::sleep(Duration::from_millis(10));
    }
    drop(manager);drop(fixture.manager());
}

#[test]
fn input_bounds_unknown_ids_and_project_changes_fail_closed() {
    let fixture=Fixture::new();let mut manager=fixture.manager();
    assert!(manager.create("bad\nlabel",&fixture.a).is_err());
    assert!(manager.start("not-a-session").is_err());
    let record=manager.create("Bounds",&fixture.a).unwrap();
    let live=manager.start(&record.id).unwrap();ready(&mut manager,&live);
    assert!(manager.write(&live.id,&live.generation,&vec![0;WRITE_BYTES+1]).is_err());
    assert!(manager.resize(&live.id,&live.generation,0,0).is_err());
    assert!(manager.read(&live.id,&live.generation,u64::MAX).is_err());
    manager.stop(&live.id,&live.generation).unwrap();
    fs::rename(&fixture.a,fixture.dir.join("old-project")).unwrap();
    symlink(&fixture.b,&fixture.a).unwrap();
    assert!(manager.start(&record.id).is_err());
}

#[test]
fn display_names_are_clear_and_bounded() {
    assert_eq!(display_name("coordinator", "/x/demo", Provider::Claude), "demo · coordinator · Claude");
    assert_eq!(display_name("Demo coordinator", "/x/demo", Provider::Codex), "Demo coordinator · Codex");
    assert_eq!(display_name("a\u{7}b", "", Provider::Claude), "ab · Claude");
    assert!(display_name(&"x".repeat(100), "/x/p", Provider::Claude).chars().count() <= 80);
}

#[test]
fn remote_control_and_name_reach_the_cli_only_when_enabled_and_supported() {
    let fixture = Fixture::new();let mut manager = fixture.manager();
    let info = manager.create("coordinator",&fixture.a).unwrap();
    assert!(!info.remote_control);
    assert_eq!(info.display_name, "project-a · coordinator · Claude");
    manager.set_capabilities(Provider::Claude, true, false);
    // Unsupported CLI: Remote Control is refused at start, nothing launches.
    manager.set_remote_control(&info.id, true).unwrap();
    assert!(manager.start(&info.id).is_err());
    manager.set_capabilities(Provider::Claude, true, true);
    let live = manager.start(&info.id).unwrap();
    let argv = ready(&mut manager,&live)["argv"].clone();
    let args: Vec<String> = argv.as_array().unwrap().iter().map(|v|v.as_str().unwrap().to_string()).collect();
    assert!(args.windows(2).any(|w| w == ["--name", "project-a · coordinator · Claude"]));
    assert!(args.windows(2).any(|w| w == ["--remote-control", "project-a · coordinator · Claude"]));
    // Running sessions cannot be renamed or have Remote Control changed.
    assert!(manager.rename(&info.id,"other").is_err());
    assert!(manager.set_remote_control(&info.id,false).is_err());
    manager.stop(&info.id,&live.generation).unwrap();
    let renamed = manager.rename(&info.id,"  lead  ").unwrap();
    assert_eq!(renamed.display_name, "project-a · lead · Claude");
    assert!(manager.rename(&info.id,"bad\nname").is_err());
    assert!(!manager.set_remote_control(&info.id,false).unwrap().remote_control);
    // Removing forgets only the app's record: refused while running, the project folder stays, a second removal is an error.
    let again = manager.start(&info.id).unwrap();
    ready(&mut manager,&again);
    assert!(manager.remove(&info.id).is_err(), "a running session cannot be removed");
    manager.stop(&info.id,&again.generation).unwrap();
    manager.remove(&info.id).unwrap();
    assert!(manager.list().unwrap().iter().all(|x| x.id != info.id));
    assert!(fixture.a.is_dir(), "the project folder is untouched");
    assert!(manager.remove(&info.id).is_err());
}

#[test]
fn latest_tool_reads_only_a_safe_name() {
    let log = concat!(
        "{\"type\":\"assistant\",\"timestamp\":\"2026-11-24T10:00:00Z\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"Read\",\"input\":{\"path\":\"/secret\"}}]}}\n",
        "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"private prompt\"}]}}\n",
        "{\"type\":\"assistant\",\"timestamp\":\"2026-11-24T10:00:05Z\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"x\"},{\"type\":\"tool_use\",\"name\":\"Bash\",\"input\":{}}]}}\n",
        "not json\n");
    assert_eq!(crate::activity::latest_tool(log), Some(("Bash".into(), Some("2026-11-24T10:00:05Z".into()))));
    let bad = "{\"message\":{\"content\":[{\"type\":\"tool_use\",\"name\":\"rm -rf /; echo\"}]}}\n";
    assert_eq!(crate::activity::latest_tool(bad), None);
    assert_eq!(crate::activity::latest_tool("{\"message\":{\"content\":\"plain\"}}\n"), None);
}

#[test]
fn exit_status_is_kept_until_the_next_start_and_stop_all_stops_everything() {
    let fixture = Fixture::new();let mut manager = fixture.manager();
    let a = manager.create("Exit test",&fixture.a).unwrap();
    let live = manager.start(&a.id).unwrap();
    ready(&mut manager,&live);
    manager.write(&live.id,&live.generation,b"exit3\n").unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    let info = loop {
        let info = manager.list().unwrap().into_iter().find(|s| s.id==a.id).unwrap();
        if info.status=="exited" { break info; }
        assert!(Instant::now() < until, "session did not exit");
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(info.exit_info.as_deref(), Some("exit 3"));
    assert!(info.exit_at.is_some());
    assert_eq!(manager.stop_all().unwrap(), 0);
    let again = manager.start(&a.id).unwrap();
    assert!(again.exit_info.is_none(), "a new start clears the last exit");
    ready(&mut manager,&again);
    assert_eq!(manager.stop_all().unwrap(), 1);
    assert_eq!(manager.get(&a.id).unwrap().status, "stopped");
}

// Remembered inspection: restored only when the same file is unchanged; any difference asks again.
fn remember(fixture: &Fixture) -> String {
    let mut m = fixture.manager();
    let identity = tool_identity(&fixture.executable).unwrap();
    let sha = file_sha256(&fixture.executable).unwrap();
    assert!(m.remember_tool(Provider::Claude, &identity, &sha).unwrap());
    assert!(!m.remember_tool(Provider::Claude, "other-identity", &sha).unwrap(), "a record is kept only for the identity that was hashed");
    sha
}
fn pending(fixture: &Fixture) -> (SessionManager, RememberedTool) {
    let m = SessionManager::open_unconfigured(&fixture.dir.join("sessions")).unwrap();
    let mut p = m.remembered_pending().unwrap(); assert_eq!(p.len(), 1);
    (m, p.remove(0))
}

#[test]
fn remembered_inspection_restores_when_the_file_is_unchanged() {
    let fixture = Fixture::new(); let sha = remember(&fixture);
    let (mut m, r) = pending(&fixture);
    assert!(m.tool_statuses().is_empty(), "nothing is configured before the restore");
    assert_eq!(quick_check(&r), Ok(()));
    m.adopt_remembered(&r, &file_sha256(&r.executable).unwrap()).unwrap();
    assert_eq!(sha, file_sha256(&r.executable).unwrap());
    let st = m.tool_statuses(); assert_eq!(st.len(), 1);
    assert!(st[0].remembered && st[0].version == "fixture-1" && st[0].changed.is_none());
    assert!(m.remembered_pending().unwrap().is_empty(), "a configured provider is not restored again");
    // The restored tool really works: a registered session starts with it.
    let rec = m.create("Remembered", &fixture.a).unwrap();
    let live = m.start(&rec.id).unwrap(); output(&mut m, &live, "READY:"); m.shutdown().unwrap();
}

#[test]
fn remembered_inspection_refuses_a_changed_file() {
    let fixture = Fixture::new(); remember(&fixture);
    // Same content written again: the identity (modification time) changes.
    std::thread::sleep(Duration::from_millis(20));
    let body = fs::read(&fixture.executable).unwrap(); fs::write(&fixture.executable, &body).unwrap();
    let (mut m, r) = pending(&fixture);
    assert_eq!(quick_check(&r), Err("the file changed".to_string()));
    assert!(m.adopt_remembered(&r, &file_sha256(&r.executable).unwrap()).is_err());
    assert!(m.tool_statuses().is_empty());
}

#[test]
fn remembered_inspection_refuses_changed_contents() {
    let fixture = Fixture::new(); remember(&fixture);
    let (mut m, r) = pending(&fixture);
    let wrong = "0".repeat(64);
    assert_eq!(m.adopt_remembered(&r, &wrong), Err("the file contents changed".to_string()));
    assert!(m.tool_statuses().is_empty());
}

#[test]
fn remembered_inspection_refuses_a_symlink_a_writable_file_and_a_missing_file() {
    let fixture = Fixture::new(); remember(&fixture);
    let (_, r) = pending(&fixture);
    let moved = fixture.dir.join("moved-cli");
    fs::rename(&fixture.executable, &moved).unwrap();
    assert_eq!(quick_check(&r), Err("no longer found".to_string()));
    symlink(&moved, &fixture.executable).unwrap();
    assert_eq!(quick_check(&r), Err("the path is now a link".to_string()));
    assert!(file_sha256(&fixture.executable).is_err(), "hashing never follows a link");
    fs::remove_file(&fixture.executable).unwrap(); fs::rename(&moved, &fixture.executable).unwrap();
    fs::set_permissions(&fixture.executable, fs::Permissions::from_mode(0o720)).unwrap();
    assert_eq!(quick_check(&r), Err("the file is writable by others".to_string()));
    fs::set_permissions(&fixture.executable, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(quick_check(&r), Ok(()));
}

#[test]
fn remembered_inspection_refuses_a_tampered_row_and_an_oversized_file() {
    // A row written by something other than Inspect (the store has no signature) is caught by the hash check.
    let fixture = Fixture::new(); let sha = remember(&fixture);
    { let m = fixture.manager(); m.connection.execute("UPDATE reviewed_tools SET sha256=?1", params!["a".repeat(64)]).unwrap(); }
    let (mut m, r) = pending(&fixture);
    assert_eq!(quick_check(&r), Ok(()), "path, identity and modes still match");
    assert_eq!(m.adopt_remembered(&r, &sha), Err("the file contents changed".to_string()));
    assert!(m.tool_statuses().is_empty());
    // A file over the cap is never hashed, so it is never restored.
    let big = fixture.dir.join("big-cli");
    let f = fs::File::create(&big).unwrap(); f.set_len(MAX_HASH_BYTES + 1).unwrap(); drop(f);
    assert_eq!(file_sha256(&big), Err("The CLI file is too large to verify".to_string()));
}

#[test]
fn remembered_inspection_allows_an_owner_writable_file_but_refuses_unsafe_folders() {
    let fixture = Fixture::new(); remember(&fixture);
    let (_, r) = pending(&fixture);
    // Owner-writable is allowed: a CLI installed in your own home is normally writable by you.
    fs::set_permissions(&fixture.executable, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(quick_check(&r), Ok(()));
    // A folder that group or others can write to could have the file swapped: refused.
    fs::set_permissions(&fixture.dir, fs::Permissions::from_mode(0o770)).unwrap();
    assert_eq!(quick_check(&r), Err("its folder is writable by others".to_string()));
    fs::set_permissions(&fixture.dir, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(quick_check(&r), Ok(()));
    // The same file reached through a symlinked parent folder is refused, even when the row names that path.
    let real = fixture.dir.join("real"); fs::create_dir(&real).unwrap();
    let cli = real.join("cli"); fs::copy(&fixture.executable, &cli).unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let link = fixture.dir.join("link"); symlink(&real, &link).unwrap();
    let through = link.join("cli");
    { let m = fixture.manager(); m.connection.execute("UPDATE reviewed_tools SET executable=?1, identity=?2, sha256=?3",
        params![through.to_string_lossy(), tool_identity(&cli).unwrap(), file_sha256(&cli).unwrap()]).unwrap(); }
    let (_, r) = pending(&fixture);
    assert_eq!(quick_check(&r), Err("the path now resolves elsewhere".to_string()));
}

#[test]
fn a_restored_tool_is_verified_before_start_and_forget_deletes_it() {
    let fixture = Fixture::new(); let sha = remember(&fixture);
    let (mut m, r) = pending(&fixture);
    m.adopt_remembered(&r, &sha).unwrap();
    let a = m.create("A", &fixture.a).unwrap();
    let t = m.restored_target(&a.id).unwrap().expect("a restored tool is re-hashed before start");
    assert_eq!((t.executable.as_path(), t.sha256.as_str()), (fixture.executable.as_path(), sha.as_str()));
    m.drop_restored(Provider::Claude);
    assert!(m.tool_statuses().is_empty(), "a mismatch drops the restored tool");
    assert!(m.start(&a.id).is_err(), "and the start asks for Inspect");
    m.adopt_remembered(&r, &sha).unwrap();
    assert!(m.forget_tool(Provider::Claude).unwrap());
    assert!(m.tool_statuses().is_empty() && m.remembered_pending().unwrap().is_empty());
    assert!(!m.forget_tool(Provider::Claude).unwrap(), "nothing left to forget");
    // A tool inspected in this run is not a restored one and is never dropped by a restore mismatch.
    drop(m); let mut m = fixture.manager();
    assert!(m.restored_target(&a.id).unwrap().is_none());
    m.drop_restored(Provider::Claude); assert_eq!(m.tool_statuses().len(), 1);
}

#[test]
fn a_store_without_the_remembered_table_gains_it_on_open() {
    let fixture = Fixture::new();
    { let m = fixture.manager(); m.connection.execute_batch("DROP TABLE reviewed_tools;").unwrap(); }
    let m = SessionManager::open_unconfigured(&fixture.dir.join("sessions")).unwrap();
    assert!(m.remembered_pending().unwrap().is_empty());
    drop(m); remember(&fixture);
    assert_eq!(pending(&fixture).1.version, "fixture-1");
}

#[test]
fn an_adopted_conversation_is_resumed_and_an_unrecorded_change_is_refused() {
    let fixture=Fixture::new();
    let mut manager=fixture.manager();
    let record=manager.create("Follow",&fixture.a).unwrap();
    let live=manager.start(&record.id).unwrap();ready(&mut manager,&live);
    manager.stop(&live.id,&live.generation).unwrap();
    let other="44444444-4444-4444-8444-444444444444";
    assert!(manager.adopt_conversation(&record.id,"55555555-5555-4555-8555-555555555555",other,"chosen").unwrap_err().contains("changed meanwhile"));
    assert!(manager.adopt_conversation(&record.id,&record.id,"not-a-uuid","chosen").is_err());
    let adopted=manager.adopt_conversation(&record.id,&record.id,other,"chosen").unwrap();
    assert_eq!(adopted.provider_session_id.as_deref(),Some(other));assert_eq!(adopted.id,record.id);
    let history=manager.follow_history().unwrap();
    assert_eq!(history.len(),1);assert_eq!(history[0].1.old_id,record.id);assert_eq!(history[0].1.new_id,other);
    let live=manager.start(&record.id).unwrap();
    let observed=ready(&mut manager,&live);
    assert_eq!(observed["argv"],serde_json::json!(["--resume",other]));
    manager.stop(&live.id,&live.generation).unwrap();
    // A saved ID changed without a recorded follow is still refused.
    manager.connection.execute("UPDATE sessions SET provider_session_id='66666666-6666-4666-8666-666666666666' WHERE id=?1",[&record.id]).unwrap();
    assert!(manager.start(&record.id).unwrap_err().contains("does not match"));
    // A taken ID cannot be adopted by a second session.
    let second=manager.create("Second",&fixture.b).unwrap();
    let s2=manager.start(&second.id).unwrap();ready(&mut manager,&s2);manager.stop(&s2.id,&s2.generation).unwrap();
    assert!(manager.adopt_conversation(&second.id,&second.id,"66666666-6666-4666-8666-666666666666","chosen").unwrap_err().contains("already saved"));
    // Follow targets: only attempted Claude sessions, with the other sessions' IDs marked taken.
    let targets=manager.follow_targets().unwrap();
    assert_eq!(targets.len(),2);assert!(targets.iter().all(|t|t.started.is_none()&&!t.shared));
    assert!(targets.iter().find(|t|t.app_session_id==second.id).unwrap().taken.iter().any(|x|x=="66666666-6666-4666-8666-666666666666"));
    // Removing the session removes its follow records.
    manager.remove(&record.id).unwrap();assert!(manager.follow_history().unwrap().is_empty());
    manager.shutdown().unwrap();
}

#[test]
fn follow_guard_undo_and_rollback() {
    let fixture=Fixture::new();
    let mut manager=fixture.manager();
    let record=manager.create("Guard",&fixture.a).unwrap();
    let live=manager.start(&record.id).unwrap();ready(&mut manager,&live);
    manager.stop(&live.id,&live.generation).unwrap();
    let (b,c)=("77777777-7777-4777-8777-777777777777","88888888-8888-4888-8888-888888888888");
    // An automatic switch needs the session running.
    assert!(manager.adopt_conversation(&record.id,&record.id,b,"auto").unwrap_err().contains("no longer running"));
    // A switch whose UPDATE matches no row is rolled back: no follow record.
    assert!(manager.switch(&record.id,"99999999-9999-4999-8999-999999999999",b,"auto").unwrap_err().contains("nothing was switched"));
    assert!(manager.follow_history().unwrap().is_empty());
    assert_eq!(manager.get(&record.id).unwrap().provider_session_id.as_deref(),Some(record.id.as_str()));
    // Chain app id -> b -> c. Starting (as Resume all does) accepts only the latest followed ID.
    manager.adopt_conversation(&record.id,&record.id,b,"chosen").unwrap();
    manager.adopt_conversation(&record.id,b,c,"chosen").unwrap();
    let live=manager.start(&record.id).unwrap();
    assert_eq!(ready(&mut manager,&live)["argv"],serde_json::json!(["--resume",c]));
    manager.stop(&live.id,&live.generation).unwrap();
    manager.connection.execute("UPDATE sessions SET provider_session_id=?2 WHERE id=?1",params![&record.id,b]).unwrap();
    assert!(manager.start(&record.id).unwrap_err().contains("does not match"),"an older followed ID is refused");
    manager.connection.execute("UPDATE sessions SET provider_session_id=?2 WHERE id=?1",params![&record.id,c]).unwrap();
    // Undo goes back one step at a time, and the restored ID is accepted at start.
    assert!(manager.undo_follow(&record.id,c,&record.id).unwrap_err().contains("not the one shown"));
    assert_eq!(manager.undo_follow(&record.id,c,b).unwrap().provider_session_id.as_deref(),Some(b));
    assert_eq!(manager.follow_targets().unwrap()[0].declined,vec![c.to_string()],"the undone conversation is declined");
    let live=manager.start(&record.id).unwrap();
    assert_eq!(ready(&mut manager,&live)["argv"],serde_json::json!(["--resume",b]));
    manager.stop(&live.id,&live.generation).unwrap();
    assert_eq!(manager.undo_follow(&record.id,b,&record.id).unwrap().provider_session_id.as_deref(),Some(record.id.as_str()));
    assert!(manager.undo_follow(&record.id,&record.id,&record.id).is_err(),"nothing earlier than the app ID");
    let live=manager.start(&record.id).unwrap();
    assert_eq!(ready(&mut manager,&live)["argv"],serde_json::json!(["--resume",record.id]));
    manager.shutdown().unwrap();
}

#[test]
fn probes_mark_where_output_after_the_last_input_begins_and_when_the_launch_started() {
    let fixture = Fixture::new();let mut manager = fixture.manager();
    let record = manager.create("Marked",&fixture.a).unwrap();
    let live = manager.start(&record.id).unwrap();
    ready(&mut manager,&live);
    let roots = UsageRoots { claude: None, codex: None };
    let probe = manager.probes(&roots).unwrap().into_iter().find(|p|p.info.id==live.id).unwrap();
    let (tail, mark) = probe.pty_tail_marked(1 << 20);
    assert_eq!(mark, 0, "no input yet");
    assert!(String::from_utf8_lossy(&tail).contains("READY:"));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    assert!(probe.started_at.is_some_and(|t| t <= now && now - t < 60), "launch time of this process");
    manager.write(&live.id,&live.generation,b"\x1b[I\x1b[O").unwrap();
    assert_eq!(manager.probes(&roots).unwrap().into_iter().find(|p|p.info.id==live.id).unwrap().pty_tail_marked(1 << 20).1, 0, "focus reports are not input");
    manager.write(&live.id,&live.generation,b"after-mark\n").unwrap();
    output(&mut manager,&live,"after-mark");
    let probe = manager.probes(&roots).unwrap().into_iter().find(|p|p.info.id==live.id).unwrap();
    let (tail, mark) = probe.pty_tail_marked(1 << 20);
    assert!(mark > 0 && mark <= tail.len());
    assert!(!String::from_utf8_lossy(&tail[..mark]).contains("after-mark"), "the echo comes after the input");
    assert!(String::from_utf8_lossy(&tail[mark..]).contains("after-mark"));
    let (short, m2) = probe.pty_tail_marked(8);
    assert!(short.len() <= 8 && m2 == 0, "input before the returned bytes");
    manager.shutdown().unwrap();
    let probe = manager.probes(&roots).unwrap().into_iter().find(|p|p.info.id==live.id).unwrap();
    assert_eq!(probe.started_at, None, "only while it runs");
}
