//! `aheno check`: what an agent asks before it starts something heavy.
use crate::{
    keeper, mac, mode,
    policy::{self, Cause, Health, State},
    ui,
};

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

fn quoted(text: &str) -> String {
    serde_json::Value::from(text).to_string()
}

/// Prints the answer and returns the exit code: 0 to go ahead, 75 to wait.
pub fn run(json: bool) -> i32 {
    let v = mac::vitals();
    let state = policy::assess(v, 0, policy::PAUSE_BELOW);
    let (state, answer) = match mode::no_room().filter(|_| mode::strict()) {
        Some(closed) => (closed, Answer::Wait),
        None => (state, Answer::to(state)),
    };
    let ids = keeper::touched();
    let table = if ids.is_empty() { Default::default() } else { mac::processes() };
    let held: Vec<_> = ids.iter().filter_map(|id| table.get(&id.pid).filter(|p| p.id == *id)).collect();
    let word = |p: &mac::Proc| if p.stopped { "paused" } else { "slowed" };
    if json {
        let list: Vec<String> =
            held.iter().map(|p| format!(r#"{{"pid":{},"name":{},"state":"{}"}}"#, p.id.pid, quoted(&p.name), word(p))).collect();
        println!(
            r#"{{"answer":"{}","reason":{},"advice":{},"memory_free_percent":{},"heat":"{}","guard":"{}","mode":"{}","held_back":[{}]}}"#,
            answer.word(),
            quoted(state.why),
            quoted(answer.advice()),
            v.free_pct,
            ui::heat(v.thermal),
            ui::guard_mode(),
            if mode::strict() { "strict" } else { "safe" },
            list.join(",")
        );
    } else {
        println!("{}: {}. {}", answer.word(), state.why, answer.advice());
        for p in held {
            println!("{} for now: {} (pid {}). It continues by itself.", word(p), p.name, p.id.pid);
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
    fn strange_names_stay_valid_json() {
        assert_eq!(quoted("a\"b\\c\n"), r#""a\"b\\c\n""#);
    }
}
