//! The log: what the program did, its errors and its crashes, in one text file that people can send.
//!
//! macOS: `~/Library/Logs/Tenon/tenon.log` (also seen in Console.app), elsewhere `<data dir>/logs/tenon.log`.
//! Several processes (the window, a background server, MCP bridges) append to the same file, each line
//! carries the process id and its role. The file is rotated when it grows past 4 MB, three old ones are kept.
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;

static FILE: OnceLock<parking_lot::Mutex<std::fs::File>> = OnceLock::new();
static ROLE: OnceLock<String> = OnceLock::new();
const LIMIT: u64 = 4 << 20;

pub fn dir() -> PathBuf {
    if std::env::var("TENON_HOME").is_err() && cfg!(target_os = "macos") {
        if let Ok(h) = std::env::var("HOME") {
            return PathBuf::from(h).join("Library/Logs/Tenon");
        }
    }
    crate::engine::data_dir().join("logs")
}

pub fn path() -> PathBuf {
    dir().join("tenon.log")
}

/// Opens the log for this process. `role` says which part of Tenon this is: window, server, mcp, cli…
/// With `own_stderr`, whatever the program or the geometry kernel prints to stderr goes to the log too,
/// for processes that have no terminal (the window opened from the Finder, a background server).
pub fn init(role: &str, own_stderr: bool) {
    if FILE.get().is_some() {
        return;
    }
    let _ = ROLE.set(role.to_string());
    let d = dir();
    let _ = std::fs::create_dir_all(&d);
    let p = path();
    if std::fs::metadata(&p).is_ok_and(|m| m.len() > LIMIT) {
        for i in (1..3).rev() {
            let _ = std::fs::rename(
                d.join(format!("tenon.{i}.log")),
                d.join(format!("tenon.{}.log", i + 1)),
            );
        }
        let _ = std::fs::rename(&p, d.join("tenon.1.log"));
    }
    let Ok(f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&p)
    else {
        return;
    };
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        if own_stderr && unsafe { libc::isatty(2) } == 0 {
            unsafe { libc::dup2(f.as_raw_fd(), 2) };
        }
        crash::install(f.as_raw_fd());
    }
    #[cfg(not(unix))]
    let _ = own_stderr;
    let _ = FILE.set(parking_lot::Mutex::new(f));
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let at = info
            .location()
            .map(|l| format!(" at {}:{}", l.file(), l.line()))
            .unwrap_or_default();
        let msg = info
            .payload()
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| info.payload().downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        let th = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_string();
        write(
            "PANIC",
            &format!(
                "in thread '{th}'{at}: {msg}\n{}",
                std::backtrace::Backtrace::force_capture()
            ),
        );
        prev(info);
    }));
    if role != "cli" {
        info(&format!(
            "start Tenon {} on {} {}, args: {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::env::args().skip(1).collect::<Vec<_>>().join(" ")
        ));
    }
}

pub fn info(m: &str) {
    write("INFO", m)
}
pub fn warn(m: &str) {
    write("WARN", m)
}
pub fn error(m: &str) {
    write("ERROR", m)
}

/// One line (or a block for a crash), with time, process and role. Without `init`, warnings and errors go to stderr.
pub fn write(level: &str, m: &str) {
    let line = format!(
        "{} {:>6} {:<6} {:<5} {}\n",
        now(),
        std::process::id(),
        ROLE.get().map_or("-", |s| s.as_str()),
        level,
        m.trim_end()
    );
    match FILE.get() {
        Some(f) => {
            let _ = f.lock().write_all(line.as_bytes());
        }
        None if level != "INFO" => eprint!("{line}"),
        None => {}
    }
}

/// The last `n` lines of the log.
pub fn tail(n: usize) -> String {
    let t = std::fs::read_to_string(path()).unwrap_or_default();
    let l: Vec<&str> = t.lines().collect();
    l[l.len().saturating_sub(n)..].join("\n")
}

static CRASHED: OnceLock<Option<String>> = OnceLock::new();

/// The end of the log of the previous window when it did not close normally, as found by `window_opened`.
pub fn crashed() -> Option<String> {
    CRASHED.get().cloned().flatten()
}

/// The window leaves a mark while it is open and removes it when it closes; a mark left from a process
/// that is gone means the previous run crashed or was killed.
pub fn window_opened() {
    CRASHED.get_or_init(|| {
        let mark = dir().join("window.running");
        let old = std::fs::read_to_string(&mark).ok();
        let _ = std::fs::write(&mark, std::process::id().to_string());
        let pid: u32 = old?.trim().parse().ok()?;
        if pid == std::process::id() || alive(pid) {
            return None;
        }
        let t = std::fs::read_to_string(path()).unwrap_or_default();
        let last: Vec<&str> = t
            .lines()
            .filter(|l| l.split_whitespace().nth(2) == Some(&pid.to_string()))
            .collect();
        warn(&format!(
            "the window of the previous run (process {pid}) did not close normally"
        ));
        Some(last[last.len().saturating_sub(20)..].join("\n"))
    });
}

