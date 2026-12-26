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
const WARM: &str = "1 80 0 1";
const HOT: &str = "1 80 0 2";
/// The fifth number is the CPU use.
const IDLE: &str = "1 80 0 0 20";
const BUSY: &str = "1 80 0 0 90";

struct Lab {
    dir: PathBuf,
    agent: Child,
    guard: Option<Child>,
    secs: String,
}

fn info(pid: i32) -> Option<libc::proc_bsdinfo> {
    let mut b: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of_val(&b) as i32;
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&mut b as *mut libc::proc_bsdinfo).cast(), size) };
    (n == size).then_some(b)
}
fn start_of(pid: i32) -> u64 {
    info(pid).map_or(0, |b| b.pbi_start_tvsec * 1_000_000 + b.pbi_start_tvusec)
}
/// PROC_FLAG_EXT_DARWINBG, read independently of the program under test.
fn is_slowed(pid: i32) -> bool {
    info(pid).is_some_and(|b| b.pbi_flags & 0x10000 != 0)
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
        if t.elapsed() > Duration::from_secs(30) {
            let seen = sh("ps -Ao pid,ppid,stat,lstart,args | grep -E 'sleep [0-9]|aheno' | grep -v grep");
            let logs = sh("tail -n 20 \"${TMPDIR:-/tmp}\"/aheno-*/history.log \"${TMPDIR:-/tmp}\"/aheno-*/paused 2>&1");
            panic!("timed out: {what}\n{seen}\n{logs}");
        }
        sleep(Duration::from_millis(30));
    }
}
/// A test that hangs must fail with its name, and not keep everything waiting.
struct Limit(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Limit {
    fn start() -> Self {
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (seen, test) = (done.clone(), std::thread::current().name().unwrap_or("a test").to_string());
        let seconds = std::env::var("AHENO_TEST_LIMIT").ok().and_then(|s| s.parse().ok()).unwrap_or(240);
        std::thread::spawn(move || {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(seconds) {
                sleep(Duration::from_millis(500));
                if seen.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
            }
            let _ = std::io::Write::write_fmt(
                &mut std::io::stderr(),
                format_args!("\n{test} did not end within {seconds} seconds\n"),
            );
            // Everything this test run started, children first.
            let me = std::process::id();
            sh(&format!(
                "end() {{ for p in $(pgrep -P $1); do [ $p = $$ ] || end $p; done; [ $1 = {me} ] || kill $1; }}; end {me} 2>/dev/null"
            ));
            std::process::exit(101);
        });
        Self(done)
    }
}

impl Drop for Limit {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn temp(name: &str) -> PathBuf {
    // Ends together with the thread of the test.
    thread_local!(static LIMIT: Limit = Limit::start());
    LIMIT.with(|_| ());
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
        let one = format!("until pgrep -xf 'sleep {secs}1' > /dev/null; do sleep 0.05; done; sleep 0.1");
        let script = format!("'{BIN}' run --slots 2 sleep {secs}1 & {one}; '{BIN}' run --slots 2 sleep {secs}2 & wait");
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
        is_slowed(self.pid(job))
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
    let job = lab.pid(1);
    assert!(job > 0, "0 would stop this test and everything around it");
    sh(&format!("kill -STOP {job}"));
    lab.guard(true);
    lab.set(DANGER);
    sleep(Duration::from_millis(900));
    assert!(!lab.paused(2), "job 2 is the only one really running");
    lab.signal_guard("TERM");
    assert!(lab.paused(1), "someone else paused job 1, so it stays paused");
}

/// As on a real Mac, where such a job took the place of the last one for a moment, again and again.
#[test]
fn a_job_that_another_tool_lets_run_now_and_then_is_not_ours() {
    let mut lab = Lab::new("theirs", 18);
    let job = lab.pid(1);
    assert!(job > 0, "0 would stop this test and everything around it");
    lab.guard(true);
    sh(&format!("kill -STOP {job}"));
    sleep(Duration::from_millis(500));
    lab.set(DANGER);
    sh(&format!("kill -CONT {job}"));
    sleep(Duration::from_millis(900));
    assert!(!lab.paused(2), "job 2 is the last one we manage, so it keeps running");
    assert!(!lab.paused(1), "and the other tool decides about job 1");
}

/// The dashboard writes the job into a file, and the guard does the rest.
#[test]
fn a_job_you_paused_stays_paused_until_you_say_so() {
    let mut lab = Lab::new("byhand", 20);
    lab.guard(true);
    let file = lab.dir.join("by-hand");
    let id = |pid: i32| {
        let started = sh(&format!("ps -o pid= -p {pid}"));
        assert!(!started.trim().is_empty());
        let log = fs::read_to_string(lab.dir.join("paused")).unwrap_or_default();
        log.lines().find(|l| l.starts_with(&format!("{pid} "))).map(String::from)
    };
    // Its start time is part of its name, and the guard writes that down when it pauses it.
    lab.set(DANGER);
    wait_for("job to pause", || lab.paused(2));
    let job = lab.pid(2);
    let mut name = None;
    wait_for("its name", || {
        name = id(job);
        name.is_some()
    });
    fs::write(&file, name.unwrap() + "\n").unwrap();
    sleep(Duration::from_millis(400));
    lab.set(CALM);
    sleep(Duration::from_millis(1500));
    assert!(lab.paused(2) && !lab.paused(1), "calm does not change what you decided");
    fs::write(&file, "").unwrap();
    wait_for("job to go on", || !lab.paused(2));
    let log = fs::read_to_string(lab.dir.join("history.log")).unwrap();
    assert!(log.contains(", as you asked"), "{log}");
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
        lab.set(WARM);
        wait_for("job to slow", || lab.slowed(2));
        wait_for("the oldest to slow too, or it never gets cool", || lab.slowed(1));
        lab.set(HOT);
        sleep(Duration::from_millis(300));
        assert!(!lab.paused(1), "one job always goes on");
        if sig.is_empty() {
            lab.set(CALM);
        } else {
            lab.signal_guard(sig);
        }
        wait_for("full speed", || !lab.slowed(1) && !lab.slowed(2) && !lab.paused(2));
    }
}

/// The CPU makes room in memory for a big job, and that heat counts for nobody.
#[test]
fn the_biggest_job_rests_while_memory_heats_the_mac() {
    let mut lab = Lab::new("squeeze", 24);
    lab.guard(true);
    // A cool Mac may do that as much as it likes.
    lab.set("1 80 0 0 30 99999 10 0 999 0 2000");
    for _ in 0..30 {
        assert!(!lab.paused(1) && !lab.paused(2));
        sleep(Duration::from_millis(30));
    }
    lab.set("1 80 0 1 30 99999 10 0 999 0 2000");
    for _ in 0..2 {
        wait_for("a rest", || lab.paused(1) || lab.paused(2));
        wait_for("work", || !lab.paused(1) && !lab.paused(2));
    }
    let log = fs::read_to_string(lab.dir.join("history.log")).unwrap();
    assert!(log.contains("making room in memory"), "{log}");
    lab.set(CALM);
    wait_for("full speed", || !lab.slowed(1) && !lab.slowed(2));
    assert!(!lab.paused(1) && !lab.paused(2));
}

/// Slower cores do nothing about a job that works on the graphics chip.
#[test]
fn a_job_on_the_graphics_chip_rests_in_between_while_the_mac_is_hot() {
    for (n, sig) in [(21, ""), (22, "KILL"), (23, "TERM")] {
        let mut lab = Lab::new(&format!("graphics{n}"), n);
        lab.guard(true);
        lab.set("1 80 0 2 30 99999 10 0 999 60");
        for _ in 0..3 {
            wait_for("a rest", || lab.paused(1) && lab.paused(2));
            wait_for("work", || !lab.paused(1) && !lab.paused(2));
        }
        assert!(lab.slowed(1) && lab.slowed(2));
        // To others it is slowed, also in the middle of a rest.
        wait_for("a rest", || lab.paused(2));
        let held = fs::read_to_string(lab.dir.join("held")).unwrap();
        assert!(held.contains("rests for a few seconds") && !held.contains("\"paused\":true"), "{held}");
        if sig.is_empty() {
            lab.set(CALM);
            wait_for("full speed", || !lab.slowed(1) && !lab.slowed(2));
        } else {
            wait_for("a rest", || lab.paused(1));
            lab.signal_guard(sig);
            wait_for("full speed", || !lab.slowed(1) && !lab.slowed(2));
        }
        for _ in 0..20 {
            assert!(!lab.paused(1) && !lab.paused(2), "it goes on for good");
            sleep(Duration::from_millis(50));
        }
        let log = fs::read_to_string(lab.dir.join("history.log")).unwrap();
        assert_eq!(log.matches("cooling down").count(), 1, "said once, not for every rest:\n{log}");
    }
}

#[test]
fn a_long_load_is_eased_before_it_gets_warm() {
    let mut lab = Lab::new("ease", 19);
    lab.guard(true);
    lab.set("1 80 0 0 50 99999 100");
    wait_for("the newest to ease", || lab.slowed(2));
    wait_for("the oldest to ease too", || lab.slowed(1));
    assert!(!lab.paused(1) && !lab.paused(2));
    lab.set("1 80 0 0 20 99999 0");
    wait_for("full speed", || !lab.slowed(1) && !lab.slowed(2));
    let log = fs::read_to_string(lab.dir.join("history.log")).unwrap();
    assert_eq!(log.matches("easing off").count(), 1, "said once, not for every step:\n{log}");
    // Heat teaches it to allow less.
    lab.set(WARM);
    wait_for("a lower limit", || fs::read_to_string(lab.dir.join("budget")).is_ok_and(|b| b.trim() != "75"));
}

#[test]
fn jobs_make_room_while_you_use_the_mac() {
    let mut lab = Lab::new("share", 16);
    lab.guard(true);
    // Busy cores alone are fine.
    lab.set("1 80 0 0 95 99999 100 0 1");
    sleep(Duration::from_millis(400));
    assert!(!lab.slowed(2));
    // With some swapping too, and a key pressed a second ago.
    lab.set("1 80 0 0 95 99999 100 20 1");
    wait_for("the newest to move over", || lab.slowed(2));
    wait_for("the oldest to follow", || lab.slowed(1));
    let log = fs::read_to_string(lab.dir.join("history.log")).unwrap();
    assert!(log.contains(&format!("starting with sleep (pid {}", lab.pid(2))), "the newest goes first:\n{log}");
    assert!(!lab.paused(1) && !lab.paused(2));
    // Low memory still pauses the newest.
    lab.set("4 5 0 0 60 99999 100 0 1");
    wait_for("the newest to pause too", || lab.paused(2));
    wait_for("the last one too, as you are there", || lab.paused(1));
    // Memory is only tight now, because both paused. Nothing hurries back.
    lab.set("2 40 0 0 40 99999 10 0 1");
    for _ in 0..30 {
        assert!(lab.paused(1) || lab.paused(2), "both came back at once");
        sleep(Duration::from_millis(100));
    }
    lab.set("1 80 0 0 60 99999 10 0 400");
    wait_for("full speed once you left", || !lab.slowed(1) && !lab.slowed(2));
}

#[test]
fn constant_swapping_slows_and_only_low_memory_pauses() {
    let mut lab = Lab::new("churn", 17);
    lab.guard(true);
    lab.set("2 35 7000 0 40 99999 0 80");
    wait_for("the newest to slow", || lab.slowed(2));
    sleep(Duration::from_secs(3));
    assert!(!lab.paused(1) && !lab.paused(2), "a busy disk is no reason to stop anything");
    lab.set("2 12 7000 0 40 99999 0 80");
    wait_for("the newest to pause", || lab.paused(2));
    assert!(!lab.paused(1), "one job always goes on");
    lab.set(CALM);
    wait_for("job to go on at full speed", || !lab.paused(2) && !lab.slowed(2));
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
fn a_command_runs_even_if_we_cannot_write() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp("readonly");
    fs::write(dir.join("vitals"), CALM).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let out = run_in(&dir, CALM).args(["echo", "hi"]).output().unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!((out.status.code(), out.stdout.as_slice()), (Some(0), &b"hi\n"[..]));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not waiting for a turn"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_job_that_runs_for_hours_gives_up_its_turn() {
    let dir = temp("hours");
    let seconds = format!("60.{}", std::process::id());
    let _first = Kid(run_in(&dir, CALM).env("AHENO_TEST_LONG", "3").args(["sleep", &seconds]).spawn().unwrap());
    wait_for("the first to run", || !sh(&format!("pgrep -xf 'sleep {seconds}'")).is_empty());
    let t = Instant::now();
    assert!(run_in(&dir, CALM).arg("true").status().unwrap().success());
    let waited = t.elapsed();
    assert!(waited > Duration::from_millis(200) && waited < Duration::from_secs(20), "{waited:?}");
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
fn only_a_crisis_that_lasts_notifies_and_only_once() {
    let mut lab = Lab::new("notes", 10);
    lab.guard(true);
    let read = |file: &str| fs::read_to_string(lab.dir.join(file)).unwrap_or_default();
    wait_for("the CPU line in the log", || read("history.log").contains("CPU at 91%, over your 75% cap"));
    // Little memory and heat, but no crisis: jobs are held back in silence.
    lab.set("2 12 0 2");
    wait_for("the newest job to pause", || lab.paused(2));
    sleep(Duration::from_millis(800));
    assert_eq!(read("notes"), "");
    lab.set(DANGER);
    wait_for("the note", || read("notes").starts_with("ahenobarbus: Memory is almost gone: "));
    lab.set(CALM);
    wait_for("job to resume", || !lab.paused(2));
    lab.set(DANGER);
    sleep(Duration::from_millis(800));
    assert_eq!(read("notes").lines().count(), 1, "no repeats:\n{}", read("notes"));
}

#[test]
fn an_agent_hears_about_a_pause_and_can_ask_why() {
    let mut lab = Lab::new("tell", 11);
    let said = lab.dir.join("said");
    // A third job, so that it is the newest and gets paused.
    let mut job = run_in(&lab.dir, CALM)
        .args(["--slots", "3", "sh", "-c", "sleep 4; exit 5"])
        .stderr(fs::File::create(&said).unwrap())
        .spawn()
        .unwrap();
    let me = job.id();
    wait_for("job to start", || !sh(&format!("pgrep -P {me}")).trim().is_empty());
    let mut c = Command::new(BIN);
    c.args(["guard", "--enforce", "--only", &me.to_string(), "--min-mb", "0", "--min-cpu", "0"]);
    c.env("AHENO_HOME", &lab.dir).env("AHENO_TEST_VITALS", lab.dir.join("vitals")).env("AHENO_TICK_MS", "50");
    c.env("AHENO_TEST_NOTIFY", lab.dir.join("notes"));
    lab.guard = Some(c.stdout(Stdio::null()).spawn().unwrap());
    // The only job is never paused, so stop it by hand while the guard runs.
    let child = sh(&format!("pgrep -P {me}")).trim().to_string();
    wait_for("the guard to start", || lab.dir.join("settings").exists());
    assert!(!child.is_empty());
    sh(&format!("kill -STOP {child}"));
    let read = || fs::read_to_string(&said).unwrap();
    wait_for("the explanation", || read().contains("aheno: paused to protect this Mac"));
    sh(&format!("kill -CONT {child}"));
    wait_for("the good news", || read().contains("aheno: continuing"));
    assert_eq!(job.wait().unwrap().code(), Some(5), "the exit code survives a pause");
}

#[test]
fn check_answers_agents() {
    let mut lab = Lab::new("check", 12);
    let ask = |json: bool| {
        let mut c = Command::new(BIN);
        c.arg("check").env("AHENO_HOME", &lab.dir).env("AHENO_TEST_VITALS", lab.dir.join("vitals"));
        let out = c.args(json.then_some("--json")).output().unwrap();
        (out.status.code().unwrap(), String::from_utf8(out.stdout).unwrap())
    };
    let (code, text) = ask(false);
    assert!(code == 0 && text.starts_with("go: "), "{text}");
    lab.set(HOT);
    let (code, text) = ask(false);
    assert!(code == 0 && text.starts_with("careful: "), "{text}");
    lab.set(DANGER);
    let (code, text) = ask(true);
    assert!(code == 75 && text.contains(r#""answer":"wait""#) && text.contains(r#""held_back":[]"#), "{text}");
    let dir = lab.dir.clone();
    lab.guard(true);
    wait_for("job to pause", || lab.paused(2));
    let held = || {
        let mut c = Command::new(BIN);
        c.args(["check", "--json"]).env("AHENO_HOME", &dir).env("AHENO_TEST_VITALS", dir.join("vitals"));
        String::from_utf8(c.output().unwrap().stdout).unwrap()
    };
    let want =
        format!(r#"{{"pid":{},"name":"sleep","state":"paused","why":"memory pressure is critical","seconds":"#, lab.pid(2));
    wait_for("the held job to be listed", || held().contains(&want));
    lab.set(CALM);
    wait_for("nothing to be listed", || held().contains(r#""held_back":[]"#));
}

/// Like an agent, so without a terminal. `answer` is what the person clicks.
fn ask_person(dir: &std::path::Path, bin: &std::path::Path, command: &str, answer: &str) -> (Option<i32>, String) {
    let mut c = Command::new(bin);
    c.args(command.split(' ')).env("HOME", dir).env("AHENO_HOME", dir).env("AHENO_TEST_ANSWER", answer);
    let out = c.stdin(Stdio::null()).output().unwrap();
    (out.status.code(), String::from_utf8(out.stderr).unwrap() + &String::from_utf8(out.stdout).unwrap())
}

#[test]
fn only_a_person_can_turn_protection_on() {
    let dir = temp("person");
    fs::create_dir_all(dir.join(".claude")).unwrap();
    // A copy, as the one in the build folder never installs itself. Nothing here may
    // answer yes to setup or install: that would change this Mac.
    let bin = dir.join("aheno");
    fs::copy(BIN, &bin).unwrap();
    let commands = ["setup", "install", "install --watch", "mode safe", "mode strict"];
    for command in commands {
        let (code, said) = ask_person(&dir, &bin, command, "");
        assert_eq!(code, Some(2));
        assert!(
            said.contains(&format!("a person has to decide this. Ask them to run this in a terminal: aheno {command}")),
            "{said}"
        );
        let (code, said) = ask_person(&dir, &bin, command, "silence");
        assert!(code == Some(2) && said.contains("nobody answered"), "{said}");
    }
    assert!(!dir.join("Library").exists() && !dir.join(".claude/settings.json").exists(), "nothing may change");
    // Yes means yes, and after a no it cannot be asked again right away.
    assert_eq!(ask_person(&dir, &bin, "mode strict", "yes").0, Some(0));
    assert_eq!(fs::read_to_string(dir.join("mode")).unwrap().trim(), "strict");
    assert!(ask_person(&dir, &bin, "mode safe", "no").1.contains("said not now"));
    let (code, said) = ask_person(&dir, &bin, "mode safe", "yes");
    assert!(code == Some(2) && said.contains("Do not ask again"), "{said}");
    assert_eq!(fs::read_to_string(dir.join("mode")).unwrap().trim(), "strict");
    fs::remove_dir_all(dir).unwrap();
}

/// Like a person in a terminal window, who types `keys`. The service manager of macOS
/// is replaced by a script that only takes notes, as nothing here may turn on a real guard.
fn in_terminal(dir: &std::path::Path, bin: &std::path::Path, command: &str, keys: &str) -> (Option<i32>, String) {
    use std::io::{Read, Write};
    use std::os::fd::FromRawFd;
    let (mut ours, mut theirs) = (0, 0);
    let null = std::ptr::null_mut();
    assert_eq!(unsafe { libc::openpty(&mut ours, &mut theirs, null, null.cast(), null.cast()) }, 0);
    let (mut ours, theirs) = unsafe { (fs::File::from_raw_fd(ours), fs::File::from_raw_fd(theirs)) };
    ours.write_all(keys.as_bytes()).unwrap();
    let mut c = Command::new(bin);
    c.arg(command).env("HOME", dir).env("AHENO_HOME", dir.join("own")).env("AHENO_TEST_LAUNCHCTL", dir.join("launchctl"));
    let end = || Stdio::from(theirs.try_clone().unwrap());
    let mut child = c.stdin(end()).stdout(end()).stderr(end()).spawn().unwrap();
    let code = child.wait().unwrap().code();
    let mut text = vec![0; 9999];
    let n = ours.read(&mut text).unwrap();
    (code, String::from_utf8_lossy(&text[..n]).into())
}

#[test]
fn one_yes_turns_everything_on_and_uninstall_leaves_nothing() {
    let dir = temp("yes");
    let settings = dir.join(".claude/settings.json");
    let service = dir.join("Library/LaunchAgents/io.github.farilyaz.ahenobarbus.plist");
    let before = "{\n  \"model\": \"opus\"\n}\n";
    fs::create_dir_all(dir.join(".claude")).unwrap();
    fs::write(&settings, before).unwrap();
    let calls = dir.join("calls");
    fs::write(dir.join("launchctl"), format!("#!/bin/sh\necho \"$1\" >> '{}'\n", calls.display())).unwrap();
    sh(&format!("chmod +x '{}'", dir.join("launchctl").display()));
    let bin = dir.join("aheno");
    fs::copy(BIN, &bin).unwrap();

    let (code, said) = in_terminal(&dir, &bin, "setup", "n\n");
    assert!(code == Some(0) && said.contains("Nothing was changed"), "{said}");
    assert!(!service.exists() && !calls.exists());
    assert_eq!(fs::read_to_string(&settings).unwrap(), before);

    // Only the Return key.
    let (code, said) = in_terminal(&dir, &bin, "setup", "\n");
    assert!(code == Some(0) && said.contains("It is on. You can close this window"), "{said}");
    let plist = fs::read_to_string(&service).unwrap();
    assert!(plist.contains("--enforce") && plist.contains(&*bin.to_string_lossy()), "{plist}");
    assert!(fs::read_to_string(&calls).unwrap().contains("bootstrap"));
    let connected = fs::read_to_string(&settings).unwrap();
    assert!(connected.contains("hook") && connected.contains("opus"), "{connected}");

    // A second time changes nothing.
    fs::remove_file(&calls).unwrap();
    let (_, said) = in_terminal(&dir, &bin, "setup", "\n");
    assert!(said.contains("It is on already") && !calls.exists(), "{said}");
    assert_eq!(fs::read_to_string(&settings).unwrap(), connected);

    let (code, _) = in_terminal(&dir, &bin, "uninstall", "");
    assert!(code == Some(0) && !service.exists());
    let value = |text: &str| text.split_whitespace().collect::<String>();
    assert_eq!(value(&fs::read_to_string(&settings).unwrap()), value(before));

    // The same for an agent, with one click by the person.
    let mut c = Command::new(&bin);
    c.arg("setup").env("HOME", &dir).env("AHENO_HOME", dir.join("own")).env("AHENO_TEST_ANSWER", "yes");
    let out = c.env("AHENO_TEST_LAUNCHCTL", dir.join("launchctl")).stdin(Stdio::null()).output().unwrap();
    assert!(out.status.success() && service.exists(), "{out:?}");
    assert_eq!(value(&fs::read_to_string(&settings).unwrap()), value(&connected));
    fs::remove_dir_all(dir).unwrap();
}

/// The pretend releases are files, and no home folder here has a login service, so the
/// real guard of this Mac is never touched.
#[test]
fn a_first_install_works_in_the_next_window() {
    let dir = temp("first");
    let shop = dir.join("shop");
    fs::create_dir_all(&shop).unwrap();
    fs::copy(BIN, shop.join("aheno")).unwrap();
    let each = "f=aheno-$c.tar.xz; tar cJf $f aheno; shasum -a 256 $f > $f.sha256";
    sh(&format!("cd '{}'; for c in arm64 x86_64; do {each}; done", shop.display()));
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/install.sh");
    // Nothing here may restart a real guard.
    let (fake, called) = (dir.join("fake"), dir.join("called"));
    fs::create_dir_all(&fake).unwrap();
    fs::write(fake.join("launchctl"), format!("#!/bin/sh\necho \"$@\" >>'{}'\n", called.display())).unwrap();
    sh(&format!("chmod +x '{}/launchctl'", fake.display()));
    let path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", fake.display());
    let install = |home: &str, shell: &str| {
        let home = dir.join(home);
        fs::create_dir_all(&home).unwrap();
        let mut c = Command::new("/bin/sh");
        c.arg(script).env_clear().env("HOME", &home).env("PATH", path.as_str()).env("SHELL", shell);
        let out = c.env("AHENO_FROM", format!("file://{}", shop.display())).stdin(Stdio::null()).output().unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    // A new window, like Terminal opens it.
    let works = |home: &str, shell: &str| {
        let home = dir.join(home);
        let mut c = Command::new(shell);
        c.args(["-l", "-c", "aheno --version"]).env_clear().env("HOME", &home).env("PATH", "/usr/bin:/bin");
        c.output().unwrap().status.success()
    };
    fs::create_dir_all(dir.join("zsh")).unwrap();
    fs::write(dir.join("zsh/.zprofile"), "export MINE=1").unwrap();
    for _ in 0..2 {
        let (ok, said) = install("zsh", "/bin/zsh");
        assert!(ok && works("zsh", "/bin/zsh"), "{said}");
    }
    let profile = fs::read_to_string(dir.join("zsh/.zprofile")).unwrap();
    assert!(profile.starts_with("export MINE=1\n") && profile.lines().count() == 2, "{profile}");

    // bash must keep reading the file it has.
    fs::create_dir_all(dir.join("bash")).unwrap();
    fs::write(dir.join("bash/.profile"), "export MINE=1\n").unwrap();
    let (ok, said) = install("bash", "/bin/bash");
    assert!(ok && works("bash", "/bin/bash") && !dir.join("bash/.bash_profile").exists(), "{said}");
    let fish = std::env::var("AHENO_TEST_FISH").unwrap_or("/opt/homebrew/bin/fish".into());
    if PathBuf::from(&fish).exists() {
        let fish = fish.as_str();
        let (ok, said) = install("fish", fish);
        assert!(ok && works("fish", fish), "{said}");
        let out = Command::new(fish).args(["-c", "source; complete -C 'aheno mo'"]).stdin(completions("fish")).output().unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("mode"), "{out:?}");
    }
    // With protection on. The guard switches by itself, but the oldest versions cannot.
    let on = dir.join("on");
    fs::create_dir_all(on.join("Library/LaunchAgents")).unwrap();
    fs::create_dir_all(on.join(".local/bin")).unwrap();
    fs::write(on.join("Library/LaunchAgents/io.github.farilyaz.ahenobarbus.plist"), "").unwrap();
    for (old, restarts) in [("0.4.1", false), ("0.2.2", true)] {
        fs::write(on.join(".local/bin/aheno"), format!("#!/bin/sh\necho aheno {old}\n")).unwrap();
        sh(&format!("chmod +x '{}/.local/bin/aheno'", on.display()));
        let (ok, said) = install("on", "/bin/zsh");
        assert!(ok && said.contains("stays on"), "{said}");
        assert_eq!(called.exists(), restarts, "from {old}: {said}");
    }
    let (ok, said) = install("other", "/bin/tcsh");
    assert!(ok && said.contains("Add it to your PATH"), "{said}");

    sh(&format!("rm '{}'/*.tar.*", shop.display()));
    let (ok, said) = install("none", "/bin/zsh");
    assert!(!ok && said.contains("Nothing was installed") && !dir.join("none/.zprofile").exists(), "{said}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn update_installs_only_what_is_newer_and_undamaged() {
    let dir = temp("update");
    let (bin, shop) = (dir.join("bin"), dir.join("shop"));
    let cellar = dir.join("brew/Cellar/aheno/0.1.0/bin");
    for d in [&bin, &shop, &cellar, &dir.join("brew/bin")] {
        fs::create_dir_all(d).unwrap();
    }
    let ours = bin.join("aheno");
    fs::copy(BIN, &ours).unwrap();
    fs::write(shop.join("aheno"), "#!/bin/sh\necho aheno 99.0.0\n").unwrap();
    let pack =
        "chmod +x aheno; for c in arm64 x86_64; do f=aheno-$c.tar.xz; tar cJf $f aheno; shasum -a 256 $f > $f.sha256; done";
    sh(&format!("cd '{}'; {pack}", shop.display()));
    let update = |program: &std::path::Path, latest: &str| {
        let mut c = Command::new(program);
        c.arg("update").env("HOME", &dir).env("AHENO_HOME", dir.join("own")).env("AHENO_TEST_LATEST", latest);
        let out = c.env("AHENO_FROM", format!("file://{}", shop.display())).output().unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    let version = || sh(&format!("'{}' --version", ours.display()));
    let before = version();

    for same_or_older in [env!("CARGO_PKG_VERSION"), "0.0.1"] {
        let (ok, said) = update(&ours, same_or_older);
        assert!(ok && said.contains("is the newest version"), "{said}");
    }
    assert!(!update(&ours, "<html>").0);
    for c in ["arm64", "x86_64"] {
        fs::write(shop.join(format!("aheno-{c}.tar.xz.sha256")), format!("{}  aheno-{c}.tar.xz\n", "0".repeat(64))).unwrap();
    }
    let (ok, said) = update(&ours, "99.0.0");
    assert!(!ok && said.contains("damaged") && said.contains("You still have"), "{said}");
    assert_eq!(version(), before);

    sh(&format!("cd '{}'; {pack}", shop.display()));
    let (ok, said) = update(&ours, "99.0.0");
    assert!(ok && said.contains("Done"), "{said}");
    assert_eq!(version(), "aheno 99.0.0\n");

    // The files are still those of an older version.
    fs::copy(BIN, &ours).unwrap();
    let (ok, said) = update(&ours, "99.0.1");
    assert!(!ok && !said.contains("Done"), "{said}");

    // One from Homebrew is left to Homebrew.
    let theirs = cellar.join("aheno");
    fs::copy(BIN, &theirs).unwrap();
    let brew = dir.join("brew/bin/brew");
    fs::write(&brew, format!("#!/bin/sh\necho \"$@\" > '{}'\n", dir.join("asked").display())).unwrap();
    sh(&format!("chmod +x '{}'", brew.display()));
    assert!(update(&theirs, "99.0.0").0);
    assert_eq!(fs::read_to_string(dir.join("asked")).unwrap(), "upgrade farilyaz/tap/aheno\n");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn asking_for_help_never_does_anything() {
    let dir = temp("help");
    fs::write(dir.join("mode"), "strict").unwrap();
    for command in ["uninstall --help", "install -h", "resume --help", "run --help", "mode --help", "notify --help"] {
        let (code, said) = ask_person(&dir, BIN.as_ref(), command, "");
        let name = command.split(' ').next().unwrap();
        assert!(code == Some(0) && said.contains(&format!("aheno {name}")), "{command}: {said}");
    }
    for (command, want) in [
        ("stauts", "Did you mean: aheno status"),
        ("log --yesterday", "unknown option"),
        ("uninstall now", "takes nothing"),
        ("check extra", "unexpected extra"),
    ] {
        let (code, said) = ask_person(&dir, BIN.as_ref(), command, "");
        assert!(code == Some(2) && said.contains(want), "{command}: {said}");
    }
    let (code, said) = ask_person(&dir, BIN.as_ref(), "status --json", "");
    assert!(code == Some(0) && said.starts_with('{') && said.contains(r#""mode":"strict""#), "{said}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_slowed_job_that_stands_still_gets_its_speed_back() {
    let mut lab = Lab::new("starved", 15);
    lab.guard(true);
    lab.set(WARM);
    wait_for("job to slow", || lab.slowed(2));
    // It sleeps, so it gets nothing done, and the Mac stays warm.
    wait_for("full speed", || !lab.slowed(2));
}

#[test]
fn jobs_you_protect_are_left_alone() {
    let mut lab = Lab::new("protect", 14);
    fs::write(lab.dir.join("protect"), "# mine\nsleep\n").unwrap();
    lab.guard(true);
    lab.set(DANGER);
    sleep(Duration::from_millis(900));
    assert!(!lab.paused(1) && !lab.paused(2));
}

/// Ends a program and everything it started, also when a test fails.
struct Kid(Child);
impl Drop for Kid {
    fn drop(&mut self) {
        let end = "end() { for k in $(pgrep -P $1); do end $k; done; kill -CONT $1; kill $1; }";
        sh(&format!("{end} 2>/dev/null; end {} 2>/dev/null", self.0.id()));
        let _ = self.0.wait();
    }
}
impl std::ops::Deref for Kid {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}
impl std::ops::DerefMut for Kid {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

/// A pretend agent: our own program, renamed. It runs `script` like an agent would,
/// without queueing itself.
fn agent(dir: &std::path::Path, name: &str, script: &str) -> Kid {
    let bin = dir.join("claude");
    if !bin.exists() {
        fs::copy(BIN, &bin).unwrap();
    }
    let file = dir.join(format!("{name}.sh"));
    fs::write(&file, format!("unset AHENO_JOB\n{script}\n")).unwrap();
    let mut c = Command::new(&bin);
    c.args(["run", "--slots", "9", "sh"]).arg(file).env("AHENO_HOME", dir).env("AHENO_TEST_AGENTS", dir).env("AHENO_JOB", "1");
    Kid(c.env("AHENO_TEST_VITALS", dir.join("vitals")).stdout(Stdio::null()).spawn().unwrap())
}

#[test]
fn heavy_commands_of_different_agents_wait_for_each_other() {
    let dir = fs::canonicalize(temp("hook")).unwrap();
    // Strained, so there is room for one job.
    fs::write(dir.join("vitals"), HOT).unwrap();
    let ask = |command: &str| {
        format!(r#"echo '{{"tool_name":"Bash","tool_input":{{"command":"{command}"}}}}' | '{BIN}' hook --slots 1 --max-wait 20"#)
    };
    // `make` is a function here, so nothing is really built.
    let make = |n: u32| format!("sh -c 'make() {{ date +%s.start.{n} >> log; sleep 1; date +%s.end.{n} >> log; }}; make'");
    let go = |n: u32| format!("cd '{}'\n{} > said{n}\n{}", dir.display(), ask("make"), make(n));
    // The last one has no shell around it, like Codex: the process itself is `make`.
    fs::copy(BIN, dir.join("make")).unwrap();
    let script = "date +%s.start.3 >> log; sleep 4; date +%s.end.3 >> log";
    let bare = format!("cd '{0}'\n{1} > said3\nAHENO_JOB=1 '{0}/make' run sh -c '{script}'", dir.display(), ask("make"));
    let mut all = vec![agent(&dir, "a3", &bare)];
    sleep(Duration::from_millis(700));
    all.extend((1..=2).map(|n| agent(&dir, &format!("a{n}"), &go(n))));
    let waiting = || fs::read_dir(dir.join("waiting")).map_or(0, |d| d.count());
    wait_for("two commands to wait", || waiting() == 2);
    // A light command goes straight through, even now.
    let t = Instant::now();
    assert!(agent(&dir, "light", &ask("git status")).wait().unwrap().success());
    assert!(t.elapsed() < Duration::from_secs(1));
    all.iter_mut().for_each(|a| assert!(a.wait().unwrap().success()));
    let log = fs::read_to_string(dir.join("log")).unwrap();
    let kinds: Vec<&str> = log.lines().map(|l| l.split('.').nth(1).unwrap()).collect();
    assert_eq!(kinds, ["start", "end", "start", "end", "start", "end"], "{log}");
    let told =
        (1..=3).filter(|n| fs::read_to_string(dir.join(format!("said{n}"))).unwrap().contains("additionalContext")).count();
    assert_eq!((told, waiting()), (2, 0));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_command_waits_for_the_memory_it_usually_needs() {
    let dir = fs::canonicalize(temp("sizes")).unwrap();
    fs::write(dir.join("vitals"), CALM).unwrap();
    fs::copy(BIN, dir.join("make")).unwrap();
    let make = |secs: u32| format!("cd '{0}'\nAHENO_JOB=1 '{0}/make' run sleep {secs}", dir.display());
    let sizes = || fs::read_to_string(dir.join("sizes")).unwrap_or_default();
    let what = format!("\t{}\tmake", dir.display());

    let guard = guard_of(&dir, &[]);
    let mut job = agent(&dir, "learn", &make(2));
    assert!(job.wait().unwrap().success());
    wait_for("its size", || sizes().trim_end().ends_with(&what));
    drop(guard);

    // No Mac has that much, so it waits for as long as another heavy job runs, and not longer.
    fs::write(dir.join("sizes"), format!("9999999{what}\n")).unwrap();
    let _other = agent(&dir, "other", &make(4));
    sleep(Duration::from_millis(700));
    let ask = r#"echo '{"tool_name":"Bash","tool_input":{"command":"make"}}'"#;
    let t = Instant::now();
    let mut second =
        agent(&dir, "second", &format!("cd '{}'\n{ask} | '{BIN}' hook --slots 9 --max-wait 20 > said", dir.display()));
    assert!(second.wait().unwrap().success());
    let said = fs::read_to_string(dir.join("said")).unwrap();
    assert!(said.contains("it usually needs"), "{said}");
    assert!(t.elapsed() > Duration::from_secs(2) && t.elapsed() < Duration::from_secs(15), "{:?}", t.elapsed());

    // Enough is free for one, but the first one has not taken its part yet.
    let ram: u64 = sh("sysctl -n hw.memsize").trim().parse().unwrap();
    fs::write(dir.join("sizes"), format!("{}{what}\n", (ram >> 20) * 45 / 100)).unwrap();
    fs::remove_file(dir.join("said")).unwrap();
    let alone = |name: &str| {
        let mut asks = agent(&dir, name, &format!("cd '{}'\n{ask} | '{BIN}' hook --slots 9 --max-wait 20 > said", dir.display()));
        assert!(asks.wait().unwrap().success());
        fs::read_to_string(dir.join("said")).unwrap()
    };
    // The one before counts as starting for three seconds.
    sleep(Duration::from_millis(3200));
    assert_eq!(alone("alone"), "");
    sleep(Duration::from_secs(3));
    let _early = agent(&dir, "early", &make(3));
    sleep(Duration::from_millis(700));
    assert!(alone("late").contains("it usually needs"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_greedy_agent_gives_way_and_a_small_one_keeps_its_speed() {
    let dir = fs::canonicalize(temp("fair")).unwrap();
    // The CPU is full, nothing else is wrong, and you are there.
    fs::write(dir.join("vitals"), "1 80 0 0 100 99999 30 0 1").unwrap();
    let _guard = guard_of(&dir, &["--agents-only", "--max-agents", "99"]);
    let me = std::process::id();
    let work = |n: u32| format!("yes {me}work{n} > /dev/null");
    let _small = agent(&dir, "small", &format!("{} & echo $! > '{}/small-pid'; wait", work(1), dir.display()));
    let _greedy = agent(&dir, "greedy", &format!("{} & {} & {} & wait", work(2), work(3), work(4)));
    let pid = || fs::read_to_string(dir.join("small-pid")).ok().and_then(|t| t.trim().parse::<i32>().ok());
    wait_for("the small one to start", || pid().is_some());
    let small = pid().unwrap();
    // The log, because a busy machine soon gives a starving job its speed back.
    let log = || fs::read_to_string(dir.join("history.log")).unwrap_or_default();
    wait_for("the greedy one to give way", || log().contains("2 agents share the CPU"));
    for _ in 0..20 {
        assert!(!is_slowed(small), "the small one keeps its speed");
        sleep(Duration::from_millis(50));
    }
    assert!(!log().contains(&format!("pid {small},")), "{}", log());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn nothing_speeds_up_until_a_hot_mac_is_cool_again() {
    let dir = fs::canonicalize(temp("cooling")).unwrap();
    let heat = |n: u32| fs::write(dir.join("vitals"), format!("1 80 0 {n} 50 99999 30 0 1")).unwrap();
    heat(2);
    let me = std::process::id();
    let work = |n: u32| format!("yes {me}heat{n} > /dev/null");
    let _small = agent(&dir, "small", &format!("{} & wait", work(1)));
    let _greedy = agent(&dir, "greedy", &format!("{} & {} & {} & wait", work(2), work(3), work(4)));
    let _guard = guard_of(&dir, &["--agents-only", "--max-agents", "99"]);
    let log = || fs::read_to_string(dir.join("history.log")).unwrap_or_default();
    wait_for("jobs to be slowed", || log().matches("slowed yes").count() >= 2);
    sleep(Duration::from_millis(500));
    // Warm, because they are slowed.
    heat(1);
    let before = log().len();
    sleep(Duration::from_secs(3));
    assert!(!log()[before..].contains("full speed again"), "{}", log());
    heat(0);
    wait_for("full speed", || log()[before..].contains("full speed again"));
}

#[test]
fn the_last_job_steps_aside_only_while_you_are_there() {
    let dir = fs::canonicalize(temp("here")).unwrap();
    let vitals = |away: u32| fs::write(dir.join("vitals"), format!("4 5 0 0 50 99999 20 0 {away}")).unwrap();
    vitals(600);
    let _agent = agent(&dir, "one", &format!("sleep 313.{} & echo $! > '{}/pid'; wait", std::process::id(), dir.display()));
    let pid = || fs::read_to_string(dir.join("pid")).ok().and_then(|t| t.trim().parse::<i32>().ok());
    wait_for("the job", || pid().is_some());
    let job = pid().unwrap();
    let paused = || sh(&format!("ps -o state= -p {job}")).starts_with('T');
    let mut c = Command::new(BIN);
    c.args(["guard", "--enforce", "--min-mb", "0", "--min-cpu", "0", "--agents-only"]);
    c.env("AHENO_HOME", &dir).env("AHENO_TEST_AGENTS", &dir).env("AHENO_TEST_VITALS", dir.join("vitals"));
    c.env("AHENO_TICK_MS", "100").env("AHENO_TEST_NOTIFY", dir.join("notes")).env("AHENO_TEST_CPU", "50");
    let _guard = Kid(c.stdout(Stdio::null()).spawn().unwrap());
    sleep(Duration::from_secs(3));
    assert!(!paused(), "nobody waits, so the last one may finish");
    vitals(2);
    wait_for("it to step aside", paused);
    sleep(Duration::from_secs(3));
    assert!(paused());
    vitals(600);
    wait_for("it to go on", || !paused());
}

#[test]
fn jobs_only_pause_for_heat_when_it_is_critical() {
    let dir = fs::canonicalize(temp("hot-here")).unwrap();
    fs::write(dir.join("vitals"), "1 80 0 2 50 99999 20 0 2").unwrap();
    let me = std::process::id();
    let _agent = agent(&dir, "one", &format!("sleep 314.{me} & sleep 1; sleep 315.{me} & wait"));
    let state = |n: u32| sh(&format!("ps -o state= -p $(pgrep -xf 'sleep {n}.{me}' || echo 0)"));
    wait_for("both jobs", || !state(315).is_empty());
    let mut c = Command::new(BIN);
    c.args(["guard", "--enforce", "--min-mb", "0", "--min-cpu", "0", "--agents-only"]);
    c.env("AHENO_HOME", &dir).env("AHENO_TEST_AGENTS", &dir).env("AHENO_TEST_VITALS", dir.join("vitals"));
    c.env("AHENO_TICK_MS", "100").env("AHENO_TEST_NOTIFY", dir.join("notes")).env("AHENO_TEST_CPU", "50");
    let _guard = Kid(c.stdout(Stdio::null()).spawn().unwrap());
    wait_for("both to be slowed", || {
        let log = fs::read_to_string(dir.join("history.log")).unwrap_or_default();
        log.matches("slowed sleep").count() >= 2
    });
    // Much longer than a minute, in checks.
    sleep(Duration::from_secs(8));
    assert!(!state(314).starts_with('T') && !state(315).starts_with('T'), "slowing comes first");
    fs::write(dir.join("vitals"), "1 80 0 3 50 99999 20 0 2").unwrap();
    wait_for("the newer one to rest", || state(315).starts_with('T'));
    sleep(Duration::from_secs(2));
    assert!(!state(314).starts_with('T'), "one always goes on");
}

#[test]
fn an_overload_and_low_storage_notify_once() {
    let dir = temp("warn");
    let vitals = |text: &str| fs::write(dir.join("vitals"), text).unwrap();
    let read = || fs::read_to_string(dir.join("notes")).unwrap_or_default();
    let start = || {
        let mut c = Command::new(BIN);
        c.args(["guard", "--agents-only"]).env("AHENO_HOME", &dir).env("AHENO_TEST_AGENTS", &dir);
        c.env("AHENO_TEST_VITALS", dir.join("vitals")).env("AHENO_TICK_MS", "20").env("AHENO_TEST_NOTIFY", dir.join("notes"));
        Kid(c.stdout(Stdio::null()).spawn().unwrap())
    };
    // Bad, but nobody is there.
    vitals("2 12 0 0 50 99999 20 0 600");
    let guard = start();
    sleep(Duration::from_secs(5));
    assert_eq!(read(), "");
    vitals("2 12 0 0 50 99999 20 0 2");
    wait_for("the warning", || read().contains("too much is running"));
    vitals("1 80 0 0 5 8200 20 0 2");
    wait_for("the other warning", || read().contains("Only 8.2 GB of storage is left"));
    drop(guard);
    // A new guard still knows.
    vitals("2 12 0 0 50 8100 20 0 2");
    let _guard = start();
    sleep(Duration::from_secs(5));
    assert_eq!(read().lines().count(), 2, "{}", read());
    vitals("1 80 0 0 5 4100 20 0 2");
    wait_for("the next step", || read().contains("Only 4.1 GB"));
}

fn completions(shell: &str) -> Stdio {
    Command::new(BIN).args(["completions", shell]).stdout(Stdio::piped()).spawn().unwrap().stdout.unwrap().into()
}

#[test]
fn the_tab_key_completes_commands() {
    let bash = r#"eval "$(cat)"; COMP_WORDS=(aheno "$1" "$2"); COMP_CWORD=$3; _aheno; echo ${COMPREPLY[@]}"#;
    let ask = |a: &str, b: &str, n: &str| {
        let out = Command::new("/bin/bash").args(["-c", bash, "bash", a, b, n]).stdin(completions("bash")).output().unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    assert_eq!((ask("st", "", "1"), ask("mode", "", "2")), ("status".into(), "safe strict".into()));
    let zsh = r#"autoload -U compinit; compinit -D -u; eval "$(cat)"; echo $_comps[aheno]"#;
    let out = Command::new("/bin/zsh").args(["-f", "-c", zsh]).stdin(completions("zsh")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "_aheno", "{out:?}");
}

#[test]
fn an_update_keeps_slowed_jobs_slowed() {
    let dir = fs::canonicalize(temp("slowover")).unwrap();
    fs::write(dir.join("vitals"), HOT).unwrap();
    let me = std::process::id();
    let _agent = agent(&dir, "one", &format!("sleep 313.{me} & sleep 1; sleep 314.{me} & wait"));
    let bin = dir.join("aheno");
    fs::copy(BIN, &bin).unwrap();
    let mut c = Command::new(&bin);
    c.args(["guard", "--enforce", "--min-mb", "0", "--min-cpu", "0", "--agents-only"]);
    c.env("AHENO_HOME", &dir).env("AHENO_TEST_AGENTS", &dir).env("AHENO_TEST_VITALS", dir.join("vitals"));
    c.env("AHENO_TICK_MS", "100").env("AHENO_TEST_NOTIFY", dir.join("notes")).env("AHENO_TEST_CPU", "50");
    let _guard = Kid(c.env("XPC_SERVICE_NAME", "io.github.farilyaz.ahenobarbus").stdout(Stdio::null()).spawn().unwrap());
    let log = || fs::read_to_string(dir.join("history.log")).unwrap_or_default();
    wait_for("a slowed job", || log().contains("slowed sleep"));
    fs::copy(BIN, dir.join("newer")).unwrap();
    fs::rename(dir.join("newer"), &bin).unwrap();
    let after = || log().split_once("updated, starting again").map(|(_, text)| text.to_string()).unwrap_or_default();
    wait_for("the new version", || !after().is_empty());
    // Jobs that only sleep get full speed after 1.5 seconds, as they get nothing done.
    sleep(Duration::from_secs(1));
    assert!(!after().contains("full speed again") && !dir.join("handover").exists(), "{}", log());
    // The new guard knows about them, or it could not let them go.
    fs::write(dir.join("vitals"), CALM).unwrap();
    wait_for("full speed", || after().contains("full speed again"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_update_keeps_paused_jobs_paused() {
    let dir = fs::canonicalize(temp("handover")).unwrap();
    fs::write(dir.join("vitals"), DANGER).unwrap();
    let me = std::process::id();
    let sleepers = |n: u32| format!("sleep 311.{me}{n} & sleep 1; sleep 312.{me}{n} & wait");
    let _agent = agent(&dir, "one", &sleepers(1));
    let pid = || sh(&format!("pgrep -xf 'sleep 312.{me}1'")).trim().parse::<i32>().unwrap_or(0);
    wait_for("both jobs", || pid() > 0);
    let job = pid();
    let paused = || sh(&format!("ps -o state= -p {job}")).starts_with('T');
    let bin = dir.join("aheno");
    fs::copy(BIN, &bin).unwrap();
    let mut c = Command::new(&bin);
    c.args(["guard", "--enforce", "--min-mb", "0", "--min-cpu", "0", "--agents-only"]);
    c.env("AHENO_HOME", &dir).env("AHENO_TEST_AGENTS", &dir).env("AHENO_TEST_VITALS", dir.join("vitals"));
    c.env("AHENO_TICK_MS", "100").env("AHENO_TEST_NOTIFY", dir.join("notes")).env("AHENO_TEST_CPU", "50");
    let mut guard = Kid(c.env("XPC_SERVICE_NAME", "io.github.farilyaz.ahenobarbus").stdout(Stdio::null()).spawn().unwrap());
    let log = || fs::read_to_string(dir.join("history.log")).unwrap_or_default();
    wait_for("a pause", paused);
    fs::copy(BIN, dir.join("newer")).unwrap();
    fs::rename(dir.join("newer"), &bin).unwrap();
    wait_for("the new version", || log().contains("updated, starting again"));
    for _ in 0..70 {
        assert!(paused(), "it never went on in between:\n{}", log());
        sleep(Duration::from_millis(100));
    }
    assert!(guard.try_wait().unwrap().is_none(), "the same process goes on");
    assert!(!dir.join("handover").exists() && !log().contains("resumed"), "{}", log());
    // The new safety net knows about it too.
    guard.kill().unwrap();
    wait_for("the job to go on", || !paused());

    // Nobody takes over: the old safety net lets go.
    sh(&format!("kill -STOP {job}"));
    let id = format!("{job} {}", start_of(job));
    fs::write(dir.join("handover"), "[]").unwrap();
    let net = format!("printf '+{id}\\nu0 0\\n' | AHENO_HOME='{}' '{BIN}' __keeper", dir.display());
    sh(&net);
    assert!(!paused() && !dir.join("handover").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn whoever_waits_longest_goes_first() {
    let dir = fs::canonicalize(temp("order")).unwrap();
    fs::write(dir.join("vitals"), HOT).unwrap();
    fs::copy(BIN, dir.join("make")).unwrap();
    let make = |secs: &str| format!("cd '{0}'\nAHENO_JOB=1 '{0}/make' run sleep {secs}", dir.display());
    let _first = agent(&dir, "first", &make("3"));
    sleep(Duration::from_millis(600));
    let ask = r#"echo '{"tool_name":"Bash","tool_input":{"command":"make"}}'"#;
    let mut all: Vec<_> = (1..=4)
        .map(|n| {
            let kid = agent(
                &dir,
                &format!("w{n}"),
                &format!(
                    "{ask} | '{BIN}' hook --slots 1 --max-wait 30 > /dev/null; echo {n} >> '{}/order'\n{}",
                    dir.display(),
                    make("0.4")
                ),
            );
            sleep(Duration::from_millis(300));
            kid
        })
        .collect();
    all.iter_mut().for_each(|a| assert!(a.wait().unwrap().success()));
    assert_eq!(fs::read_to_string(dir.join("order")).unwrap(), "1\n2\n3\n4\n");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_long_queue_of_one_agent_does_not_block_the_others() {
    let dir = fs::canonicalize(temp("two-lines")).unwrap();
    fs::write(dir.join("vitals"), CALM).unwrap();
    let _first = agent(&dir, "first", &format!("'{BIN}' run --slots 1 sleep 30"));
    sleep(Duration::from_millis(400));
    let _second = agent(&dir, "second", &format!("'{BIN}' run --slots 1 sleep 30 2> '{}/said'", dir.display()));
    wait_for("the second to wait", || fs::read_to_string(dir.join("said")).is_ok_and(|t| t.contains("already running")));
    let t = Instant::now();
    let ask = r#"echo '{"tool_name":"Bash","tool_input":{"command":"make"}}'"#;
    let mut asks = agent(&dir, "third", &format!("{ask} | '{BIN}' hook --slots 1 --max-wait 2 > /dev/null"));
    assert!(asks.wait().unwrap().success());
    assert!(t.elapsed() < Duration::from_secs(8), "{:?}", t.elapsed());
}

#[test]
fn a_short_command_overtakes_a_long_one() {
    let dir = fs::canonicalize(temp("short")).unwrap();
    fs::write(dir.join("vitals"), HOT).unwrap();
    fs::copy(BIN, dir.join("make")).unwrap();
    let make = |secs: &str| format!("cd '{0}'\nAHENO_JOB=1 '{0}/make' run sleep {secs}", dir.display());
    let _first = agent(&dir, "first", &make("3"));
    sleep(Duration::from_millis(600));
    // The first one that waits takes long, and the last one is quick. The others are unknown.
    let times = |n: &str, secs: u32| {
        let folder = dir.join(n);
        fs::create_dir(&folder).unwrap();
        format!("{secs}\t{}\tmake\n", folder.display())
    };
    fs::write(dir.join("times"), times("w1", 300) + &times("w4", 2)).unwrap();
    let mut all: Vec<_> = (1..=4)
        .map(|n| {
            let input = format!(r#"{{"tool_name":"Bash","tool_input":{{"command":"make"}},"cwd":"{}/w{n}"}}"#, dir.display());
            let kid = agent(
                &dir,
                &format!("w{n}"),
                &format!(
                    "echo '{input}' | '{BIN}' hook --slots 1 --max-wait 30 > /dev/null; echo {n} >> '{}/order'\n{}",
                    dir.display(),
                    make("0.4")
                ),
            );
            sleep(Duration::from_millis(300));
            kid
        })
        .collect();
    all.iter_mut().for_each(|a| assert!(a.wait().unwrap().success()));
    assert_eq!(fs::read_to_string(dir.join("order")).unwrap(), "4\n2\n3\n1\n");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_command_that_needs_much_memory_lets_small_ones_pass() {
    let dir = fs::canonicalize(temp("pass")).unwrap();
    fs::write(dir.join("vitals"), "1 60 0 0 20").unwrap();
    fs::copy(BIN, dir.join("make")).unwrap();
    let ram: u64 = sh("sysctl -n hw.memsize").trim().parse().unwrap();
    fs::create_dir(dir.join("huge")).unwrap();
    fs::write(dir.join("sizes"), format!("{}\t{}/huge\tmake\n", ram >> 20, dir.display())).unwrap();
    let _busy = agent(&dir, "busy", &format!("AHENO_JOB=1 '{}/make' run perl -e 'alarm 14; 1 while 1'", dir.display()));
    sleep(Duration::from_millis(600));
    let ask = |folder: &str| {
        let input = format!(r#"{{"tool_name":"Bash","tool_input":{{"command":"make"}},"cwd":"{folder}"}}"#);
        format!("echo '{input}' | '{BIN}' hook --slots 9 --max-wait 9 > /dev/null")
    };
    let t = Instant::now();
    let mut huge = agent(&dir, "one", &ask(&format!("{}/huge", dir.display())));
    sleep(Duration::from_millis(1500));
    let small = Instant::now();
    assert!(agent(&dir, "two", &ask("/")).wait().unwrap().success());
    assert!(small.elapsed() < Duration::from_secs(4), "{:?}", small.elapsed());
    assert!(huge.wait().unwrap().success());
    let took = t.elapsed();
    assert!(took > Duration::from_secs(8) && took < Duration::from_secs(20), "and it still gets its turn: {took:?}");
}

#[test]
fn a_broken_hook_message_never_stops_a_command() {
    let dir = temp("odd");
    for text in ["", "{", "[]", r#"{"tool_name":"Bash"}"#, r#"{"tool_name":"Edit","tool_input":{"command":"make"}}"#] {
        let cmd = format!("printf '%s' '{text}' | AHENO_HOME='{}' '{BIN}' hook; echo code $?", dir.display());
        assert_eq!(sh(&cmd), "code 0\n", "{text}");
    }
    fs::remove_dir_all(dir).unwrap();
}

/// Starts a guard that sees only the pretend agents and programs in `dir`.
fn guard_of(dir: &std::path::Path, extra: &[&str]) -> Kid {
    let mut c = Command::new(BIN);
    c.args(["guard", "--enforce", "--min-mb", "0", "--min-cpu", "0"]).args(extra);
    c.env("AHENO_HOME", dir).env("AHENO_TEST_AGENTS", dir).env("AHENO_TEST_VITALS", dir.join("vitals"));
    c.env("AHENO_TICK_MS", "100").env("AHENO_TEST_NOTIFY", dir.join("notes")).env("AHENO_TEST_CPU", "91");
    Kid(c.stdout(Stdio::null()).spawn().unwrap())
}
fn state_of(command: &str) -> String {
    sh(&format!("ps -o state= -p $(pgrep -xf '{command}' | head -1)")).trim().to_string()
}

#[test]
fn your_own_programs_are_paused_last_and_come_back_first() {
    let dir = fs::canonicalize(temp("mine")).unwrap();
    fs::write(dir.join("vitals"), CALM).unwrap();
    let n = std::process::id();
    let job = |k: u32| format!("sleep 200.{n}{k}");
    let _a = agent(&dir, "one", &format!("{} & sleep 0.3; {} & wait", job(1), job(2)));
    // Your terminal, running your own test suite.
    for name in ["zsh", "pytest"] {
        fs::copy(BIN, dir.join(name)).unwrap();
    }
    let mut mine = Command::new(dir.join("zsh"));
    mine.args(["run", "--slots", "9"]).arg(dir.join("pytest")).args(["run", "sleep", &format!("200.{n}3")]);
    let _mine = Kid(mine.env("AHENO_HOME", &dir).env("AHENO_JOB", "1").spawn().unwrap());
    wait_for("three jobs", || (1..=3).all(|k| !state_of(&job(k)).is_empty()));
    let _guard = guard_of(&dir, &[]);
    let paused = |k| state_of(&job(k)).starts_with('T');
    sleep(Duration::from_millis(500));
    assert!((1..=3).all(|k| !paused(k)));
    fs::write(dir.join("vitals"), DANGER).unwrap();
    // The guard writes down what it does, so the order is clear however busy the Mac is.
    let order = |verb: &str| {
        let log = fs::read_to_string(dir.join("history.log")).unwrap_or_default();
        log.lines().filter_map(|l| l.split(verb).nth(1)?.split(' ').next().map(String::from)).collect::<Vec<_>>()
    };
    // It pauses first and writes that down right after.
    wait_for("both to pause", || paused(2) && paused(3) && order("  paused ").len() >= 2);
    assert_eq!(order("  paused "), ["sleep", "pytest"], "yours must not go first");
    assert!(!paused(1), "the oldest agent job keeps running");
    fs::write(dir.join("vitals"), CALM).unwrap();
    wait_for("both to come back", || !paused(2) && !paused(3) && order("  resumed ").len() >= 2);
    assert_eq!(order("  resumed "), ["pytest", "sleep"], "yours comes back first");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn too_many_agents_are_logged_once_without_a_notification() {
    let dir = fs::canonicalize(temp("crowd")).unwrap();
    fs::write(dir.join("vitals"), CALM).unwrap();
    // Each keeps a core a little busy.
    let work = "while :; do n=0; while [ $n -lt 4000 ]; do n=$((n+1)); done; sleep 0.03; done";
    let _all: Vec<_> = (0..3).map(|k| agent(&dir, &format!("a{k}"), work)).collect();
    let _guard = guard_of(&dir, &["--max-agents", "2"]);
    let log = || fs::read_to_string(dir.join("history.log")).unwrap_or_default();
    wait_for("the line", || log().contains("3 agents are working at once: 3 in Claude Code"));
    sleep(Duration::from_millis(800));
    assert_eq!(log().matches("working at once:").count(), 1, "{}", log());
    assert!(!dir.join("notes").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn no_new_agents_when_memory_is_gone() {
    let dir = temp("spawn");
    let ask = |vitals: &str| {
        fs::write(dir.join("vitals"), vitals).unwrap();
        let env = format!("AHENO_HOME='{0}' AHENO_TEST_VITALS='{0}/vitals'", dir.display());
        sh(&format!(r#"echo '{{"tool_name":"Agent","tool_input":{{"prompt":"make"}}}}' | {env} '{BIN}' hook"#))
    };
    assert_eq!(ask(CALM), "");
    assert_eq!(ask(HOT), "", "heat alone does not stop new agents");
    assert!(ask(DANGER).contains(r#""permissionDecision":"deny""#));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn commands_that_waited_too_long_do_not_start_together() {
    let dir = fs::canonicalize(temp("herd")).unwrap();
    fs::write(dir.join("vitals"), HOT).unwrap();
    // A job that never ends and keeps two cores busy.
    let spin = "sh -c 'make() { while :; do :; done & while :; do :; done; }; make'";
    let long = agent(&dir, "long", spin);
    let hook = format!("'{BIN}' hook --slots 1 --max-wait 2");
    let ask = format!(
        r#"cd '{}'; echo '{{"tool_name":"Bash","tool_input":{{"command":"make"}}}}' | {hook} > /dev/null"#,
        dir.display()
    );
    sleep(Duration::from_millis(500));
    let mut two: Vec<_> = (0..2).map(|n| agent(&dir, &format!("w{n}"), &ask)).collect();
    two.iter_mut().for_each(|a| assert!(a.wait().unwrap().success()));
    drop(long);
    // The second one keeps only starts of the last 10 seconds in this list.
    let granted = fs::read_to_string(dir.join("granted")).unwrap();
    assert_eq!(granted.lines().count(), 1, "started too close together:\n{granted}");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn strict_mode_stops_every_job_before_the_limit() {
    let mut lab = Lab::new("strict", 13);
    fs::write(lab.dir.join("mode"), "strict").unwrap();
    lab.set(IDLE);
    lab.guard(true);
    wait_for("both jobs on the cool cores", || lab.slowed(1) && lab.slowed(2));
    assert!(!lab.paused(1) && !lab.paused(2), "there is room for both");
    lab.set(BUSY);
    wait_for("both jobs to stop, even the oldest", || lab.paused(1) && lab.paused(2));
    lab.set(IDLE);
    wait_for("both jobs to go on", || !lab.paused(1) && !lab.paused(2));
    assert!(lab.slowed(1) && lab.slowed(2));
    lab.set("1 80 0 1 20");
    wait_for("both jobs to stop when it gets warm", || lab.paused(1) && lab.paused(2));
    lab.signal_guard("KILL");
    let free = |lab: &Lab| !lab.paused(1) && !lab.paused(2) && !lab.slowed(1) && !lab.slowed(2);
    wait_for("everything back after a crash of the guard", || free(&lab));
    lab.set(IDLE);
    lab.guard(true);
    wait_for("the cool cores again", || lab.slowed(1) && lab.slowed(2));
    fs::write(lab.dir.join("mode"), "safe").unwrap();
    wait_for("full speed in safe mode", || free(&lab));
}

#[test]
fn strict_mode_starts_nothing_without_room() {
    let dir = temp("closed");
    fs::write(dir.join("mode"), "strict").unwrap();
    let hook = |vitals: &str, tool: &str| {
        fs::write(dir.join("vitals"), vitals).unwrap();
        let input = format!(r#"{{"tool_name":"{tool}","tool_input":{{"command":"make"}}}}"#);
        let line = format!("echo '{input}' | '{BIN}' hook --max-wait 1");
        let mut c = Command::new("sh");
        c.args(["-c", &line]).env("AHENO_HOME", &dir).env("AHENO_TEST_AGENTS", &dir).env_remove("AHENO_JOB");
        String::from_utf8(c.env("AHENO_TEST_VITALS", dir.join("vitals")).output().unwrap().stdout).unwrap()
    };
    assert_eq!((hook(IDLE, "Bash"), hook(IDLE, "Agent")), (String::new(), String::new()));
    for vitals in [BUSY, "1 80 0 0 65", "1 80 0 1 5", "1 20 0 0 5"] {
        let said = (hook(vitals, "Bash"), hook(vitals, "Agent"));
        assert!(said.0.contains("\"deny\"") && said.0.contains("strict mode"), "{vitals}: {said:?}");
        assert!(said.1.contains("\"deny\"") && said.1.contains("strict mode"), "{vitals}: {said:?}");
    }
    fs::write(dir.join("mode"), "safe").unwrap();
    assert!(!hook(BUSY, "Bash").contains("deny"), "safe mode never refuses a command");
    fs::remove_dir_all(dir).unwrap();
}
