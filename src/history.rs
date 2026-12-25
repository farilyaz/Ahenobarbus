//! `aheno log`: what the guard and the hook did, or a summary of today.
use crate::{mac, ui};
use std::fs;

/// What the lines of one day add up to.
#[derive(Debug, Default, PartialEq)]
struct Day {
    waited: u64,
    seconds: u64,
    slowed: u64,
    /// To the slower cores, for a minute or more.
    moved: u64,
    paused: u64,
    refused: u64,
    /// Seconds.
    warm: u64,
    /// How often the Mac got into trouble.
    trouble: u64,
}

fn add_up<'a>(lines: impl Iterator<Item = &'a str>) -> Day {
    let mut d = Day::default();
    for text in lines.filter_map(|l| l.split_once("  ").map(|(_, text)| text)) {
        // `cargo test waited 12 s, other heavy jobs were already running`
        let waited = text.split_once(" waited ").and_then(|(_, r)| r.split(' ').next()?.parse::<u64>().ok());
        if let Some(seconds) = waited {
            (d.waited, d.seconds) = (d.waited + 1, d.seconds + seconds);
        } else if let Some(rest) = text.strip_prefix("the Mac was warm for ") {
            d.warm += rest.split(' ').next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        } else if text.starts_with("slowed ") || text.starts_with("easing off ") {
            d.slowed += 1;
        } else if text.contains(" ran on the slower cores for ") {
            d.moved += 1;
        } else if text.starts_with("paused ") {
            d.paused += 1;
        } else if text.starts_with("refused ") || text.starts_with("did not start ") {
            d.refused += 1;
        } else if text.contains("% of memory free)") || text.contains("% memory free)") {
            d.trouble += 1;
        }
    }
    d
}

fn times(n: u64) -> String {
    match n {
        1 => "once".into(),
        n => format!("{n} times"),
    }
}

fn long(seconds: u64) -> String {
    match seconds {
        s if s < 120 => format!("{s} seconds"),
        s if s < 7200 => format!("{} minutes", s / 60),
        s => format!("{:.1} hours", s as f64 / 3600.0),
    }
}

fn sentences(d: &Day) -> Vec<String> {
    let mut out = vec![];
    let commands = |n: u64| format!("{n} heavy command{}", if n == 1 { "" } else { "s" });
    if d.trouble > 0 {
        out.push(format!("Your Mac ran into trouble {}.", times(d.trouble)));
    }
    if d.warm > 0 {
        out.push(format!("It was warm for {} in all.", long(d.warm)));
    }
    if d.waited > 0 {
        out.push(format!("{} waited for room, {} in all.", commands(d.waited), long(d.seconds)));
    }
    if d.slowed > 0 {
        out.push(format!("Jobs were slowed {}.", times(d.slowed)));
    }
    if d.moved > 0 {
        out.push(format!("Jobs ran on the slower cores {}, for a minute or more.", times(d.moved)));
    }
    if d.paused > 0 {
        out.push(format!("Jobs were paused {}, and nothing was lost.", times(d.paused)));
    }
    if d.refused > 0 {
        out.push(format!("Something new was turned away {}, for lack of room.", times(d.refused)));
    }
    out
}

/// Only numbers and what kind of Mac it is: no names of jobs, files, apps or people.
fn report<'a>(mac: &str, lines: impl Iterator<Item = &'a str> + Clone) -> String {
    let days: std::collections::BTreeSet<&str> =
        lines.clone().filter_map(|l| l.get(..10)).filter(|d| d.starts_with("20")).collect();
    let all = sentences(&add_up(lines));
    let what = if all.is_empty() { "Nothing had to be held back.".into() } else { all.join("\n") };
    let days = match days.len() {
        1 => "1 day".into(),
        n => format!("{n} days"),
    };
    format!("{mac}\nIn {days} with something in the log:\n{what}")
}

