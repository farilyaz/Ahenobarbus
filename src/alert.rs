//! Mac notifications: silence, unless your Mac is overloaded, about to crash or out of storage.
//! What was said is kept in a file, so that a restart of the guard does not repeat it.
use crate::policy;
use std::{
    collections::HashMap,
    env, fs,
    io::Write,
    process::{Command, Stdio},
    thread,
    time::{Duration, UNIX_EPOCH},
};

/// CPU must stay over the cap for this many checks. Short bursts are normal.
const SUSTAINED: u32 = 10;

pub struct Alerts {
    pub enabled: bool,
    over: u32,
    crowded: u32,
    /// What was said, and when, in seconds. For storage it is the size that was named.
    told: HashMap<String, u64>,
}

/// About to crash: at most once a day. Overloaded: at most every three hours.
pub const CRISIS: (&str, u64) = ("crisis", 24 * 3600);
pub const OVERLOAD: (&str, u64) = ("overload", 3 * 3600);
const STORAGE: &str = "storage";

fn file() -> std::path::PathBuf {
    crate::home().join("told")
}

fn seconds() -> u64 {
    UNIX_EPOCH.elapsed().unwrap_or(Duration::ZERO).as_secs()
}

impl Alerts {
    pub fn new(enabled: bool) -> Self {
        let text = fs::read_to_string(file()).unwrap_or_default();
        let told = text.lines().filter_map(|l| l.split_once(' ')).filter_map(|(k, n)| Some((k.into(), n.parse().ok()?)));
        Self { enabled, over: 0, crowded: 0, told: told.collect() }
    }

    /// Has CPU just been over the cap for long enough to mention?
    pub fn cpu_over(&mut self, percent: u32, cap: u32) -> bool {
        self.over = if percent > cap { self.over.saturating_add(1) } else { 0 };
        self.over == SUSTAINED
    }

    /// Have too many agents been working for long enough to mention?
    pub fn too_many(&mut self, busy: usize, max: usize) -> bool {
        self.crowded = if busy > max { self.crowded.saturating_add(1) } else { 0 };
        self.crowded == 3
    }

    fn due(&self, (kind, gap): (&str, u64), now: u64) -> bool {
        self.told.get(kind).is_none_or(|at| now.saturating_sub(*at) >= gap)
    }

    fn remember(&mut self, kind: &str, value: Option<u64>) {
        match value {
            Some(n) => _ = self.told.insert(kind.into(), n),
            None => _ = self.told.remove(kind),
        }
        let text: String = self.told.iter().map(|(k, n)| format!("{k} {n}\n")).collect();
        let _ = fs::write(file(), text);
    }

    /// True if it was shown.
    pub fn send(&mut self, kind: (&str, u64), title: &str, text: &str) -> bool {
        let show_it = self.enabled && self.due(kind, seconds());
        if show_it {
            self.remember(kind.0, Some(seconds()));
            show(title, text);
        }
        show_it
    }

    /// Storage runs low: once at every step, until there is plenty again.
    pub fn storage(&mut self, free_mb: u64) -> Option<String> {
        let told = self.told.get(STORAGE).copied();
        if told.is_some() && free_mb >= policy::STORAGE_FINE {
            self.remember(STORAGE, None);
        }
        let step = policy::storage(free_mb, told).filter(|_| self.enabled)?;
        self.remember(STORAGE, Some(step));
        let text = format!(
            "Only {:.1} GB of storage is left. Your agents can use that up soon, and then your Mac may hang. Empty the Trash, or delete old builds and downloads.",
            free_mb as f64 / 1000.0
        );
        show("ahenobarbus: your storage is almost full", &text);
        Some(text)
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
    show(
        "ahenobarbus",
        "Notifications work. You only hear from me when your Mac is overloaded, about to crash, or almost out of storage.",
    );
    thread::sleep(Duration::from_secs(1));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet() -> Alerts {
        Alerts { enabled: true, over: 0, crowded: 0, told: HashMap::new() }
    }

    #[test]
    fn a_short_burst_is_ignored_and_a_long_one_is_mentioned_once() {
        let mut a = quiet();
        assert!((0..9).all(|_| !a.cpu_over(90, 75)));
        assert!(!a.cpu_over(50, 75));
        assert_eq!((0..50).filter(|_| a.cpu_over(90, 75)).count(), 1);
        assert!(!a.cpu_over(75, 75), "at the cap is fine");
    }
    #[test]
    fn a_crowd_is_mentioned_once_until_it_is_gone() {
        let mut a = quiet();
        assert_eq!((0..50).filter(|_| a.too_many(6, 4)).count(), 1);
        assert!(!a.too_many(4, 4));
        assert_eq!((0..50).filter(|_| a.too_many(5, 4)).count(), 1);
    }
    #[test]
    fn each_kind_has_its_own_pause() {
        let mut a = quiet();
        assert!(a.due(OVERLOAD, 100_000) && a.due(CRISIS, 100_000));
        a.told.insert("overload".into(), 100_000);
        assert!(!a.due(OVERLOAD, 110_799) && a.due(OVERLOAD, 110_800));
        assert!(a.due(CRISIS, 100_001), "a crash is worth a second one");
    }
}
