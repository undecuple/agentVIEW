//! Measurement only (`cargo test -p agent-app-sessions --release -- --ignored --nocapture live_read_latency`).
//! Twelve running fixture sessions, each with a 256 KiB Claude transcript; one thread keeps asking for the overview
//! data every 50 ms (Overview, Flow, the resume card and the notifier together) while the terminal of one session is read, as the visible tab does.
use super::*;
use std::os::unix::fs::PermissionsExt;

const FIXTURE: &str = "import os,sys,time\nprint('READY',flush=True)\nwhile True:\n time.sleep(1)\n";

fn percentile(sorted: &[Duration], p: f64) -> Duration { sorted[((sorted.len() as f64 - 1.0) * p) as usize] }

#[test]
#[ignore]
fn live_read_latency_with_twelve_sessions() {
    let dir = tempfile::Builder::new().prefix("agentview-latency-").tempdir().unwrap();
    let path = fs::canonicalize(dir.path()).unwrap();
    let python = Command::new("python3").args(["-c", "import sys;print(sys.executable)"]).output().unwrap();
    let exe = path.join("fixture-cli");
    fs::write(&exe, format!("#!{}\n{}", String::from_utf8(python.stdout).unwrap().trim(), FIXTURE)).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    let root = path.join("claude-home");
    let mut manager = SessionManager::open(&path.join("sessions"), &exe, "fixture-1").unwrap();
    let mut first = None;
    for i in 0..12 {
        let project = path.join(format!("project-{i}"));
        fs::create_dir(&project).unwrap();
        let info = manager.create(&format!("s{i}"), &project).unwrap();
        let live = manager.start(&info.id).unwrap();
        let slug: String = project.to_str().unwrap().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let folder = root.join("projects").join(slug);
        fs::create_dir_all(&folder).unwrap();
        let line = "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"".to_string() + &"x".repeat(900) + "\"}]}}\n";
        fs::write(folder.join(format!("{}.jsonl", info.id)), line.repeat(290)).unwrap();
        if first.is_none() { first = Some(live); }
    }
    let roots = UsageRoots { claude: Some(root), codex: None };
    let live = first.unwrap();
    let shared = Arc::new(Mutex::new(manager));
    let stop = Arc::new(AtomicBool::new(false));
    let (s2, st2, roots2) = (Arc::clone(&shared), Arc::clone(&stop), roots.clone());
    let overview = thread::spawn(move || {
        let mut n = 0;
        while !st2.load(Ordering::Acquire) { overview_tick(&s2, &roots2); n += 1; thread::sleep(Duration::from_millis(50)); }
        n
    });
    let mut samples = Vec::new();
    let mut offset = 0;
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until {
        let t = Instant::now();
        offset = terminal_read(&shared, &live, offset);
        samples.push(t.elapsed());
        thread::sleep(Duration::from_millis(5));
    }
    stop.store(true, Ordering::Release);
    let ticks = overview.join().unwrap();
    samples.sort();
    eprintln!("LIVE_READ_LATENCY sessions=12 reads={} overview_ticks={ticks} p50={:?} p95={:?} max={:?}",
        samples.len(), percentile(&samples, 0.5), percentile(&samples, 0.95), samples[samples.len() - 1]);
    shared.lock().unwrap().shutdown().unwrap();
}

// The manager lock covers only the roster copy and the launch check; logs and terminal bytes are read after it is released.
thread_local! { static CACHE: std::cell::RefCell<TailCache> = std::cell::RefCell::new(TailCache::default()); }
fn overview_tick(m: &Arc<Mutex<SessionManager>>, roots: &UsageRoots) {
    let probes = m.lock().unwrap().probes(roots).unwrap();
    CACHE.with(|c| { let acts = activities(&probes, &mut c.borrow_mut()); assert_eq!(acts.len(), 12); });
}
fn terminal_read(m: &Arc<Mutex<SessionManager>>, live: &SessionInfo, offset: u64) -> u64 {
    let reader = m.lock().unwrap().reader(&live.id, &live.generation).unwrap();
    reader.read(offset).unwrap().next_offset
}
