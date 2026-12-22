//! `aheno run`: heavy commands take turns. Turns are file locks, so macOS frees
//! them even if we crash.
use crate::{
    mac,
    policy::{self, Cause, Health, State},
};
use std::{
    fs::{File, OpenOptions},
    io,
    os::{fd::AsRawFd, unix::process::ExitStatusExt},
    process::Command,
    sync::atomic::{AtomicI32, Ordering},
    thread,
    time::{Duration, Instant},
};

static CHILD: AtomicI32 = AtomicI32::new(0);
extern "C" fn forward(sig: i32) {
    let pid = CHILD.load(Ordering::Relaxed);
    if pid > 0 {
        unsafe { libc::kill(pid, sig) };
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

pub fn run(slots: usize, max_wait: Duration, cmd: &[String]) -> io::Result<i32> {
    // A job inside a job already has a turn. Waiting again would deadlock.
    let nested = std::env::var_os("AHENO_JOB").is_some();
    let mut _turn = None;
    if !nested {
        let mut told = false;
        let mut tell = |why: &str| {
            if !told {
                eprintln!("aheno: waiting, {why}");
                told = true;
            }
        };
        let line = loop {
            match try_lock("line")? {
                Some(f) => break f,
                None => tell("other jobs are ahead"),
            }
            thread::sleep(Duration::from_millis(100));
        };
        _turn = loop {
            match free_slot(slots)? {
                Some(f) => break Some(f),
                None => tell(&format!("{slots} heavy job(s) already running")),
            }
            thread::sleep(Duration::from_millis(100));
        };
        let since = Instant::now();
        // Heat can last for hours, so it never holds a job back. Low memory passes.
        let full = || {
            matches!(
                policy::assess(mac::vitals(), 0, policy::PAUSE_BELOW),
                State { health: Health::Danger, cause: Cause::Memory, .. }
            )
        };
        while full() && since.elapsed() < max_wait {
            tell("your Mac is almost out of memory");
            thread::sleep(Duration::from_millis(500));
        }
        drop(line);
    }
    let mut child = match Command::new(&cmd[0]).args(&cmd[1..]).env("AHENO_JOB", "1").spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("aheno: {}: {e}", cmd[0]);
            return Ok(if e.kind() == io::ErrorKind::NotFound { 127 } else { 126 });
        }
    };
    CHILD.store(child.id() as i32, Ordering::Relaxed);
    unsafe {
        // Ctrl-C already reaches the child through the terminal.
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGQUIT, libc::SIG_IGN);
        for s in [libc::SIGTERM, libc::SIGHUP] {
            libc::signal(s, forward as extern "C" fn(i32) as libc::sighandler_t);
        }
    }
    let status = child.wait()?;
    Ok(status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0)))
}
