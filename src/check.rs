//! `aheno check`: what an agent asks before it starts something heavy.
use crate::{
    guard,
    handover::{self, Now},
    jobs, mac, mode,
    policy::{self, Cause, Health, State},
    ui,
};
use serde_json::json;

/// "Try again later" in the list of standard exit codes.
const WAIT_CODE: i32 = 75;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Go,
    Careful,
    Wait,
}

impl Answer {
    /// Heat can last for hours, so it asks for care. Only low memory says wait.
    fn to(state: State) -> Self {
        match (state.health, state.cause) {
            (Health::Calm, _) => Answer::Go,
            (Health::Danger, Cause::Memory) => Answer::Wait,
            _ => Answer::Careful,
        }
    }
    fn word(self) -> &'static str {
        match self {
            Answer::Go => "go",
            Answer::Careful => "careful",
            Answer::Wait => "wait",
        }
    }
    fn advice(self) -> &'static str {
        match self {
            Answer::Go => "Start heavy work with: aheno run <command>",
            Answer::Careful => "Start one heavy job at a time, with: aheno run <command>",
            Answer::Wait => "Do something light, and check again in a minute.",
        }
    }
}

fn plural(n: usize) -> String {
    format!("{n} job{}", if n == 1 { "" } else { "s" })
}

/// What happens about it, in one or two sentences.
fn handling(guard: &str, slowed: usize, paused: usize) -> String {
    let done = match (slowed, paused) {
        _ if guard == "watching only" => return "Nothing: the guard only watches and writes a log.".into(),
        _ if guard != "on" => {
            return "Nothing: the guard is off. If this Mac struggles, ask the person whether to turn it on with: aheno setup"
                .into()
        }
        (0, 0) => return "Nothing is held back.".into(),
        (s, 0) => format!("slowed {}", plural(s)),
        (0, p) => format!("paused {}", plural(p)),
        (s, p) => format!("slowed {} and paused {p}", plural(s)),
    };
    format!("aheno {done}. They continue by themselves, so do not kill or restart them.")
}

/// Prints the answer and returns the exit code: 0 to go ahead, 75 to wait.
pub fn run(json: bool) -> i32 {
    let v = mac::vitals();
    let state = policy::assess(v, 0, policy::PAUSE_BELOW);
    let (state, answer) = match mode::no_room().filter(|_| mode::strict()) {
        Some(closed) => (closed, Answer::Wait),
        None => (state, Answer::to(state)),
    };
    let held = handover::now();
    let paused = held.iter().filter(|h| h.paused).count();
    let handled = handling(ui::guard_mode(), held.len() - paused, paused);
    let short = state.cause == Cause::Memory;
    let table = if held.is_empty() && !short { Default::default() } else { mac::processes() };
    // The agent that asks may have started some of them.
    let me = jobs::owner(std::process::id() as i32, &table);
    let own = |h: &Now| me.pid > 0 && jobs::owner(h.id.pid, &table) == me;
    let word = |h: &Now| if h.paused { "paused" } else { "slowed" };
    let apps = if short { guard::app_sizes(&table) } else { vec![] };
    let apps: Vec<_> = apps.into_iter().filter(|(_, mem)| *mem > 512 << 20).take(3).collect();
    if json {
        let held: Vec<_> = held
            .iter()
            .map(|h| {
                json!({ "pid": h.id.pid, "name": h.name, "state": word(h), "why": h.why, "seconds": h.seconds,
                    "started_by_you": own(h) })
            })
            .collect();
        let apps: Vec<_> = apps.iter().map(|(app, mem)| json!({ "name": app, "memory_mb": mem >> 20 })).collect();
        let out = json!({ "answer": answer.word(), "reason": state.why, "advice": answer.advice(), "handling": handled,
            "memory_free_percent": v.free_pct, "heat": ui::heat(v.thermal), "guard": ui::guard_mode(),
            "mode": if mode::strict() { "strict" } else { "safe" }, "held_back": held, "biggest_apps": apps });
        println!("{out}");
    } else {
        println!("{}: {}. {}", answer.word(), state.why, answer.advice());
        println!("handling: {handled}");
        for h in &held {
            let own = if own(h) { ", started by you" } else { "" };
            let why = if h.why.is_empty() { String::new() } else { format!(": {}", h.why) };
            println!("  {} for {} s: {} (pid {}{own}){why}", word(h), h.seconds, h.name, h.id.pid);
        }
        if !apps.is_empty() {
            let apps: Vec<_> = apps.iter().map(|(app, mem)| format!("{app} {}", guard::gb(*mem))).collect();
            println!("biggest apps: {}. Only a person can close them.", apps.join(", "));
        }
    }
    if answer == Answer::Wait {
        WAIT_CODE
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::{assess, Vitals};

    #[test]
    fn only_low_memory_says_wait() {
        let ask =
            |free_pct, thermal| Answer::to(assess(Vitals { level: 1, free_pct, swap_used: 0, thermal, disk_mb: 99_999 }, 0, 15));
        assert_eq!(ask(80, 0), Answer::Go);
        assert_eq!(ask(80, 3), Answer::Careful);
        assert_eq!(ask(20, 0), Answer::Careful);
        assert_eq!(ask(10, 0), Answer::Wait);
        assert_eq!(ask(10, 3), Answer::Wait);
    }
    #[test]
    fn says_what_happens_about_it() {
        assert_eq!(handling("on", 0, 0), "Nothing is held back.");
        assert!(handling("on", 1, 0).starts_with("aheno slowed 1 job. "));
        assert!(handling("on", 2, 1).starts_with("aheno slowed 2 jobs and paused 1. "));
        assert!(handling("off", 0, 0).contains("aheno setup"));
        assert!(!handling("watching only", 0, 0).contains("aheno setup"));
    }
}