/// Shows the folder with the logs in the Finder (or the file manager).
pub fn reveal() {
    let d = dir();
    let _ = std::fs::create_dir_all(&d);
    let open = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    let p = path();
    let mut c = std::process::Command::new(open);
    if cfg!(target_os = "macos") && p.exists() {
        c.arg("-R").arg(&p)
    } else {
        c.arg(&d)
    };
    let _ = c.spawn();
}

pub fn window_closed() {
    let _ = std::fs::remove_file(dir().join("window.running"));
    info("the window closed normally");
}

fn alive(pid: u32) -> bool {
    #[cfg(unix)]
    return unsafe { libc::kill(pid as i32, 0) } == 0;
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

fn now() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let ms = d.subsec_millis();
    #[cfg(unix)]
    unsafe {
        let t = d.as_secs() as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        return format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{ms:03}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        );
    }
    #[cfg(not(unix))]
    {
        let s = d.as_secs();
        let (days, s) = (s / 86400, s % 86400);
        // civil date from days since 1970 (UTC)
        let z = days as i64 + 719468;
        let era = z.div_euclid(146097);
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
        format!(
            "{y:04}-{m:02}-{day:02} {:02}:{:02}:{:02}.{ms:03}Z",
            s / 3600,
            s / 60 % 60,
            s % 60
        )
    }
}

/// Crashes that are not panics (the geometry kernel is C++): the signal and the stack go to the log,
/// then the previous handler runs, so that macOS still writes its crash report.
#[cfg(unix)]
mod crash {
    use std::sync::atomic::{AtomicI32, Ordering};
    static FD: AtomicI32 = AtomicI32::new(-1);
    const SIGNALS: [libc::c_int; 5] = [
        libc::SIGSEGV,
        libc::SIGBUS,
        libc::SIGILL,
        libc::SIGFPE,
        libc::SIGABRT,
    ];
    static mut OLD: [std::mem::MaybeUninit<libc::sigaction>; 5] =
        [std::mem::MaybeUninit::uninit(); 5];

    unsafe extern "C" {
        fn backtrace(buf: *mut *mut libc::c_void, size: libc::c_int) -> libc::c_int;
        fn backtrace_symbols_fd(buf: *const *mut libc::c_void, size: libc::c_int, fd: libc::c_int);
    }

    pub fn install(fd: i32) {
        FD.store(fd, Ordering::SeqCst);
        unsafe {
            // loads the unwinder now: inside the handler nothing may be loaded
            let mut b = [std::ptr::null_mut(); 1];
            backtrace(b.as_mut_ptr(), 1);
            for (i, s) in SIGNALS.iter().enumerate() {
                let mut a: libc::sigaction = std::mem::zeroed();
                a.sa_sigaction = handler as *const () as usize;
                a.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK;
                libc::sigemptyset(&mut a.sa_mask);
                libc::sigaction(*s, &a, (&raw mut OLD[i]).cast());
            }
        }
    }

    extern "C" fn handler(sig: libc::c_int, _: *mut libc::siginfo_t, _: *mut libc::c_void) {
        let fd = FD.swap(-1, Ordering::SeqCst);
        unsafe {
            if fd >= 0 {
                let name: &[u8] = match sig {
                    libc::SIGSEGV => b"SIGSEGV (bad memory access)",
                    libc::SIGBUS => b"SIGBUS (bad memory access)",
                    libc::SIGILL => b"SIGILL (illegal instruction)",
                    libc::SIGFPE => b"SIGFPE (arithmetic error)",
                    _ => b"SIGABRT (aborted)",
                };
                let head = b"\n----- CRASH: ";
                libc::write(fd, head.as_ptr().cast(), head.len());
                libc::write(fd, name.as_ptr().cast(), name.len());
                let tail = b". Stack:\n";
                libc::write(fd, tail.as_ptr().cast(), tail.len());
                let mut b = [std::ptr::null_mut(); 64];
                let n = backtrace(b.as_mut_ptr(), 64);
                backtrace_symbols_fd(b.as_ptr(), n, fd);
                let end = b"----- end of crash\n";
                libc::write(fd, end.as_ptr().cast(), end.len());
            }
            // give the signal back to whoever had it (Rust's stack overflow message, then the system)
            if let Some(i) = SIGNALS.iter().position(|s| *s == sig) {
                libc::sigaction(sig, (&raw const OLD[i]).cast(), std::ptr::null_mut());
            }
            if sig == libc::SIGABRT {
                libc::raise(sig);
            }
        }
    }
}
