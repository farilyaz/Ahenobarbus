//! Mac notifications, kept rare enough that you never want to turn them off.
use std::{
    collections::HashMap,
    env, fs,
    io::Write,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const COOLDOWN: Duration = Duration::from_secs(300);
/// CPU must stay over the cap for this many checks. Short bursts are normal.
const SUSTAINED: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Cpu,
    Heat,
    Memory,
    Paused,
}

pub struct Alerts {
    pub enabled: bool,
    over: u32,
    last: HashMap<Kind, Instant>,
}

impl Alerts {
    pub fn new(enabled: bool) -> Self {
        Self { enabled, over: 0, last: HashMap::new() }
    }

    /// Has CPU just been over the cap for long enough to mention?
    pub fn cpu_over(&mut self, percent: u32, cap: u32) -> bool {
        self.over = if percent > cap { self.over.saturating_add(1) } else { 0 };
        self.over == SUSTAINED
    }

    fn due(&mut self, kind: Kind, now: Instant) -> bool {
        if self.last.get(&kind).is_some_and(|t| now.duration_since(*t) < COOLDOWN) {
            return false;
        }
        self.last.insert(kind, now);
        true
    }

    pub fn send(&mut self, kind: Kind, title: &str, text: &str) {
        if self.enabled && self.due(kind, Instant::now()) {
            show(title, text);
        }
    }
}

/// The text is passed as arguments, never as script, so a strange process name
/// cannot run anything.
fn show(title: &str, text: &str) {
    if let Some(path) = env::var_os("AHENO_TEST_NOTIFY") {
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{title}: {text}");
        }
        return;
    }
    let child = Command::new("/usr/bin/osascript")
        .args(["-e", "on run argv", "-e", "display notification (item 1 of argv) with title (item 2 of argv)", "-e", "end run"])
        .args([text, title])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(mut child) = child {
        thread::spawn(move || child.wait());
    }
}

pub fn test() {
    show("Ahenobarbus", "Notifications work. You will only hear from me when it matters.");
    thread::sleep(Duration::from_secs(1));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_burst_is_ignored_and_a_long_one_is_mentioned_once() {
        let mut a = Alerts::new(true);
        assert!((0..9).all(|_| !a.cpu_over(90, 75)));
        assert!(!a.cpu_over(50, 75));
        assert_eq!((0..50).filter(|_| a.cpu_over(90, 75)).count(), 1);
        assert!(!a.cpu_over(75, 75), "at the cap is fine");
    }
    #[test]
    fn each_kind_waits_five_minutes() {
        let (mut a, now) = (Alerts::new(true), Instant::now());
        assert!(a.due(Kind::Cpu, now));
        assert!(!a.due(Kind::Cpu, now + Duration::from_secs(299)));
        assert!(a.due(Kind::Heat, now), "kinds are separate");
        assert!(a.due(Kind::Cpu, now + Duration::from_secs(300)));
    }
}
