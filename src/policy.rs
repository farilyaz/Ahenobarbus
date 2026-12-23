//! The decisions, kept free of system calls so they can be tested exactly.
use crate::mac::Id;
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub struct Vitals {
    pub level: i32,
    pub free_pct: i32,
    pub swap_used: u64,
    pub thermal: u64,
    /// Free space on the disk, which swap needs to grow.
    pub disk_mb: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Calm,
    Strained,
    Danger,
}

/// What is wrong. Heat and memory need different cures: slowing a job cools the
/// Mac, but only pausing it stops it from taking more memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    Nothing,
    Heat,
    /// Too many agents at once. Nothing is wrong yet, so slowing is enough.
    Crowd,
    Memory,
    /// Only in strict mode: CPU is close to the most we allow.
    Cpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub health: Health,
    pub cause: Cause,
    pub why: &'static str,
}

const FAST_SWAP: u64 = 512 << 20;
/// With less room than this, swap can fill the disk. macOS then starts to kill programs.
const SMALL_DISK: u64 = 5_000;
/// Percent of memory free.
pub const PAUSE_BELOW: i32 = 15;

/// macOS reports memory "warning" (level 2) for hours on a small Mac that feels
/// fine, so that level alone never counts as danger.
pub fn assess(v: Vitals, swap_growth: u64, pause_below: i32) -> State {
    let s = |health, cause, why| State { health, cause, why };
    if v.level >= 4 {
        s(Health::Danger, Cause::Memory, "memory pressure is critical")
    } else if v.free_pct <= pause_below {
        s(Health::Danger, Cause::Memory, "memory is running out")
    } else if v.level >= 2 && swap_growth >= FAST_SWAP {
        s(Health::Danger, Cause::Memory, "swap is growing fast")
    } else if v.disk_mb < SMALL_DISK && swap_growth >= 64 << 20 {
        s(Health::Danger, Cause::Memory, "the disk is almost too full for swap")
    } else if v.thermal >= 2 {
        s(Health::Danger, Cause::Heat, "the Mac is overheating")
    } else if v.thermal >= 1 {
        s(Health::Strained, Cause::Heat, "getting warm")
    } else if v.free_pct < pause_below + 10 || swap_growth >= FAST_SWAP / 3 {
        s(Health::Strained, Cause::Memory, "memory is getting tight")
    } else if v.disk_mb < SMALL_DISK {
        s(Health::Strained, Cause::Memory, "the disk is almost full")
    } else {
        s(Health::Calm, Cause::Nothing, "fine")
    }
}

/// Strict mode keeps CPU below 90%, so it has to act before that.
pub const CPU_STOP: u32 = 85;
const CPU_HIGH: u32 = 70;
const CPU_ROOM: u32 = 60;

/// Strict mode: warm already counts as danger, and so does a busy CPU.
pub fn assess_strict(v: Vitals, swap_growth: u64, cpu: u32) -> State {
    let normal = assess(v, swap_growth, PAUSE_BELOW);
    let s = |health, cause, why| State { health, cause, why };
    match normal {
        State { health: Health::Danger, .. } => normal,
        _ if v.thermal >= 1 => s(Health::Danger, Cause::Heat, "the Mac is getting warm"),
        _ if cpu >= CPU_STOP => s(Health::Danger, Cause::Cpu, "CPU is near its limit"),
        State { health: Health::Strained, .. } => normal,
        _ if cpu >= CPU_HIGH => s(Health::Strained, Cause::Cpu, "CPU is busy"),
        _ => normal,
    }
}

/// Strict mode starts something heavy only on a calm Mac with CPU to spare.
pub fn closed(s: State, cpu: u32) -> Option<State> {
    if s.health == Health::Calm && cpu >= CPU_ROOM {
        return Some(State { health: Health::Strained, cause: Cause::Cpu, why: "CPU is busy" });
    }
    (s.health != Health::Calm).then_some(s)
}

#[derive(Clone, Debug)]
pub struct Job {
    pub id: Id,
    pub paused_for: Option<Duration>,
    /// Recently resumed or restored, so leave it alone for a while.
    pub grace: bool,
    pub slowed_for: Option<Duration>,
    /// Using a lot of CPU, so slowing it would help.
    pub hungry: bool,
    /// Yours, not an agent's: held back last, let go first, and never slowed.
    pub local: bool,
    /// An app you allowed us to pause. Only low memory touches it.
    pub app: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Slow(Id),
    Restore(Id),
    Pause(Id),
    Resume(Id),
    Wait,
}

