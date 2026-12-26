//! `aheno run`: heavy commands take turns. Turns are file locks, so macOS frees
//! them even if we crash.
use crate::{mac, mode};
use std::{
    fs::{File, OpenOptions},
    io,
    os::{fd::AsRawFd, unix::process::ExitStatusExt},
    process::{Command, ExitStatus},
    sync::atomic::{AtomicI32, Ordering},
    thread,
    time::{Duration, Instant},
};

static CHILD: AtomicI32 = AtomicI32::new(0);
extern "C" fn forward(sig: i32) {
    let pid = CHILD.load(Ordering::Relaxed);
    if pid > 0 {
        // A paused job only hears the signal once it continues.
        unsafe { libc::kill(pid, sig) };
        unsafe { libc::kill(pid, libc::SIGCONT) };
    }
}

fn open(name: &str) -> io::Result<File> {
    std::fs::create_dir_all(crate::home())?;
    OpenOptions::new().create(true).truncate(false).write(true).open(crate::home().join(format!("{name}.lock")))
}

pub fn try_lock(name: &str) -> io::Result<Option<File>> {
    let f = open(name)?;
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(Some(f));
    }
    match io::Error::last_os_error() {
        e if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
        e => Err(e),
    }
}

fn free_slot(slots: usize) -> io::Result<Option<File>> {
    for i in 0..slots {
        if let Some(f) = try_lock(&format!("slot-{i}"))? {
            return Ok(Some(f));
        }
    }
    Ok(None)
}

/// One heavy job per 8 GB of memory.
pub fn default_slots() -> usize {
    ((mac::ram() >> 30) / 8).max(1) as usize
}

/// Waits for the job, and explains a pause to whoever started it. To an agent a
/// silent job looks stuck, and it might kill or restart it.
fn wait(pid: i32) -> io::Result<ExitStatus> {
    let (mut paused, mut told) = (false, false);
    loop {
        // While paused we look for ourselves, as macOS does not reliably say when
        // a job continues.
        let how = if paused { libc::WNOHANG } else { libc::WUNTRACED };
        let mut status = 0;
        match unsafe { libc::waitpid(pid, &mut status, how) } {
            0 => {
                if mac::is_stopped(pid) {
                    thread::sleep(Duration::from_millis(100));
                } else {
                    paused = false;
                    if told {
                        eprintln!("aheno: continuing");
                    }
                }
            }
            n if n < 0 => match io::Error::last_os_error() {
                e if e.kind() == io::ErrorKind::Interrupted => {}
                e => return Err(e),
            },
            _ if libc::WIFSTOPPED(status) => {
                paused = true;
                // A rest of a few seconds, again and again, is nothing to tell.
                told = !crate::handover::slowed().contains(&pid);
                if !told {
                    continue;
                }
                // The running guard holds this lock.
                let who = if matches!(try_lock("guard"), Ok(None)) { "to protect this Mac" } else { "by another program" };
                eprintln!("aheno: paused {who}. The job is safe and continues by itself. Do not kill or restart it.");
            }
            _ => return Ok(ExitStatus::from_raw(status)),
        }
    }
}

/// Stands in line until it is this job's turn. It ends when the file is closed.
fn turn(slots: usize, max_wait: Duration) -> io::Result<Option<File>> {
    let slots = if mode::strict() { 1 } else { slots };
    let mut told = false;
    let mut tell = |why: &str| {
        if !told {
            eprintln!("aheno: waiting, {why}");
            told = true;
        }
    };
    // Not the line of the hook: this one can take as long as the job ahead does.
    let line = loop {
        match try_lock("run-line")? {
            Some(f) => break f,
            None => tell("other jobs are ahead"),
        }
        thread::sleep(Duration::from_millis(100));
    };
    let turn = loop {
        match free_slot(slots)? {
            Some(f) => break Some(f),
            None => tell(&format!("{slots} heavy job(s) already running")),
        }
        thread::sleep(Duration::from_millis(100));
    };
    let since = Instant::now();
    // Heat can last for hours, so it never holds a job back. Low memory passes.
    // In strict mode everything counts, for as long as it lasts.
    while let Some(state) = mode::no_room() {
        let strict = mode::strict();
        if !strict && since.elapsed() >= max_wait {
            break;
        }
        tell(&if strict { format!("strict mode: {}", state.why) } else { "your Mac is almost out of memory".into() });
        thread::sleep(Duration::from_millis(500));
    }
    drop(line);
    Ok(turn)
}

pub fn run(slots: usize, max_wait: Duration, cmd: &[String]) -> io::Result<i32> {
    // A job inside a job already has a turn. Waiting again would deadlock.
    let nested = std::env::var_os("AHENO_JOB").is_some();
    // Without a place to write, for example on a full disk, nobody can take turns.
    // The command matters more.
    let turn = match nested {
        true => None,
        false => turn(slots, max_wait).unwrap_or_else(|e| {
            eprintln!("aheno: not waiting for a turn: {}: {e}", crate::home().display());
            None
        }),
    };
    let child = match Command::new(&cmd[0]).args(&cmd[1..]).env("AHENO_JOB", "1").spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("aheno: {}: {e}", cmd[0]);
            return Ok(if e.kind() == io::ErrorKind::NotFound { 127 } else { 126 });
        }
    };
    CHILD.store(child.id() as i32, Ordering::Relaxed);
    // Others should not wait for hours. The guard slows or pauses this one when it has to.
    if let Some(turn) = turn.filter(|_| !mode::strict()) {
        let long = std::env::var("AHENO_TEST_LONG").ok().and_then(|s| s.parse().ok()).unwrap_or(600);
        thread::spawn(move || {
            thread::sleep(Duration::from_secs(long));
            drop(turn);
        });
    }
    unsafe {
        // Ctrl-C already reaches the child through the terminal.
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGQUIT, libc::SIG_IGN);
        for s in [libc::SIGTERM, libc::SIGHUP] {
            libc::signal(s, forward as extern "C" fn(i32) as libc::sighandler_t);
        }
    }
    let status = wait(child.id() as i32)?;
    Ok(status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0)))
}
