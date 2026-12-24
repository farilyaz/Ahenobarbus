//! The safety net. A tiny helper process remembers what is paused or slowed. If
//! the guard dies for any reason, even `kill -9`, the pipe closes and everything
//! resumes.
use crate::mac::{self, Id};
use std::{
    collections::HashSet,
    fs,
    io::{self, BufRead, Write},
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
};

fn file() -> PathBuf {
    crate::home().join("paused")
}

pub fn parse(s: &str) -> Option<Id> {
    let (pid, start) = s.split_once(' ')?;
    Some(Id { pid: pid.parse().ok()?, start: start.parse().ok()? })
}

pub struct Keeper {
    pipe: ChildStdin,
    _child: Child,
}

impl Keeper {
    pub fn start() -> io::Result<Self> {
        let mut child = Command::new(std::env::current_exe()?)
            .arg("__keeper")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .process_group(0) // Ctrl-C in the guard's terminal must not reach it
            .spawn()?;
        Ok(Self { pipe: child.stdin.take().expect("piped"), _child: child })
    }
    /// One write per message, so a kill halfway cannot leave half a message.
    fn tell(&mut self, what: char, id: Id) -> io::Result<()> {
        self.pipe.write_all(format!("{what}{} {}\n", id.pid, id.start).as_bytes())
    }
    /// The next guard may take over what is paused. Wait for it for a moment.
    pub fn hand_over(&mut self) -> io::Result<()> {
        self.tell('u', Id { pid: 0, start: 0 })
    }
    /// Must succeed before anything is paused.
    pub fn hold(&mut self, id: Id) -> io::Result<()> {
        self.tell('+', id)
    }
    pub fn slow(&mut self, id: Id) -> io::Result<()> {
        self.tell('s', id)
    }
    pub fn unslow(&mut self, id: Id) -> io::Result<()> {
        self.tell('n', id)
    }
    pub fn free(&mut self, id: Id) -> io::Result<()> {
        self.tell('-', id)
    }
}

pub fn main() {
    for s in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        unsafe { libc::signal(s, libc::SIG_IGN) };
    }
    let mut held: HashSet<Id> = HashSet::new();
    let mut slowed: HashSet<Id> = HashSet::new();
    let mut handing_over = false;
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        let Some(id) = line.get(1..).and_then(parse) else { continue };
        match line.as_bytes()[0] {
            b'+' => held.insert(id),
            b'-' => held.remove(&id),
            b's' => slowed.insert(id),
            b'u' => {
                handing_over = true;
                continue;
            }
            _ => slowed.remove(&id),
        };
        let list: String = held.union(&slowed).map(|i| format!("{} {}\n", i.pid, i.start)).collect();
        let _ = fs::write(file(), list);
    }
    if handing_over && crate::handover::taken() {
        return;
    }
    restore(held.union(&slowed).copied());
    let _ = fs::remove_file(file());
}

fn restore(ids: impl Iterator<Item = Id>) -> usize {
    ids.filter(|id| {
        mac::set_slow(*id, false);
        mac::signal(*id, libc::SIGCONT)
    })
    .count()
}

/// Everything the guard is holding back right now.
pub fn touched() -> Vec<Id> {
    fs::read_to_string(file()).unwrap_or_default().lines().filter_map(parse).collect()
}

/// `aheno resume`: last resort if even the keeper was killed.
pub fn resume_all() -> usize {
    crate::byhand::clear();
    restore(touched().into_iter())
}
