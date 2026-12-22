//! End-to-end checks using `sleep` as the "heavy" job and a made-up emergency.
use std::{
    fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

const BIN: &str = env!("CARGO_BIN_EXE_aheno");
const CALM: &str = "1 80 0 0";
const DANGER: &str = "4 5 0 0";
const HOT: &str = "1 80 0 2";

struct Lab {
    dir: PathBuf,
    agent: Child,
    guard: Option<Child>,
    secs: String,
}

/// `aheno run` with made-up vitals, so the real state of this Mac never matters.
fn run_in(dir: &PathBuf, vitals: &str) -> Command {
    fs::write(dir.join("vitals"), vitals).unwrap();
    let mut c = Command::new(BIN);
    c.arg("run").env("AHENO_HOME", dir).env("AHENO_TEST_VITALS", dir.join("vitals")).env_remove("AHENO_JOB");
    c
}
fn sh(cmd: &str) -> String {
    String::from_utf8(Command::new("sh").args(["-c", cmd]).output().unwrap().stdout).unwrap()
}
fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let t = Instant::now();
    while !ok() {
        if t.elapsed() > Duration::from_secs(10) {
            let seen = sh("ps -Ao pid,ppid,stat,lstart,args | grep -E 'sleep [0-9]|aheno' | grep -v grep");
            let logs = sh("tail -n 20 \"${TMPDIR:-/tmp}\"/aheno-*/history.log \"${TMPDIR:-/tmp}\"/aheno-*/paused 2>&1");
            panic!("timed out: {what}\n{seen}\n{logs}");
        }
        sleep(Duration::from_millis(30));
    }
}
fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("aheno-{}-{name}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}

impl Lab {
    /// A pretend agent that starts two jobs. `n` gives each test its own sleeps.
    fn new(name: &str, n: u32) -> Self {
        let dir = temp(name);
        fs::write(dir.join("vitals"), CALM).unwrap();
        let secs = format!("300.{}{n}", std::process::id());
        let script = format!("'{BIN}' run --slots 2 sleep {secs}1 & sleep 0.4; '{BIN}' run --slots 2 sleep {secs}2 & wait");
        let agent = Command::new("sh")
            .args(["-c", &script])
            .env("AHENO_HOME", &dir)
            .env_remove("AHENO_JOB")
            .env("AHENO_TEST_VITALS", dir.join("vitals"))
            .spawn()
            .unwrap();
        let lab = Self { dir, agent, guard: None, secs };
        wait_for("both jobs to start", || lab.pid(1) > 0 && lab.pid(2) > 0);
        lab
    }
    fn pid(&self, job: u32) -> i32 {
        sh(&format!("pgrep -xf 'sleep {}{job}'", self.secs)).trim().parse().unwrap_or(0)
    }
    fn paused(&self, job: u32) -> bool {
        sh(&format!("ps -o state= -p {}", self.pid(job))).starts_with('T')
    }
    fn slowed(&self, job: u32) -> bool {
        // PROC_FLAG_EXT_DARWINBG, read independently of the program under test.
        let mut b: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of_val(&b) as i32;
        let n = unsafe {
            libc::proc_pidinfo(self.pid(job), libc::PROC_PIDTBSDINFO, 0, (&mut b as *mut libc::proc_bsdinfo).cast(), size)
        };
        n == size && b.pbi_flags & 0x10000 != 0
    }
    fn set(&self, vitals: &str) {
        fs::write(self.dir.join("vitals.new"), vitals).unwrap();
        fs::rename(self.dir.join("vitals.new"), self.dir.join("vitals")).unwrap();
    }
    fn guard(&mut self, enforce: bool) {
        let mut c = Command::new(BIN);
        c.args(["guard", "--only", &self.agent.id().to_string(), "--min-mb", "0", "--min-cpu", "0"]);
        if enforce {
            c.arg("--enforce");
        }
        c.env("AHENO_HOME", &self.dir).env("AHENO_TEST_VITALS", self.dir.join("vitals")).env("AHENO_TICK_MS", "50");
        c.env("AHENO_TEST_NOTIFY", self.dir.join("notes")).env("AHENO_TEST_CPU", "91");
        self.guard = Some(c.stdout(Stdio::null()).spawn().unwrap());
    }
    fn signal_guard(&mut self, sig: &str) {
        let g = self.guard.as_mut().unwrap();
        sh(&format!("kill -{sig} {}", g.id()));
        g.wait().unwrap();
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(g) = &mut self.guard {
            let _ = g.kill();
            let _ = g.wait();
        }
        for job in [1, 2] {
            let pid = self.pid(job);
            if pid > 0 {
                sh(&format!("kill -CONT {pid}; kill {pid}"));
            }
        }
        let _ = self.agent.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn pauses_the_newest_job_then_resumes_it() {
    let mut lab = Lab::new("pause", 1);
    lab.guard(true);
    sleep(Duration::from_millis(400));
    assert!(!lab.paused(1) && !lab.paused(2), "nothing should pause while calm");
    lab.set(DANGER);
    wait_for("newest job to pause", || lab.paused(2));
    sleep(Duration::from_millis(500));
    assert!(!lab.paused(1), "the oldest job must keep running");
    lab.set(CALM);
    wait_for("job to resume", || !lab.paused(2));
}

#[test]
fn respects_jobs_another_tool_paused() {
    let mut lab = Lab::new("other", 9);
    sh(&format!("kill -STOP {}", lab.pid(1)));
    lab.guard(true);
    lab.set(DANGER);
    sleep(Duration::from_millis(900));
    assert!(!lab.paused(2), "job 2 is the only one really running");
    lab.signal_guard("TERM");
    assert!(lab.paused(1), "someone else paused job 1, so it stays paused");
}

#[test]
fn everything_resumes_when_the_guard_is_killed() {
    for (n, sig) in [(2, "KILL"), (3, "TERM"), (4, "INT")] {
        let mut lab = Lab::new(sig, n);
        lab.guard(true);
        lab.set(DANGER);
        wait_for("job to pause", || lab.paused(2));
        lab.signal_guard(sig);
        wait_for(&format!("job to resume after {sig}"), || !lab.paused(2));
    }
}

#[test]
fn heat_slows_jobs_and_a_killed_guard_restores_them() {
    for (n, sig) in [(6, ""), (7, "KILL"), (8, "TERM")] {
        let mut lab = Lab::new(&format!("heat{n}"), n);
        lab.guard(true);
        lab.set(HOT);
        wait_for("job to slow", || lab.slowed(2));
        assert!(!lab.paused(1) && !lab.slowed(1), "the oldest job keeps full speed");
        if sig.is_empty() {
            lab.set(CALM);
        } else {
            lab.signal_guard(sig);
        }
        wait_for("full speed", || !lab.slowed(1) && !lab.slowed(2) && !lab.paused(2));
    }
}

#[test]
fn watching_never_pauses() {
    let mut lab = Lab::new("watch", 5);
    lab.guard(false);
    lab.set(DANGER);
    sleep(Duration::from_millis(1200));
    assert!(!lab.paused(1) && !lab.paused(2));
}

#[test]
fn run_keeps_output_and_exit_codes() {
    let dir = temp("codes");
    let run = |cmd: &[&str]| run_in(&dir, CALM).args(cmd).output().unwrap();
    assert_eq!(run(&["sh", "-c", "exit 7"]).status.code(), Some(7));
    assert_eq!(run(&["sh", "-c", "kill -9 $$"]).status.code(), Some(137));
    assert_eq!(run(&["no-such-command-here"]).status.code(), Some(127));
    assert_eq!(run(&["--", "echo", "hi"]).stdout, b"hi\n");
    let nested = run(&[BIN, "run", "echo", "inner"]);
    assert_eq!(nested.stdout, b"inner\n");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn heavy_jobs_take_turns() {
    let dir = temp("turns");
    let log = dir.join("log");
    let job = format!("echo start >> '{0}'; sleep 0.3; echo end >> '{0}'", log.display());
    let mut all: Vec<Child> = (0..3)
        .map(|_| run_in(&dir, CALM).args(["--slots", "1", "sh", "-c", &job]).stderr(Stdio::null()).spawn().unwrap())
        .collect();
    all.iter_mut().for_each(|c| assert!(c.wait().unwrap().success()));
    assert_eq!(fs::read_to_string(log).unwrap(), "start\nend\n".repeat(3));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_low_memory_holds_a_job_back() {
    let dir = temp("hold");
    let took = |vitals: &str| {
        let t = Instant::now();
        assert!(run_in(&dir, vitals).args(["--max-wait", "2", "true"]).stderr(Stdio::null()).status().unwrap().success());
        t.elapsed()
    };
    assert!(took(HOT) < Duration::from_millis(1900), "heat must not delay a job");
    assert!(took(DANGER) >= Duration::from_secs(2), "low memory should");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notifies_once_about_each_problem() {
    let mut lab = Lab::new("notes", 10);
    lab.guard(true);
    let notes = lab.dir.join("notes");
    let read = || fs::read_to_string(&notes).unwrap_or_default();
    wait_for("the CPU note", || read().contains("CPU is at 91%: That is over your 75% cap."));
    lab.set(DANGER);
    wait_for("the memory and pause notes", || read().contains("running out of memory") && read().contains("Paused sleep"));
    lab.set(CALM);
    wait_for("job to resume", || !lab.paused(2));
    lab.set(DANGER);
    sleep(Duration::from_millis(800));
    assert_eq!(read().lines().count(), 3, "no repeats:\n{}", read());
}