/// `aheno log --share`: nothing is sent, it is only printed.
pub fn share() {
    let read = |name| fs::read_to_string(crate::home().join(name)).unwrap_or_default();
    let (old, new) = (read("history.old"), read("history.log"));
    let mac = format!(
        "aheno {}, macOS {}, {}, {} GB of memory, protection {}",
        env!("CARGO_PKG_VERSION"),
        mac::sysctl_text("kern.osproductversion"),
        mac::sysctl_text("hw.model"),
        mac::ram() >> 30,
        ui::guard_mode()
    );
    println!("{}", report(&mac, old.lines().chain(new.lines())));
    if ui::can_be_live() {
        println!("\nNothing was sent. If you like, copy this and add how your Mac feels now:\nhttps://github.com/farilyaz/ahenobarbus/issues/new?template=how-it-went.yml");
    }
}

pub fn show(today: bool) {
    let text = fs::read_to_string(crate::home().join("history.log")).unwrap_or_default();
    if today {
        let day = mac::clock().chars().take(10).collect::<String>();
        let old = fs::read_to_string(crate::home().join("history.old")).unwrap_or_default();
        let all = sentences(&add_up(old.lines().chain(text.lines()).filter(|l| l.starts_with(&day))));
        println!("{}", if all.is_empty() { "A quiet day so far. Nothing had to be held back.".into() } else { all.join("\n") });
        let big = crate::sizes::biggest(3);
        if !big.is_empty() {
            println!("These usually need the most memory: {}.", big.join(", "));
        }
    } else {
        let lines: Vec<&str> = text.lines().collect();
        if lines.is_empty() {
            println!("Nothing has happened yet.");
        }
        lines[lines.len().saturating_sub(30)..].iter().for_each(|l| println!("{l}"));
    }
    if ui::guard_mode() == "off" {
        println!("Protection is off, so nothing is watched. Turn it on with: aheno setup");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_has_no_names() {
        let log = "2026-12-24 01:00:01  paused secret.py (pid 4, 900 MB): memory is running out
2026-12-25 01:01:00  make secret waited 100 s, other heavy jobs were already running
2026-12-25 01:02:00  notified you: too much is running. Secret uses 2.0 GB.";
        let text = report("aheno 1, Mac14,2", log.lines());
        assert!(text.contains("In 2 days") && text.contains("paused once") && text.contains("1 heavy command waited"), "{text}");
        assert!(!text.to_lowercase().contains("secret"), "{text}");
        assert!(mac::sysctl_text("kern.osproductversion").contains('.') && !mac::sysctl_text("hw.model").is_empty());
        assert_eq!(mac::sysctl_text("no.such.name"), "");
    }
    #[test]
    fn a_day_adds_up() {
        let log = "2026-12-24 01:00:00  memory is running out (9% of memory free)
2026-12-24 01:00:01  paused make (pid 4, 900 MB): memory is running out
2026-12-24 01:00:09  resumed make (pid 4, 900 MB) after 8s
2026-12-24 01:01:00  cargo test waited 100 s, other heavy jobs were already running
2026-12-24 01:02:00  pytest waited 80 s, memory was almost out
2026-12-24 01:03:00  slowed kaggle (pid 5, 39 MB): memory is getting tight
2026-12-24 01:03:20  cargo test ran on the slower cores for 240 s
2026-12-24 01:03:30  the Mac was warm for 600 s, and is cool again
2026-12-24 01:04:00  refused one more agent: memory is running out";
        let d = add_up(log.lines());
        assert_eq!(d, Day { waited: 2, seconds: 180, slowed: 1, moved: 1, paused: 1, refused: 1, warm: 600, trouble: 1 });
        assert_eq!(sentences(&d)[1], "It was warm for 10 minutes in all.");
        assert_eq!(sentences(&d)[2], "2 heavy commands waited for room, 3 minutes in all.");
        assert!(sentences(&Day::default()).is_empty());
    }
}
