//! Claude plan limits, as Claude Code itself reports them to a status line script (`rate_limits.five_hour` / `.seven_day`: used percentage and reset time).
//! The person adds one line to their own status line script; it writes a tiny JSON file in this app's private signals folder. The app only READS that
//! file (symlinks refused, 4 KB cap, numbers range-checked). It never reads Claude credentials or any other Claude file and never calls any server.
//! The values are the last ones Claude Code sent, so they can be stale; the page says so.
use serde::Serialize;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

const MAX_BYTES: u64 = 4096;
const FRESH_S: i64 = 2 * 3600;

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct Window { pub pct: f64, pub resets_at: i64 }
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct Limits { pub t: i64, pub five: Option<Window>, pub seven: Option<Window> }

pub fn file() -> Result<PathBuf, String> { Ok(super::hooksignal::dir()?.join("claude-limits.json")) }
fn threshold_file() -> Result<PathBuf, String> { Ok(super::app_data_dir()?.join("limit-alert-pct")) }

fn window(v: Option<&serde_json::Value>) -> Option<Window> {
    let v = v?;
    let pct = v.get("used_percentage")?.as_f64().filter(|p| p.is_finite() && (0.0..=100.0).contains(p))?;
    let resets_at = v.get("resets_at")?.as_i64().filter(|r| *r > 0)?;
    Some(Window { pct, resets_at })
}
pub fn parse(bytes: &[u8]) -> Option<Limits> {
    let v: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let t = v.get("t")?.as_i64().filter(|t| *t > 0)?;
    let l = Limits { t, five: window(v.get("five")), seven: window(v.get("seven")) };
    (l.five.is_some() || l.seven.is_some()).then_some(l)
}
/// At most `MAX_BYTES` of a regular file. Opened with O_NONBLOCK (so a FIFO or device put in its place never blocks the open)
/// and O_NOFOLLOW (no symlink); the type is checked on the open handle, then blocking mode is restored for the read.
fn small_file(path: &std::path::Path) -> Option<Vec<u8>> {
    let mut f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC).open(path).ok()?;
    if !f.metadata().ok()?.is_file() { return None; }
    use std::os::fd::AsRawFd;
    let fd = f.as_raw_fd();
    // SAFETY: fd is the open descriptor owned by `f` for the duration of both calls.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK) } < 0 { return None; }
    let mut buf = Vec::new();
    (&mut f).take(MAX_BYTES + 1).read_to_end(&mut buf).ok()?;
    (buf.len() as u64 <= MAX_BYTES).then_some(buf)
}
pub fn read() -> Option<Limits> { parse(&small_file(&file().ok()?)?) }
/// The alert threshold in percent (1..=100), or None when off.
pub fn threshold() -> Option<u32> {
    let s = String::from_utf8(small_file(&threshold_file().ok()?)?).ok()?;
    s.trim().parse::<u32>().ok().filter(|n| (1..=100).contains(n))
}
/// Windows at or over the threshold whose data is fresh and whose reset time has not passed; each is reported once per reset time.
pub fn crossings(l: &Limits, now: i64, th: u32, sent: &mut std::collections::HashSet<(&'static str, i64)>) -> Vec<String> {
    let mut out = Vec::new();
    if now - l.t > FRESH_S { return out; }
    for (name, label, w) in [("five", "5-hour", l.five), ("seven", "7-day", l.seven)] {
        let Some(w) = w else { continue };
        if w.resets_at <= now || w.pct < th as f64 || !sent.insert((name, w.resets_at)) { continue; }
        let mins = (w.resets_at - now) / 60;
        let when = if mins >= 2880 { format!("{} days", mins / 1440) } else if mins >= 120 { format!("{} h", mins / 60) } else { format!("{} min", mins.max(1)) };
        out.push(format!("agentVIEW: Claude plan limit, {label} window at {:.0}% (resets in {when}). This is what Claude Code last reported.", w.pct));
    }
    sent.retain(|(_, r)| *r > now);
    out
}

#[derive(Serialize)]
pub struct LimitsStatus { file: String, snippet: String, exists: bool, limits: Option<Limits>, age_s: Option<i64>, threshold: Option<u32> }

/// Async, with the file work on a blocking thread: it never runs on the UI thread, whatever is at those paths.
#[tauri::command]
pub async fn claude_limits_status(window: tauri::WebviewWindow, threshold: Option<u32>) -> Result<LimitsStatus, String> {
    super::authorized(&window)?;
    tauri::async_runtime::spawn_blocking(move || status(threshold)).await.map_err(|_| "Could not read the plan limits".to_string())?
}
fn status(threshold: Option<u32>) -> Result<LimitsStatus, String> {
    if let Some(n) = threshold {
        let tf = threshold_file()?;
        if n == 0 { if std::fs::symlink_metadata(&tf).is_ok() { std::fs::remove_file(&tf).map_err(|_| "Could not save the setting")?; } }
        else if (1..=100).contains(&n) {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC).open(&tf).map_err(|_| "Could not save the setting")?;
            if !f.metadata().map_err(|_| "Could not save the setting")?.is_file() { return Err("Could not save the setting".into()); }
            f.write_all(n.to_string().as_bytes()).map_err(|_| "Could not save the setting")?;
        } else { return Err("Choose 1 to 100, or 0 to switch the alert off".into()); }
    }
    let path = file()?;
    let p = path.to_string_lossy().into_owned();
    if !super::hooksignal::snippet_safe(&p) { return Err("The signals folder path has characters the snippet cannot carry safely".into()); }
    // A unique temporary file next to the data file (mktemp: new, mode 600, never an existing path), then an atomic rename, which
    // replaces a symbolic link at the data path instead of writing through it. The subshell keeps f and t out of the person's script.
    let snippet = format!("(f=\"{p}\"; t=$(mktemp \"$f.XXXXXX\") && {{ printf '%s' \"$input\" | jq -c '{{t:(now|floor),five:.rate_limits.five_hour,seven:.rate_limits.seven_day}}' > \"$t\" && mv -f \"$t\" \"$f\" || rm -f \"$t\"; }})");
    let limits = read();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let exists = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
    Ok(LimitsStatus { file: p, snippet, exists, limits, age_s: limits.map(|l| (now - l.t).max(0)), threshold: self::threshold() })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn a_fifo_symlink_or_oversized_file_is_refused_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let good = dir.path().join("good"); std::fs::write(&good, b"{}").unwrap();
        assert_eq!(small_file(&good).as_deref(), Some(&b"{}"[..]));
        let fifo = dir.path().join("fifo"); let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        // Without O_NONBLOCK this open waits for a writer forever; the test would hang here.
        let (tx, rx) = std::sync::mpsc::channel(); let f2 = fifo.clone();
        std::thread::spawn(move || { let _ = tx.send(small_file(&f2)); });
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)).expect("opening a FIFO must not block"), None);
        let link = dir.path().join("link"); std::os::unix::fs::symlink(&good, &link).unwrap(); assert!(small_file(&link).is_none());
        let big = dir.path().join("big"); std::fs::write(&big, vec![b' '; MAX_BYTES as usize + 1]).unwrap(); assert!(small_file(&big).is_none());
    }
    #[test] fn parses_and_range_checks() {
        let l = parse(br#"{"t":1700000000,"five":{"used_percentage":12.5,"resets_at":1700003600},"seven":null}"#).unwrap();
        assert_eq!((l.five.unwrap().pct, l.seven), (12.5, None));
        for bad in [&b""[..], b"x", br#"{"t":1,"five":{"used_percentage":101,"resets_at":5}}"#, br#"{"t":1,"five":{"used_percentage":-1,"resets_at":5}}"#, br#"{"t":1,"five":null,"seven":null}"#, br#"{"five":{"used_percentage":1,"resets_at":5}}"#, br#"{"t":1,"five":{"used_percentage":"9","resets_at":5}}"#] { assert!(parse(bad).is_none(), "{}", String::from_utf8_lossy(bad)); }
    }
    #[test] fn crossing_is_reported_once_per_reset_and_ignores_stale_or_expired() {
        let mut sent = std::collections::HashSet::new();
        let l = Limits { t: 1000, five: Some(Window { pct: 40.0, resets_at: 5000 }), seven: Some(Window { pct: 85.0, resets_at: 400_000 }) };
        let m = crossings(&l, 1100, 80, &mut sent); assert_eq!(m.len(), 1); assert!(m[0].contains("7-day") && m[0].contains("85%") && m[0].contains("4 days"), "{}", m[0]);
        assert!(crossings(&l, 1200, 80, &mut sent).is_empty());
        let next = Limits { t: 2000, seven: Some(Window { pct: 90.0, resets_at: 900_000 }), ..l }; assert_eq!(crossings(&next, 2100, 80, &mut sent).len(), 1);
        assert!(crossings(&l, 1000 + FRESH_S + 5, 10, &mut std::collections::HashSet::new()).is_empty());
        assert!(crossings(&l, 6000, 10, &mut std::collections::HashSet::new()).iter().all(|s| !s.contains("5-hour")));
    }
}
