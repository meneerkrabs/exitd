use std::{collections::HashSet, env, io, process::ExitCode, time::Duration};
const HELP: &str = "exitd run [--start-after-ms N] [--heartbeat-ms N] [--attempts N] [--timeout-ms N] [--grace-ms N] [--delay-ms N] [--cap-ms N] -- PROGRAM [ARG ...]\nexitd status (in the same working directory)";
struct Config {
    start_after: Duration,
    heartbeat: Option<Duration>,
    attempts: u64,
    timeout: Duration,
    grace: Duration,
    delay: Duration,
    cap: Duration,
    argv: Vec<String>,
}
fn config(mut args: impl Iterator<Item = String>) -> io::Result<Config> {
    let mut seen = HashSet::new();
    let mut c = Config {
        start_after: Duration::ZERO,
        heartbeat: None,
        attempts: 3,
        timeout: Duration::from_secs(300),
        grace: Duration::from_secs(2),
        delay: Duration::from_millis(250),
        cap: Duration::from_secs(10),
        argv: vec![],
    };
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, HELP);
    loop {
        let key = args.next().ok_or_else(invalid)?;
        if key == "--" {
            break;
        }
        if !seen.insert(key.clone()) {
            return Err(invalid());
        }
        let n = args
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|n| (1..=86400000).contains(n))
            .ok_or_else(invalid)?;
        let d = Duration::from_millis(n);
        match key.as_str() {
            "--start-after-ms" => c.start_after = d,
            "--heartbeat-ms" => c.heartbeat = Some(d),
            "--attempts" if n <= 100 => c.attempts = n,
            "--timeout-ms" => c.timeout = d,
            "--grace-ms" if n <= 60000 => c.grace = d,
            "--delay-ms" => c.delay = d,
            "--cap-ms" => c.cap = d,
            _ => return Err(invalid()),
        }
    }
    c.argv = args.collect();
    if c.delay > c.cap || c.argv.first().is_none_or(String::is_empty) {
        return Err(invalid());
    }
    Ok(c)
}
fn execute() -> io::Result<u8> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("run") => supervise(config(args)?),
        Some("status") if args.next().is_none() => {
            print!("{}", fs::read_to_string(".exitd.status")?);
            Ok(0)
        }
        Some("--help") => {
            println!("{HELP}");
            Ok(0)
        }
        _ => Err(io::Error::other(HELP)),
    }
}
fn main() -> ExitCode {
    match execute() {
        Ok(n) => ExitCode::from(n),
        Err(e) => {
            eprintln!("exitd: {e}");
            ExitCode::from(2)
        }
    }
}
use std::{
    fs::{self, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    process::{Command, Stdio},
    thread,
    time::Instant,
};
fn publish(state: &str, attempt: u64, pid: u32, delay: Duration) -> io::Result<()> {
    let tmp = ".exitd.next";
    if let Err(e) = fs::remove_file(tmp)
        && e.kind() != io::ErrorKind::NotFound
    {
        return Err(e);
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(tmp)?;
    writeln!(
        file,
        "state={state} attempt={attempt} pid={pid} delay_ms={} supervisor={}",
        delay.as_millis(),
        std::process::id()
    )?;
    fs::rename(tmp, ".exitd.status")
}
use std::{
    os::unix::process::CommandExt,
    process::Child,
    sync::atomic::{AtomicI32, Ordering},
};
static STOP: AtomicI32 = AtomicI32::new(0);
extern "C" fn request_stop(sig: i32) {
    let _ = STOP.compare_exchange(0, sig, Ordering::Relaxed, Ordering::Relaxed);
}
fn stopping() -> bool {
    STOP.load(Ordering::Relaxed) != 0
}
fn stopped(attempt: u64) -> io::Result<u8> {
    publish("stopped", attempt, 0, Duration::ZERO)?;
    Ok(128 + STOP.load(Ordering::Relaxed) as u8)
}
fn install() -> io::Result<()> {
    // No allocation, locks or I/O in the handler. Restore waitable children
    // even when our caller ignored SIGCHLD.
    for (sig, handler) in [
        (libc::SIGCHLD, libc::SIG_DFL),
        (
            libc::SIGTERM,
            request_stop as *const () as libc::sighandler_t,
        ),
        (
            libc::SIGINT,
            request_stop as *const () as libc::sighandler_t,
        ),
    ] {
        if unsafe { libc::signal(sig, handler) } == libc::SIG_ERR {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
const TICK: Duration = Duration::from_millis(10);
// A pulse is a one-shot notification. Never open or follow a worker path.
fn take_pulse() -> io::Result<bool> {
    match fs::remove_file(".exitd.beat") {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}
struct Worker {
    child: Child,
    reaped: bool,
}
impl Worker {
    fn signal(&self, sig: i32) -> io::Result<()> {
        // The group leader is still ours and unreaped: its PID cannot be reused.
        if unsafe { libc::kill(-(self.child.id() as i32), sig) } != 0 {
            let e = io::Error::last_os_error();
            // Darwin reports EPERM for a group containing only a zombie.
            let zombie = cfg!(target_os = "macos")
                && e.raw_os_error() == Some(libc::EPERM)
                && self.exited()?;
            if !zombie && e.raw_os_error() != Some(libc::ESRCH) {
                return Err(e);
            }
        }
        Ok(())
    }
    fn exited(&self) -> io::Result<bool> {
        // WNOWAIT pins the group ID until residual children have been signalled.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            if libc::waitid(
                libc::P_PID,
                self.child.id() as libc::id_t,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            ) == 0
            {
                return Ok(info.si_pid() != 0);
            }
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                Ok(false)
            } else {
                Err(e)
            }
        }
    }
    fn monitor(mut self, c: &Config, attempt: u64) -> io::Result<&'static str> {
        let start = Instant::now();
        publish("running", attempt, self.child.id(), Duration::ZERO)?;
        let mut last = start;
        let mut unhealthy = false;
        while !self.exited()? && !stopping() && start.elapsed() < c.timeout {
            if let Some(limit) = c.heartbeat {
                if take_pulse()? {
                    last = Instant::now();
                } else if last.elapsed() >= limit {
                    unhealthy = true;
                    break;
                }
            }
            thread::sleep(TICK);
        }
        let terminating = !self.exited()?;
        if terminating {
            self.signal(libc::SIGTERM)?;
            let grace = Instant::now();
            while !self.exited()? && grace.elapsed() < c.grace {
                thread::sleep(TICK);
            }
        }
        self.signal(libc::SIGKILL)?;
        let status = self.child.wait()?;
        self.reaped = true;
        Ok(if unhealthy {
            "unhealthy"
        } else if terminating {
            "timeout"
        } else if status.success() {
            "success"
        } else {
            "failed"
        })
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.signal(libc::SIGKILL);
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
fn pause(delay: Duration) {
    let start = Instant::now();
    while !stopping() && start.elapsed() < delay {
        thread::sleep(TICK);
    }
}
fn supervise(c: Config) -> io::Result<u8> {
    install()?;
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(".exitd.lock")?;
    lock.try_lock().map_err(io::Error::from)?;
    if !c.start_after.is_zero() {
        publish("scheduled", 0, 0, c.start_after)?;
        pause(c.start_after);
    }
    let mut delay = c.delay;
    for attempt in 1..=c.attempts {
        if stopping() {
            return stopped(attempt - 1);
        }
        if c.heartbeat.is_some() {
            take_pulse()?;
        }
        let outcome = match Command::new(&c.argv[0])
            .args(&c.argv[1..])
            .process_group(0)
            .stdin(Stdio::null())
            .spawn()
        {
            Ok(child) => Worker {
                child,
                reaped: false,
            }
            .monitor(&c, attempt)?,
            Err(e) => {
                eprintln!("exitd: spawn: {e}");
                "spawn_error"
            }
        };
        if stopping() {
            return stopped(attempt);
        }
        publish(outcome, attempt, 0, Duration::ZERO)?;
        if outcome == "success" {
            return Ok(0);
        }
        if attempt < c.attempts {
            publish("backoff", attempt, 0, delay)?;
            pause(delay);
            delay = (delay * 2).min(c.cap);
        }
    }
    Ok(1)
}
