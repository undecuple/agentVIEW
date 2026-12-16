//! Linux-only PTY/process operations. No command strings or shell evaluation.
#![allow(unsafe_code)]
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

pub fn uid() -> u32 { unsafe { libc::geteuid() } }

pub fn lock(file: &File) -> io::Result<()> {
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn nonblocking(fd: &impl AsRawFd) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Open an exact relative usage file beneath a trusted provider root, refusing
/// every symlink, magic link and escape. No fallback on unsupported kernels.
pub fn usage_file(root: &std::path::Path, relative: &std::path::Path) -> io::Result<File> {
    use std::os::unix::ffi::OsStrExt;
    let root = std::ffi::CString::new(root.as_os_str().as_bytes())?;
    let relative = std::ffi::CString::new(relative.as_os_str().as_bytes())?;
    let fd = unsafe { libc::open(root.as_ptr(),libc::O_PATH|libc::O_DIRECTORY|libc::O_NOFOLLOW|libc::O_CLOEXEC) };
    if fd < 0 { return Err(io::Error::last_os_error()); }
    let directory = unsafe { File::from_raw_fd(fd) };
    #[repr(C)] struct How { flags: u64, mode: u64, resolve: u64 }
    let how = How { flags:(libc::O_RDONLY|libc::O_NONBLOCK|libc::O_CLOEXEC) as u64,mode:0,resolve:0x02|0x04|0x08 };
    let fd = unsafe { libc::syscall(libc::SYS_openat2,directory.as_raw_fd(),relative.as_ptr(),&how,std::mem::size_of::<How>()) };
    if fd < 0 { return Err(io::Error::last_os_error()); }
    Ok(unsafe { File::from_raw_fd(fd as i32) })
}

/// Stdio protocol children have their own group and die with their launching
/// thread. The synchronous bootstrap retains that thread until child cleanup.
pub fn isolate(command: &mut Command) {
    let parent = unsafe { libc::getpid() };
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() < 0 || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent { return Err(io::Error::from_raw_os_error(libc::ECHILD)); }
            Ok(())
        });
    }
}

pub fn pty(command: &mut Command) -> io::Result<File> {
    let (mut master, mut slave) = (-1, -1);
    let size = libc::winsize { ws_row: 24, ws_col: 100, ws_xpixel: 0, ws_ypixel: 0 };
    if unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null(), &size) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let master = unsafe { File::from_raw_fd(master) };
    let slave = unsafe { File::from_raw_fd(slave) };
    // openpty has no atomic CLOEXEC variant. All app-owned copies are closed on
    // exec; the slave copies are explicitly dup2'd by std::process for stdio.
    for fd in [master.as_raw_fd(), slave.as_raw_fd()] {
        if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let flags = unsafe { libc::fcntl(master.as_raw_fd(), libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    command.stdin(Stdio::from(slave.try_clone()?));
    command.stdout(Stdio::from(slave.try_clone()?));
    command.stderr(Stdio::from(slave));
    let parent = unsafe { libc::getpid() };
    // This closure performs only async-signal-safe syscalls between fork/exec.
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() < 0 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) < 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ECHILD));
            }
            Ok(())
        });
    }
    Ok(master)
}

pub fn resize(master: &File, cols: u16, rows: u16) -> io::Result<()> {
    let size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
    if unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as _, &size) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Observe exit without reaping: retain the PID until its process group has
/// been signalled, so cleanup cannot target a newly reused process-group ID.
pub fn exited(pid: u32) -> io::Result<bool> {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    if unsafe { libc::waitid(libc::P_PID, pid, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { info.si_pid() } != 0)
}

pub fn signal_group(pid: u32, signal: i32) {
    // Only call while this manager still owns the unreaped child PID.
    unsafe { libc::kill(-(pid as i32), signal); }
}

/// Fixed places for systemd-run; never looked up on PATH.
const SCOPE_RUNNERS: [&str; 3] = ["/run/current-system/sw/bin/systemd-run", "/usr/bin/systemd-run", "/bin/systemd-run"];

/// systemd-run when the user's service manager answers, checked once per app run by starting an empty scope.
/// Without it (no systemd, no user manager) sessions start directly, as before.
pub fn scope_runner() -> Option<&'static std::path::Path> {
    static RUNNER: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    RUNNER.get_or_init(|| {
        std::env::var_os("XDG_RUNTIME_DIR")?;
        let path = SCOPE_RUNNERS.iter().map(std::path::Path::new).find(|p| p.is_file())?;
        let mut child = Command::new(path).args(scope_args(None)).arg("true")
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()?;
        let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return status.success().then(|| path.to_path_buf()),
                Ok(None) if std::time::Instant::now() < end => std::thread::sleep(std::time::Duration::from_millis(20)),
                _ => { let _ = child.kill(); let _ = child.wait(); return None; },
            }
        }
    }).as_deref()
}

/// Arguments that put one session in its own transient user scope. OOMPolicy=continue: when the kernel kills one
/// process for memory, only that process ends, not the session, the other sessions or the app. With a cap, the
/// scope may use `cap` bytes of RAM and half as much swap; a process over it is killed inside its own session
/// before the whole machine runs out. systemd-run replaces itself with the CLI, so the PID, terminal and parent
/// death signal stay those of the session.
pub fn scope_args(cap: Option<u64>) -> Vec<String> {
    let mut args: Vec<String> = ["--user", "--scope", "--quiet", "--collect", "-p", "OOMPolicy=continue"].map(String::from).into();
    if let Some(bytes) = cap {
        args.extend(["-p".into(), format!("MemoryMax={bytes}"), "-p".into(), format!("MemorySwapMax={}", bytes / 2)]);
    }
    args.push("--".into());
    args
}

/// Half of physical RAM, the default per-session cap.
pub fn half_of_ram() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    let kb: u64 = text.lines().find_map(|l| l.strip_prefix("MemTotal:"))?.trim().strip_suffix("kB")?.trim().parse().ok()?;
    Some(kb * 1024 / 2)
}