/// One small step at a time. The oldest job runs at full speed unless the Mac is hot: on a busy
/// Mac a slowed job can almost stop, and if every job were slowed none would
/// finish and free its memory. No job is held back longer than `max_pause` at once.
pub fn decide(state: State, jobs: &[Job], max_pause: Duration) -> Action {
    let oldest = jobs.iter().filter(|j| j.paused_for.is_none()).min_by_key(|j| (j.local, j.id.start));
    // Yours come back first.
    let next_back = jobs.iter().filter(|j| j.paused_for.is_some()).min_by_key(|j| (!j.local, j.id.start));
    let calm = state.health == Health::Calm;
    let danger = state.health == Health::Danger;
    if let Some(job) = next_back {
        if calm || oldest.is_none() {
            return Action::Resume(job.id);
        }
        if let Some(late) = jobs.iter().find(|j| j.paused_for.is_some_and(|d| d >= max_pause)) {
            return Action::Resume(late.id);
        }
    }
    if calm {
        let slowed = jobs.iter().filter(|j| j.slowed_for.is_some()).min_by_key(|j| j.id.start);
        return slowed.map_or(Action::Wait, |j| Action::Restore(j.id));
    }
    let keep = oldest.map(|j| j.id);
    // Efficient cores make far less heat, so on a hot Mac even the oldest stays there.
    let hot = danger && state.cause == Cause::Heat;
    let too_long =
        |j: &&Job| !hot && j.slowed_for.is_some_and(|d| d >= max_pause || Some(j.id) == keep) && j.paused_for.is_none();
    if let Some(job) = jobs.iter().filter(too_long).min_by_key(|j| j.id.start) {
        return Action::Restore(job.id);
    }
    if matches!(state.cause, Cause::Heat | Cause::Crowd) {
        let next = jobs
            .iter()
            .filter(|j| {
                j.hungry
                    && !j.local
                    && !j.grace
                    && j.slowed_for.is_none()
                    && j.paused_for.is_none()
                    && (hot || Some(j.id) != keep)
            })
            .max_by_key(|j| j.id.start);
        if let Some(job) = next {
            return Action::Slow(job.id);
        }
    }
    if danger {
        // Pausing something idle would not cool anything.
        let helps = |j: &Job| state.cause != Cause::Heat || ((j.hungry || j.slowed_for.is_some()) && !j.local);
        let newest = jobs
            .iter()
            .filter(|j| helps(j))
            .filter(|j| j.paused_for.is_none() && !j.grace && Some(j.id) != keep)
            .max_by_key(|j| (!j.local, j.id.start));
        if let Some(job) = newest {
            return Action::Pause(job.id);
        }
    }
    Action::Wait
}

