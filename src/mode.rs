//! Two modes. Safe steps in when the Mac struggles. Strict keeps it far away from
//! that: nothing heavy starts without room, and agent jobs give way before the
//! CPU, the heat or the memory gets near its limit.
use crate::{
    mac,
    policy::{self, Cause, Health, State},
};
use std::{fs, io, thread, time::Duration};

fn file() -> std::path::PathBuf {
    crate::home().join("mode")
}

pub fn strict() -> bool {
    fs::read_to_string(file()).is_ok_and(|t| t.trim() == "strict")
}

pub fn set(strict: bool) -> io::Result<()> {
    fs::create_dir_all(crate::home())?;
    fs::write(file(), if strict { "strict\n" } else { "safe\n" })
}

/// Why nothing heavy may start right now. In strict mode this takes a second,
/// because CPU use only exists over time.
pub fn no_room() -> Option<State> {
    if strict() {
        let before = mac::cpu_ticks();
        thread::sleep(Duration::from_secs(1));
        let cpu = mac::cpu_percent(before, mac::cpu_ticks());
        return policy::closed(policy::assess_strict(mac::vitals(), 0, cpu), cpu);
    }
    let s = policy::assess(mac::vitals(), 0, policy::PAUSE_BELOW);
    (s.health == Health::Danger && s.cause == Cause::Memory).then_some(s)
}
