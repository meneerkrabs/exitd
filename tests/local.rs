use std::{
    fs,
    process::Command,
    thread,
    time::{Duration, Instant},
};
fn cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_exitd"))
}
#[test]
fn invalid_config() {
    for flags in [
        "--attempts 0",
        "--timeout-ms 0",
        "--oops 5",
        "--delay-ms 200 --cap-ms 100",
        "--attempts 1 --attempts 2",
    ] {
        assert_eq!(
            cmd()
                .arg("run")
                .args(flags.split_whitespace())
                .args(["--", "true"])
                .status()
                .unwrap()
                .code(),
            Some(2)
        );
    }
}
struct Dir(std::path::PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("exitd-{name}-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn run(&self, flags: &str) -> Command {
        let mut c = cmd();
        c.current_dir(&self.0)
            .arg("run")
            .args(flags.split_whitespace())
            .arg("--");
        c
    }
    fn status(&self) -> String {
        let out = cmd().current_dir(&self.0).arg("status").output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn offline_recovery() {
    let d = Dir::new("retry");
    let start = Instant::now();
    assert!(
        d.run("--delay-ms 80 --cap-ms 100")
            .args([
                "/bin/sh",
                "-c",
                "echo x >> tries; test $(wc -l < tries) -eq 3"
            ])
            .status()
            .unwrap()
            .success()
    );
    assert!(start.elapsed() >= Duration::from_millis(180));
    assert_eq!(fs::read_to_string(d.0.join("tries")).unwrap(), "x\nx\nx\n");
    assert!(d.status().contains("state=success attempt=3"));
}
#[test]
fn missing_worker() {
    let d = Dir::new("missing");
    assert_eq!(
        d.run("--attempts 2 --delay-ms 10")
            .arg("./absent")
            .status()
            .unwrap()
            .code(),
        Some(1)
    );
    assert!(d.status().contains("state=spawn_error attempt=2"));
}

#[test]
fn stubborn_worker() {
    let d = Dir::new("timeout");
    let t = Instant::now();
    assert_eq!(
        d.run("--timeout-ms 300 --grace-ms 100 --attempts 1")
            .args(["/bin/sh", "-c", "trap '' TERM; echo $$ > pid; exec sleep 3"])
            .status()
            .unwrap()
            .code(),
        Some(1)
    );
    assert!(t.elapsed() < Duration::from_secs(2));
    assert!(d.status().contains("state=timeout"));
    let pid = fs::read_to_string(d.0.join("pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
}
fn until(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(2));
        thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn graceful_shutdown() {
    let d = Dir::new("stop");
    let mut proc = d
        .run("--grace-ms 1000")
        .args([
            "/bin/sh",
            "-c",
            "trap 'touch done; exit 0' TERM; touch ready; sleep 4; wait",
        ])
        .spawn()
        .unwrap();
    until(|| d.0.join("ready").exists());
    assert!(d.status().contains("state=running"));
    assert_eq!(d.run("").arg("true").status().unwrap().code(), Some(2));
    assert_eq!(unsafe { libc::kill(proc.id() as i32, libc::SIGTERM) }, 0);
    until(|| proc.try_wait().unwrap().is_some());
    assert_eq!(proc.wait().unwrap().code(), Some(143));
    assert!(d.0.join("done").exists());
    assert!(d.status().contains("state=stopped"));
    assert!(d.run("").arg("true").status().unwrap().success());
}
#[test]
fn interrupt_delay() {
    let d = Dir::new("interrupt");
    let mut proc = d
        .run("--delay-ms 3000 --attempts 2")
        .arg("false")
        .spawn()
        .unwrap();
    until(|| fs::read_to_string(d.0.join(".exitd.status")).is_ok_and(|s| s.contains("backoff")));
    assert_eq!(unsafe { libc::kill(proc.id() as i32, libc::SIGINT) }, 0);
    until(|| proc.try_wait().unwrap().is_some());
    assert_eq!(proc.wait().unwrap().code(), Some(130));
    assert!(d.status().contains("state=stopped attempt=1"));
}