/// Strict mode. Every job runs on the efficient cores, so together they cannot fill
/// the CPU. Unlike above, even the oldest one stops for heat or a busy CPU, for as
/// long as that lasts.
pub fn decide_strict(state: State, jobs: &[Job]) -> Action {
    let running = || jobs.iter().filter(|j| j.paused_for.is_none());
    if let Some(j) = running().find(|j| j.slowed_for.is_none() && !j.app) {
        return Action::Slow(j.id);
    }
    let oldest = running().min_by_key(|j| (j.local, j.id.start)).map(|j| j.id);
    let next_back = jobs.iter().filter(|j| j.paused_for.is_some()).min_by_key(|j| (!j.local, j.id.start));
    let memory = state.cause == Cause::Memory;
    if state.health == Health::Danger {
        let newest = running()
            .filter(|j| if memory { Some(j.id) != oldest } else { j.hungry && !j.app })
            .max_by_key(|j| (!j.local, j.id.start));
        if let Some(j) = newest {
            return Action::Pause(j.id);
        }
    }
    // With low memory one job has to go on, or none would finish and free it.
    match next_back {
        Some(j) if state.health == Health::Calm || (memory && oldest.is_none()) => Action::Resume(j.id),
        _ => Action::Wait,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MAX: Duration = Duration::from_secs(90);

    fn job(n: u64, paused: Option<u64>) -> Job {
        Job {
            id: id(n),
            paused_for: paused.map(Duration::from_secs),
            grace: false,
            slowed_for: None,
            hungry: true,
            local: false,
            app: false,
        }
    }
    fn slowed(n: u64) -> Job {
        Job { slowed_for: Some(Duration::from_secs(5)), ..job(n, None) }
    }
    fn id(n: u64) -> Id {
        Id { pid: n as i32 + 100, start: n }
    }
    fn v(level: i32, free_pct: i32, thermal: u64) -> State {
        assess(Vitals { level, free_pct, swap_used: 0, thermal, disk_mb: 99_999 }, 0, PAUSE_BELOW)
    }
    fn calm() -> State {
        v(1, 80, 0)
    }
    fn full() -> State {
        v(4, 5, 0)
    }

    #[test]
    fn a_small_mac_at_warning_level_is_not_in_danger() {
        assert_eq!(v(2, 40, 0).health, Health::Calm);
    }
    #[test]
    fn each_real_danger_sign_counts() {
        assert_eq!(v(4, 40, 0).health, Health::Danger);
        assert_eq!(v(2, 10, 0).health, Health::Danger);
        assert_eq!((v(1, 80, 2).health, v(1, 80, 2).cause), (Health::Danger, Cause::Heat));
        let swapping = Vitals { level: 2, free_pct: 40, swap_used: 0, thermal: 0, disk_mb: 99_999 };
        assert_eq!(assess(swapping, 1 << 30, PAUSE_BELOW).health, Health::Danger);
    }
    #[test]
    fn a_full_disk_is_dangerous_once_swap_grows() {
        let see =
            |disk_mb, growth| assess(Vitals { level: 1, free_pct: 40, swap_used: 0, thermal: 0, disk_mb }, growth, PAUSE_BELOW);
        assert_eq!(see(4_000, 0).health, Health::Strained, "pausing jobs would not empty the disk");
        assert_eq!((see(4_000, 100 << 20).health, see(4_000, 100 << 20).cause), (Health::Danger, Cause::Memory));
        assert_eq!(see(9_000, 100 << 20).health, Health::Calm);
    }
    #[test]
    fn running_out_of_memory_matters_more_than_heat() {
        assert_eq!(v(4, 5, 3).cause, Cause::Memory);
    }
    #[test]
    fn low_memory_pauses_the_newest_and_keeps_the_oldest() {
        let jobs = [job(1, None), job(3, None), job(2, None)];
        assert_eq!(decide(full(), &jobs, MAX), Action::Pause(id(3)));
    }
    #[test]
    fn your_own_programs_are_the_last_resort() {
        let mine = |n, paused| Job { local: true, ..job(n, paused) };
        // The newest agent job goes first, even though yours is newer.
        assert_eq!(decide(full(), &[job(1, None), job(2, None), mine(9, None)], MAX), Action::Pause(id(2)));
        assert_eq!(decide(full(), &[job(1, None), job(2, Some(5)), mine(9, None)], MAX), Action::Pause(id(9)));
        assert_eq!(decide(full(), &[mine(1, None), mine(2, None)], MAX), Action::Pause(id(2)));
        assert_eq!(decide(calm(), &[job(1, None), job(2, Some(5)), mine(9, Some(5))], MAX), Action::Resume(id(9)));
        // Heat alone never touches them.
        assert_eq!(decide(v(1, 80, 3), &[slowed(1), mine(9, None)], MAX), Action::Wait);
    }
    #[test]
    fn a_crowd_is_slowed_but_not_paused() {
        let crowd = State { health: Health::Strained, cause: Cause::Crowd, why: "" };
        assert_eq!(decide(crowd, &[job(1, None), job(2, None)], MAX), Action::Slow(id(2)));
        assert_eq!(decide(crowd, &[job(1, None), slowed(2)], MAX), Action::Wait);
    }
    #[test]
    fn strict_mode_stops_before_the_limit() {
        let see =
            |free_pct, thermal, cpu| assess_strict(Vitals { level: 1, free_pct, swap_used: 0, thermal, disk_mb: 99_999 }, 0, cpu);
        assert_eq!(see(80, 0, 50).health, Health::Calm);
        assert_eq!((see(80, 0, 75).health, see(80, 0, 85).health), (Health::Strained, Health::Danger));
        assert_eq!((see(80, 1, 10).health, see(80, 1, 10).cause), (Health::Danger, Cause::Heat));
        assert_eq!(see(5, 1, 99).cause, Cause::Memory);
        assert!(closed(see(80, 0, 50), 50).is_none());
        assert!(closed(see(80, 0, 65), 65).is_some() && closed(see(20, 0, 5), 5).is_some());
    }
    #[test]
    fn strict_mode_slows_everything_and_may_stop_every_job() {
        let state = |health, cause| State { health, cause, why: "" };
        let busy = state(Health::Danger, Cause::Cpu);
        assert_eq!(decide_strict(calm(), &[slowed(1), job(2, None)]), Action::Slow(id(2)));
        assert_eq!(decide_strict(busy, &[slowed(1), slowed(2)]), Action::Pause(id(2)));
        assert_eq!(decide_strict(busy, &[slowed(1), job(2, Some(5))]), Action::Pause(id(1)), "even the oldest");
        assert_eq!(decide_strict(busy, &[job(2, Some(500))]), Action::Wait, "for as long as it takes");
        assert_eq!(decide_strict(state(Health::Strained, Cause::Cpu), &[slowed(1), job(2, Some(5))]), Action::Wait);
        assert_eq!(decide_strict(calm(), &[job(1, Some(5)), job(2, Some(5))]), Action::Resume(id(1)));
        assert_eq!(decide_strict(full(), &[slowed(1), job(2, Some(5))]), Action::Wait);
        assert_eq!(decide_strict(full(), &[job(1, Some(5)), job(2, Some(5))]), Action::Resume(id(1)));
        let app = Job { app: true, local: true, ..job(3, None) };
        assert_eq!(decide_strict(busy, std::slice::from_ref(&app)), Action::Wait);
        assert_eq!(decide_strict(full(), &[slowed(1), app]), Action::Pause(id(3)));
    }
    #[test]
    fn never_pauses_the_only_job() {
        assert_eq!(decide(full(), &[job(1, None)], MAX), Action::Wait);
        assert_eq!(decide(full(), &[job(1, None), job(2, Some(5))], MAX), Action::Wait);
        assert_eq!(decide(v(1, 80, 3), &[slowed(1)], MAX), Action::Wait);
    }
    #[test]
    fn heat_slows_the_others_before_pausing_any() {
        let hot = v(1, 80, 2);
        assert_eq!(decide(hot, &[job(1, None), job(2, None), job(3, None)], MAX), Action::Slow(id(3)));
        assert_eq!(decide(hot, &[job(1, None), job(2, None), slowed(3)], MAX), Action::Slow(id(2)));
        assert_eq!(decide(hot, &[job(1, None), slowed(2), slowed(3)], MAX), Action::Slow(id(1)), "the oldest makes heat too");
        assert_eq!(decide(hot, &[slowed(1), slowed(2), slowed(3)], MAX), Action::Pause(id(3)));
        assert_eq!(decide(hot, &[slowed(1)], MAX), Action::Wait, "one job always goes on");
        assert_eq!(decide(v(1, 80, 1), &[slowed(1), slowed(2)], MAX), Action::Restore(id(1)), "only warm again");
    }
    #[test]
    fn the_oldest_job_is_at_full_speed_unless_it_is_hot() {
        for state in [v(1, 80, 1), full()] {
            assert_eq!(decide(state, &[slowed(1), slowed(2)], MAX), Action::Restore(id(1)));
        }
    }
    #[test]
    fn nothing_stays_slowed_too_long() {
        let tired = Job { slowed_for: Some(Duration::from_secs(91)), ..job(2, None) };
        assert_eq!(decide(v(1, 80, 1), &[job(1, None), tired], MAX), Action::Restore(id(2)));
        let rested = Job { grace: true, ..job(2, None) };
        assert_eq!(decide(v(1, 80, 1), &[job(1, None), rested], MAX), Action::Wait);
    }
    #[test]
    fn heat_never_touches_an_idle_job() {
        let idle = Job { hungry: false, ..job(2, None) };
        assert_eq!(decide(v(1, 80, 3), &[slowed(1), idle], MAX), Action::Wait);
    }
    #[test]
    fn warmth_leaves_the_oldest_job_at_full_speed() {
        let warm = v(1, 80, 1);
        assert_eq!(decide(warm, &[job(1, None), job(2, None)], MAX), Action::Slow(id(2)));
        assert_eq!(decide(warm, &[job(1, None), slowed(2)], MAX), Action::Wait);
    }
    #[test]
    fn tight_memory_neither_pauses_nor_resumes() {
        let jobs = [job(1, None), job(2, None), job(3, Some(5))];
        assert_eq!(decide(v(2, 20, 0), &jobs, MAX), Action::Wait);
    }
    #[test]
    fn calm_resumes_first_then_restores_speed() {
        let jobs = [slowed(1), job(3, Some(5)), job(2, Some(5))];
        assert_eq!(decide(calm(), &jobs, MAX), Action::Resume(id(2)));
        assert_eq!(decide(calm(), &[slowed(2), slowed(1)], MAX), Action::Restore(id(1)));
        assert_eq!(decide(calm(), &[job(1, None)], MAX), Action::Wait);
    }
    #[test]
    fn resumes_when_nothing_else_runs_or_the_wait_is_too_long() {
        assert_eq!(decide(full(), &[job(2, Some(5))], MAX), Action::Resume(id(2)));
        let jobs = [job(1, None), job(2, Some(5)), job(3, Some(91))];
        assert_eq!(decide(full(), &jobs, MAX), Action::Resume(id(3)));
    }
    #[test]
    fn grace_protects_a_job_that_just_resumed() {
        let late = Job { grace: true, ..job(3, None) };
        assert_eq!(decide(full(), &[job(1, None), job(2, None), late], MAX), Action::Pause(id(2)));
    }
}
