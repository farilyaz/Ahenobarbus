//! The decisions, kept free of system calls so they can be tested exactly.
use crate::mac::Id;
use std::time::{Duration, Instant};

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
    /// The fast cores were busy for so long that the Mac will get warm.
    Load,
    /// They have calmed down, but not enough to give anything back.
    Steady,
    /// You are using the Mac, and jobs fill the fast cores that your apps need.
    Share,
    /// Several agents fill the Mac, and one takes far more than its share.
    Fair,
    /// You are still there, so jobs stay on the slower cores.
    Behind,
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
/// Less than this comes back in no time.
pub const LITTLE: u64 = 64 << 20;
const CRITICAL: &str = "memory pressure is critical";
const RUNNING_OUT: &str = "memory is running out";
const KEEPS_SWAPPING: &str = "the Mac keeps moving memory to the disk";
const SWAP_GROWS: &str = "swap is growing fast";

pub fn assess(v: Vitals, swap_growth: u64, pause_below: i32) -> State {
    let s = |health, cause, why| State { health, cause, why };
    if v.level >= 4 {
        s(Health::Danger, Cause::Memory, CRITICAL)
    } else if v.free_pct <= pause_below {
        s(Health::Danger, Cause::Memory, RUNNING_OUT)
    } else if v.level >= 2 && swap_growth >= FAST_SWAP {
        s(Health::Danger, Cause::Memory, SWAP_GROWS)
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

/// Pausing is the last resort. A busy disk alone only slows jobs, as long as there is memory
/// left and nothing `lags`.
pub fn slow_first(now: State, lags: bool) -> State {
    let mild = now.health == Health::Danger && !lags && [KEEPS_SWAPPING, SWAP_GROWS].contains(&now.why);
    State { health: if mild { Health::Strained } else { now.health }, ..now }
}

/// The only things worth interrupting a person for: the Mac is about to hang or
/// shut down. Everything milder is handled in silence. `stalls`: how often it
/// stood still in the last half minute.
pub fn crisis(v: Vitals, swap_growth: u64, stalls: usize) -> Option<(Cause, &'static str)> {
    if v.free_pct <= 4 || (v.level >= 4 && v.free_pct <= 10) {
        Some((Cause::Memory, "Memory is almost gone"))
    } else if v.disk_mb < SMALL_DISK / 5 && swap_growth >= 64 << 20 {
        Some((Cause::Memory, "The disk is almost full"))
    } else if stalls >= 3 {
        Some((Cause::Memory, "Your Mac keeps freezing"))
    } else if v.thermal >= 3 {
        Some((Cause::Heat, "Your Mac is far too hot"))
    } else {
        None
    }
}

/// Keeps a Mac cool that was warm. It gets cool because jobs are slowed, so full speed at that
/// moment makes it warm again within a minute, all night long. They stay slowed for a while
/// longer, and every time the heat comes back soon, for twice as long.
pub struct Heat {
    /// Which part of the time a job that heats on may work.
    work: f32,
    /// How long jobs stay slowed once it is cool, in checks of about a second.
    hold: u32,
    left: u32,
    /// Neither back nor slower, to see what the last one that got its speed back does.
    gap: u32,
    /// Checks in a row, and since it was last hot.
    warm: u32,
    mild: u32,
    /// Checks since jobs got their speed back.
    free: u32,
}

impl Heat {
    const SHORT: u32 = 60;
    const LONG: u32 = 960;
    /// Between two jobs that get their speed back.
    const GAP: u32 = 30;
    /// Heat after this long is a new story.
    const SOON: u32 = 900;
    const LEAST: f32 = 0.25;

    pub fn new() -> Self {
        Self { work: 1.0, hold: Self::SHORT, left: 0, gap: 0, warm: 0, mild: 0, free: Self::SOON }
    }
    /// Once per second.
    pub fn see(&mut self, thermal: u64) {
        if thermal == 0 {
            (self.warm, self.mild) = (0, 0);
            self.gap = self.gap.saturating_sub(1);
            if self.left == 0 {
                self.free = self.free.saturating_add(1);
                self.work = 1.0;
                return;
            }
            self.left -= 1;
            if self.left % 10 == 0 {
                self.work = (self.work + 0.03).min(1.0);
            }
            return;
        }
        if self.warm == 0 && self.left == 0 {
            self.hold = if self.free < Self::SOON { (self.hold * 2).min(Self::LONG) } else { Self::SHORT };
        }
        (self.left, self.gap, self.free) = (self.hold, 0, 0);
        // Heat follows slowly, so each step needs time to show.
        if self.warm % 10 == 0 {
            let (by, least) = if thermal >= 2 { (0.7, Self::LEAST) } else { (0.85, 0.4) };
            self.work = (self.work * by).max(least.min(self.work));
        }
        self.warm += 1;
        self.mild = if thermal >= 2 { 0 } else { self.mild + 1 };
    }
    /// Slowed jobs stay slowed. Some Macs are always warm, so not for good.
    pub fn cooling(&self) -> bool {
        self.gap > 0 || (self.left > 0 && self.mild < 600)
    }
    /// What to do on a Mac that is cool again.
    pub fn state(&self) -> Option<State> {
        let cause = if self.left > 0 { Cause::Load } else { Cause::Steady };
        self.cooling().then_some(State { health: Health::Strained, cause, why: "staying cool" })
    }
    /// A job got its full speed back.
    pub fn gave_back(&mut self) {
        if self.left == 0 && self.free < Self::SOON {
            self.gap = Self::GAP;
        }
    }
    /// Which part of the time a job may work. The slower cores cool the others well already.
    pub fn work(&self, graphics: bool) -> f32 {
        match (self.cooling(), graphics) {
            (false, _) => 1.0,
            (true, true) => self.work,
            (true, false) => (self.work * 2.0).clamp(0.5, 1.0),
        }
    }
    /// Nothing more can be done about it.
    pub fn at_its_limit(&self) -> bool {
        self.work <= Self::LEAST
    }
}

/// Notices when a Mac stays overloaded although jobs are held back already. Bad moments add
/// up and good ones take away, as an overloaded Mac is not bad in every single second.
pub struct Overload {
    /// Seconds.
    bad: f32,
    told: bool,
}

impl Overload {
    /// Two minutes more bad than good.
    const LONG: f32 = 120.0;

    pub fn new() -> Self {
        Self { bad: 0.0, told: false }
    }
    /// `felt`: memory is really almost gone, or the Mac lags. Danger alone is not enough: bringing
    /// back a big job keeps the disk busy too. `seconds` since the last look.
    /// True once, when it is time to say something.
    pub fn see(&mut self, now: State, felt: bool, there: bool, seconds: f32) -> bool {
        let bad = there && felt && now.health == Health::Danger;
        // The Mac may have slept in between.
        let seconds = seconds.min(5.0);
        self.bad = (self.bad + if bad { seconds } else { -seconds }).clamp(0.0, Self::LONG * 2.0);
        self.told &= self.bad > 0.0;
        let tell = self.bad >= Self::LONG && !self.told;
        self.told |= tell;
        tell
    }
}

/// Gigabytes of free storage worth a warning, each only once.
const STORAGE: [u64; 3] = [2, 5, 10];
/// With this much again, the next time is a new one.
pub const STORAGE_FINE: u64 = 15_000;

/// Which warning is due, when `told` was the last one.
pub fn storage(free_mb: u64, told: Option<u64>) -> Option<u64> {
    STORAGE.into_iter().find(|gb| free_mb < gb * 1000).filter(|gb| told.is_none_or(|t| *gb < t))
}

/// Puts what you are using first. macOS copes well with many busy jobs, until memory
/// has to move to the disk as well. So when a full Mac struggles while you are at it,
/// agents' jobs use the slower cores. The oldest keeps a fast one, unless it fills them all by
/// itself. When you are away, or there is room again, they get everything.
#[derive(Default)]
pub struct Sharing {
    /// How busy the fast cores and all cores were in the last few seconds.
    fast: Option<f32>,
    all: Option<f32>,
    /// How long there has been room, in checks.
    room: u32,
    /// How long nothing struggled, in checks.
    fine: u32,
}

/// After this many checks without trouble, slowed jobs get their speed back however busy the
/// Mac is. They can fill the slower cores alone, so waiting for a quiet Mac could take forever.
pub const FINE: u32 = 60;

impl Sharing {
    /// With more than this taken, your apps start to wait.
    const FAST: f32 = 60.0;
    /// But not while other cores are free.
    const ALL: f32 = 80.0;
    /// Below this the jobs would not fill the Mac at full speed either.
    const ROOM: f32 = 50.0;
    /// Seconds without a key or a mouse move until you count as away. You may be
    /// reading, or watching something.
    const AWAY: f64 = 300.0;

    /// Once per second. `struggling`: memory moves to the disk, or everything is late.
    /// `behind`: some jobs already use the slower cores.
    pub fn state(&mut self, fast: u32, all: u32, untouched: f64, struggling: bool, behind: bool) -> Option<State> {
        let mean = |was: &mut Option<f32>, now: u32| {
            let old = was.unwrap_or(now as f32);
            *was.insert(old + (now as f32 - old) * 0.5)
        };
        let (fast, all) = (mean(&mut self.fast, fast), mean(&mut self.all, all));
        self.room = if all < Self::ROOM { self.room + 1 } else { 0 };
        self.fine = if struggling { 0 } else { self.fine + 1 };
        let s = |cause, why| Some(State { health: Health::Strained, cause, why });
        if untouched >= Self::AWAY {
            None
        } else if struggling && fast > Self::FAST && (all > Self::ALL || behind) {
            s(Cause::Share, "keeping the fast cores for your apps")
        } else if behind && self.room < 15 && self.fine < FINE {
            s(Cause::Behind, "keeping the fast cores for your apps")
        } else {
            None
        }
    }
}

/// MB per second between memory and disk. macOS can call memory fine while it does
/// this all the time, but every app then waits for the disk.
/// How long the Mac was warm, for the summary of the day.
#[derive(Default)]
pub struct Warm {
    since: Option<Instant>,
    last: Option<Instant>,
}
impl Warm {
    /// The length of a warm spell, once it has been over for `gap`.
    pub fn see(&mut self, thermal: u64, now: Instant, gap: Duration) -> Option<Duration> {
        if thermal > 0 {
            self.since.get_or_insert(now);
            self.last = Some(now);
            return None;
        }
        let (since, last) = (self.since?, self.last?);
        (now - last >= gap).then(|| {
            *self = Self::default();
            last - since
        })
    }
}
#[derive(Default)]
pub struct Swapping {
    speed: f32,
}

impl Swapping {
    const HARD: f32 = 30.0;
    const SOME: f32 = 10.0;

    /// Once per second. Loading one big app swaps for a moment, which is fine.
    pub fn state(&mut self, mb_per_second: u64) -> Option<State> {
        self.speed += (mb_per_second.min(200) as f32 - self.speed) * 0.15;
        let s = |health, why| Some(State { health, cause: Cause::Memory, why });
        if self.speed > Self::HARD {
            s(Health::Danger, KEEPS_SWAPPING)
        } else if self.speed > Self::SOME {
            s(Health::Strained, "memory is getting tight")
        } else {
            None
        }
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

/// How busy the fast cores may be for long. Nearly all heat comes from them. Each Mac
/// takes a different amount, with a fan or without, so this learns: heat lowers the
/// limit, and hard work that stays cool raises it slowly.
#[derive(Clone, Debug, PartialEq)]
pub struct Budget {
    /// Percent of the fast cores.
    pub limit: f32,
    /// How busy they were over the last 20 seconds or so. Short bursts are free.
    recent: f32,
    warm: u32,
    cool: u32,
}

impl Budget {
    pub const START: f32 = 75.0;
    /// Below this nothing is eased before the Mac is warm. Your own apps heat it too, so it
    /// would learn to slow jobs on a cool Mac that has little to do.
    const LEAST: f32 = 60.0;
    /// The gap between easing off and giving back, so it does not flip all the time.
    const GAP: f32 = 25.0;

    pub fn new(limit: f32) -> Self {
        Self { limit: limit.clamp(Self::LEAST, 100.0), recent: 0.0, warm: 0, cool: 0 }
    }
    /// Below this there is room again.
    fn low(&self) -> f32 {
        self.limit - Self::GAP
    }
    /// Once per second. True if the limit has changed.
    pub fn see(&mut self, fast: u32, thermal: u64) -> bool {
        self.recent += (fast as f32 - self.recent) * 0.05;
        let before = self.limit;
        if thermal > 0 {
            // At once, and then more for as long as it stays warm.
            if self.warm % 30 == 0 {
                self.limit -= if self.warm == 0 { 20.0 } else { 10.0 };
            }
            (self.warm, self.cool) = (self.warm + 1, 0);
        } else {
            self.warm = 0;
            // Being cool while nothing happens proves nothing.
            self.cool += (self.recent > self.low()) as u32;
            if self.cool >= 600 {
                (self.limit, self.cool) = (self.limit + 5.0, 0);
            }
        }
        self.limit = self.limit.clamp(Self::LEAST, 100.0);
        self.limit != before
    }
    /// What to do about it, while nothing worse is going on.
    pub fn state(&self, easing: bool) -> Option<State> {
        let s = |cause, why| Some(State { health: Health::Strained, cause, why });
        if self.recent > self.limit {
            s(Cause::Load, "the fast cores were busy for long")
        } else if easing && self.recent > self.low() {
            s(Cause::Steady, "staying cool")
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Room {
    /// It needs almost nothing back.
    #[default]
    Free,
    Fits,
    Short,
}
impl Room {
    /// In bytes. `away` is what the job needs back, `free` what the Mac has.
    pub fn of(away: u64, free: u64, ram: u64, pause_below: i32) -> Self {
        if away < LITTLE {
            Room::Free
        } else if free.saturating_sub(away) >= ram / 100 * pause_below.max(0) as u64 {
            Room::Fits
        } else {
            Room::Short
        }
    }
}

#[derive(Clone, Default)]
pub struct Job {
    pub id: Id,
    pub paused_for: Option<Duration>,
    /// While paused: is there room for the memory it needs back?
    pub room: Room,
    /// A big one that continued a moment ago, and is still getting its memory back.
    pub settling: bool,
    /// Recently resumed, so leave it alone for a while.
    pub grace: bool,
    /// Started a moment ago. Most commands are done before holding them back helps.
    pub young: bool,
    /// Recently got its full speed back, so do not slow it again yet. Pausing it is fine.
    pub restored: bool,
    pub slowed_for: Option<Duration>,
    /// Using a lot of CPU, so slowing it would help.
    pub hungry: bool,
    /// Slowed so much that it almost stands still.
    pub starved: bool,
    /// Yours, not an agent's: held back last, let go first, and never slowed.
    pub local: bool,
    /// No agent or person waits for it, so its breaks may be longer.
    pub unattended: bool,
    /// Has run for many minutes already, and you are using the Mac. A longer break is fine then.
    pub long: bool,
    /// Holds enough memory that pausing it helps when memory runs out.
    pub big: bool,
    /// Holds so much that holding it back helps before memory really runs out.
    pub huge: bool,
    /// You are using the Mac, and memory is short, or was when this one paused. Then even the
    /// last one makes room.
    pub yields: bool,
    /// Belongs on the slower cores for now, whatever else is wrong: you are using the
    /// Mac, or it is hot.
    pub behind: bool,
    /// Slower cores and short rests are enough against the heat, so it is not paused for that.
    pub cool: bool,
    /// Its agent uses more than a fair share of the CPU, so it gives way first.
    pub over: bool,
    /// Its agent uses very little next to others. On the slower cores it would starve
    /// among their jobs, and moving it would help nobody.
    pub light: bool,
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
/// The shortest pause that helps when memory runs out.
const REST: Duration = Duration::from_secs(10);

pub fn decide(state: State, jobs: &[Job], max_pause: Duration) -> Action {
    // When memory is short, that is a big one: a small job in its place would come and go,
    // and the big one with it. Only when it gets critical may the last big one pause too.
    let memory = state.cause == Cause::Memory;
    let short = memory && ![CRITICAL, RUNNING_OUT].contains(&state.why);
    // One that somebody waits for is the better one to keep.
    let oldest = jobs
        .iter()
        .filter(|j| j.paused_for.is_none())
        .min_by_key(|j| (short && !j.big, j.local, memory && j.unattended, j.id.start));
    let paused = || jobs.iter().filter(|j| j.paused_for.is_some());
    // Several big jobs at once would only push each other back to the disk.
    let settling = jobs.iter().any(|j| j.settling);
    let turn = |j: &&Job| j.room == Room::Free || !settling;
    // Agents give up on a command after a while. Without one waiting, long turns are
    // better: every change of turns moves gigabytes between memory and disk.
    let longest = |j: &Job| if j.unattended || j.long { max_pause * 5 } else { max_pause };
    let calm = state.health == Health::Calm;
    let danger = state.health == Health::Danger;
    // Yours come back first.
    // But one that paused a moment ago rests first. Stopping it only to start it frees nothing.
    // One that made room for you is why memory looks fine again within seconds, so that alone
    // is no reason to bring it back. Each return may move gigabytes.
    let rest = |j: &Job| match (j.yields, calm, danger) {
        (true, true, _) => max_pause / 2,
        (true, ..) => longest(j) / 2,
        (_, _, true) => REST,
        _ => Duration::ZERO,
    };
    let rested = |j: &Job| j.paused_for >= Some(rest(j));
    let alone = |j: &Job| oldest.is_none() && (!j.yields || (!danger && j.room != Room::Short));
    let fits = |j: &&Job| rested(j) && (alone(j) || (calm && j.room != Room::Short && turn(j)));
    if let Some(job) = paused().filter(fits).min_by_key(|j| (!j.local, j.id.start)) {
        return Action::Resume(job.id);
    }
    if let Some(late) = paused().filter(|j| j.paused_for >= Some(longest(j)) && turn(j)).max_by_key(|j| j.paused_for) {
        return Action::Resume(late.id);
    }
    if calm {
        let slowed = jobs.iter().filter(|j| j.slowed_for.is_some()).min_by_key(|j| j.id.start);
        return slowed.map_or(Action::Wait, |j| Action::Restore(j.id));
    }
    let keep = oldest.map(|j| j.id);
    // Efficient cores make far less heat, so on a hot Mac even the oldest stays there.
    let hot = danger && state.cause == Cause::Heat;
    // To stay cool the oldest takes its turn there too, after all others.
    let load = matches!(state.cause, Cause::Load | Cause::Share | Cause::Fair);
    // The slower cores are where jobs belong while you use the Mac, for as long as you do.
    let behind = matches!(state.cause, Cause::Share | Cause::Behind | Cause::Fair);
    let first = |j: &Job| Some(j.id) == keep && !load && state.cause != Cause::Steady;
    let too_long = |j: &&Job| {
        !hot && !behind && !j.behind && j.slowed_for.is_some_and(|d| d >= max_pause || first(j)) && j.paused_for.is_none()
    };
    if let Some(job) = jobs.iter().filter(too_long).min_by_key(|j| j.id.start) {
        return Action::Restore(job.id);
    }
    // Moved before we knew that it uses little. It would starve there.
    if let Some(job) = jobs.iter().find(|j| j.light && j.slowed_for.is_some() && j.paused_for.is_none()) {
        return Action::Restore(job.id);
    }
    // Agents give up on a job that looks stuck, also on a hot Mac. But there only one at a time.
    let breather = jobs.iter().any(|j| j.restored);
    if let Some(job) = jobs.iter().find(|j| j.starved && j.slowed_for.is_some() && j.paused_for.is_none() && !(hot && breather)) {
        return Action::Restore(job.id);
    }
    // While memory is only tight, slowing the newest gives older ones time to finish and free some.
    if matches!(state.cause, Cause::Heat | Cause::Crowd | Cause::Load | Cause::Share | Cause::Fair)
        || (state.cause == Cause::Memory && !danger)
    {
        let next = jobs
            .iter()
            .filter(|j| {
                j.hungry
                    && !j.local
                    && !j.young
                    // It continued a moment ago. On the slower cores it still goes on.
                    && (!j.grace || hot || (j.behind && state.cause != Cause::Memory))
                    && !j.restored
                    && j.slowed_for.is_none()
                    && j.paused_for.is_none()
                    // On a Mac that is only warm the oldest helps too, or it never gets cool.
                    && (hot || load || Some(j.id) != keep || (j.behind && state.cause == Cause::Heat))
                    && (j.over || state.cause != Cause::Fair)
                    && !j.light
                    && (j.huge || state.cause != Cause::Memory)
            })
            .max_by_key(|j| (j.over, j.id.start));
        if let Some(job) = next {
            return Action::Slow(job.id);
        }
    }
    if danger {
        // Pausing something idle would not cool anything.
        let helps = |j: &Job| match state.cause {
            Cause::Heat => (j.hungry || j.slowed_for.is_some()) && !j.local && !j.cool && !j.light && !j.young,
            Cause::Memory => j.big && (j.huge || !short),
            _ => true,
        };
        let newest = jobs
            .iter()
            .filter(|j| helps(j))
            .filter(|j| j.paused_for.is_none() && !j.grace && (Some(j.id) != keep || (j.yields && j.huge)))
            // One that an agent waits for goes on for longer than one that nobody waits for.
            .max_by_key(|j| (!j.local, j.unattended, j.id.start));
        if let Some(job) = newest {
            return Action::Pause(job.id);
        }
    }
    Action::Wait
}

/// Why nothing else is held back although memory is short.
pub fn nothing_more(kept: Option<&str>) -> String {
    match kept {
        Some(job) => format!("one heavy job goes on for now: {job}"),
        None => "nothing left to hold back".into(),
    }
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
        Job { id: id(n), paused_for: paused.map(Duration::from_secs), hungry: true, big: true, huge: true, ..Job::default() }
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
    fn small_jobs_are_left_alone_until_memory_runs_out() {
        let small = |n| Job { huge: false, ..job(n, None) };
        let state = |health, why| State { health, cause: Cause::Memory, why };
        let jobs = [job(1, None), job(2, None), small(3)];
        assert_eq!(decide(state(Health::Strained, "tight"), &jobs, MAX), Action::Slow(id(2)));
        assert_eq!(decide(state(Health::Strained, "tight"), &[job(1, None), small(3)], MAX), Action::Wait);
        assert_eq!(decide(state(Health::Danger, "swapping"), &jobs, MAX), Action::Pause(id(2)));
        assert_eq!(decide(state(Health::Danger, "swapping"), &[job(1, None), small(3)], MAX), Action::Wait);
        assert_eq!(decide(state(Health::Danger, CRITICAL), &jobs, MAX), Action::Pause(id(3)), "now everything counts");
    }
    #[test]
    fn a_busy_disk_slows_jobs_and_pauses_none_until_the_mac_lags() {
        let jobs = [job(1, None), job(2, None)];
        for why in [KEEPS_SWAPPING, SWAP_GROWS] {
            let busy = State { health: Health::Danger, cause: Cause::Memory, why };
            assert_eq!(decide(slow_first(busy, false), &jobs, MAX), Action::Slow(id(2)));
            assert_eq!(decide(slow_first(busy, false), &[job(1, None), slowed(2)], MAX), Action::Wait);
            assert_eq!(decide(slow_first(busy, true), &jobs, MAX), Action::Pause(id(2)));
        }
        for state in [full(), v(1, 12, 0), v(1, 80, 2), calm()] {
            assert_eq!(slow_first(state, false), state, "nothing else changes");
        }
    }
    #[test]
    fn slowed_jobs_that_fill_the_slower_cores_get_their_speed_back() {
        let mut s = Sharing::default();
        assert_eq!(s.state(100, 100, 1.0, true, false).unwrap().cause, Cause::Share);
        assert!((1..FINE).all(|_| s.state(20, 60, 1.0, false, true).is_some_and(|s| s.cause == Cause::Behind)));
        assert_eq!(s.state(20, 60, 1.0, false, true), None);
        assert!(s.state(100, 100, 1.0, true, true).is_some(), "trouble starts it again");
        assert!(s.state(20, 60, 1.0, false, true).is_some());
    }
    #[test]
    fn an_overload_is_mentioned_once_and_only_when_it_lasts() {
        let (bad, hot) = (full(), v(1, 40, 2));
        let mut o = Overload::new();
        assert!((0..119).all(|_| !o.see(bad, true, true, 1.0)) && o.see(bad, true, true, 1.0));
        assert!((0..5000).all(|_| !o.see(bad, true, true, 1.0)), "once is enough");
        assert!((0..240).all(|_| !o.see(calm(), false, true, 1.0)));
        assert_eq!((0..500).filter(|_| o.see(bad, true, true, 1.0)).count(), 1, "a new one");
        let mut o = Overload::new();
        assert!((0..5000).all(|i| !o.see(if i % 2 == 0 { bad } else { calm() }, true, true, 1.0)), "it comes and goes");
        assert!((0..5000).all(|_| !o.see(bad, true, false, 1.0)), "nobody is there");
        assert!((0..5000).all(|_| !o.see(hot, false, true, 1.0)), "only hot, with enough memory");
        let swaps = State { health: Health::Danger, cause: Cause::Memory, why: "swapping" };
        assert!((0..5000).all(|_| !o.see(swaps, false, true, 1.0)), "busy with the disk, but there is memory and nothing lags");
        assert_eq!((0..5000).filter(|i| o.see(if i % 3 == 0 { calm() } else { hot }, true, true, 1.0)).count(), 1);
        let mut o = Overload::new();
        assert!(
            (0..479).all(|_| !o.see(bad, true, true, 0.25)) && o.see(bad, true, true, 0.25),
            "looking more often is no reason"
        );
        assert!(!Overload::new().see(bad, true, true, 9999.0), "it slept");
    }
    #[test]
    fn a_mac_that_was_warm_stays_cool() {
        let mut h = Heat::new();
        let see = |h: &mut Heat, thermal, n| (0..n).for_each(|_| h.see(thermal));
        see(&mut h, 0, 100);
        assert_eq!((h.state(), h.work(true)), (None, 1.0), "nothing to do on a cool Mac");
        see(&mut h, 1, 5);
        assert!(h.cooling());
        // Cool, because jobs are slowed.
        see(&mut h, 0, 59);
        let state = h.state().unwrap();
        assert_eq!(state.cause, Cause::Load);
        let slowed = |n| Job { slowed_for: Some(Duration::from_secs(200)), behind: true, ..job(n, None) };
        assert_eq!(decide(state, &[slowed(1), slowed(2)], MAX), Action::Wait, "nobody gets faster yet");
        assert_eq!(decide(state, &[slowed(1), job(2, None)], MAX), Action::Slow(id(2)), "a new one is slowed too");
        see(&mut h, 0, 1);
        assert_eq!(h.state(), None);
        assert_eq!(decide(calm(), &[slowed(1), slowed(2)], MAX), Action::Restore(id(1)));
        h.gave_back();
        let state = h.state().unwrap();
        assert_eq!(decide(state, &[job(1, None), slowed(2)], MAX), Action::Wait, "one after the other");
        see(&mut h, 0, 30);
        assert_eq!(h.state(), None);
        // The heat comes back at once, so next time they wait for longer.
        for hold in [120, 240, 480, 960, 960] {
            see(&mut h, 1, 5);
            see(&mut h, 0, hold - 1);
            assert!(h.cooling(), "{hold}");
            see(&mut h, 0, 1);
            assert!(!h.cooling(), "{hold}");
        }
        see(&mut h, 0, 900);
        see(&mut h, 1, 5);
        see(&mut h, 0, 60);
        assert!(!h.cooling(), "a new story");
    }
    #[test]
    fn a_warm_mac_slows_the_oldest_too() {
        let cooling = |j: Job| Job { behind: true, ..j };
        let warm = v(1, 80, 1);
        assert_eq!(decide(warm, &[cooling(job(1, None)), cooling(slowed(2))], MAX), Action::Slow(id(1)));
        assert_eq!(decide(warm, &[cooling(slowed(1)), cooling(slowed(2))], MAX), Action::Wait);
        // Always warm is normal for some Macs.
        let mut h = Heat::new();
        (0..599).for_each(|_| h.see(1));
        assert!(h.cooling());
        (0..2).for_each(|_| h.see(1));
        assert!(!h.cooling());
        h.see(2);
        assert!(h.cooling());
    }
    #[test]
    fn what_heats_on_rests_in_between() {
        let mut h = Heat::new();
        h.see(1);
        assert!(h.work(true) < 1.0 && h.work(false) == 1.0, "slower cores do not help the graphics chip");
        (0..60).for_each(|_| h.see(2));
        assert_eq!((h.work(true), h.work(false)), (0.25, 0.5));
        assert!(h.at_its_limit());
        h.see(1);
        assert_eq!(h.work(true), 0.25, "only warm is no reason to work more");
        (0..40).for_each(|_| h.see(0));
        assert!(h.work(true) > 0.25 && h.work(true) < 0.5, "little by little");
        (0..60).for_each(|_| h.see(0));
        assert_eq!(h.work(true), 1.0);
    }
    #[test]
    fn low_storage_is_mentioned_once_per_step() {
        assert_eq!([34_000, 9_900, 4_000, 1_000].map(|mb| storage(mb, None)), [None, Some(10), Some(5), Some(2)]);
        assert_eq!([9_000, 4_900, 1_900].map(|mb| storage(mb, Some(10))), [None, Some(5), Some(2)]);
        assert_eq!([12_000, 9_000, 1_000].map(|mb| storage(mb, Some(2))), [None; 3], "it was said already");
    }
    #[test]
    fn a_hot_mac_is_not_heated_by_what_comes_back() {
        let hot = v(1, 80, 2);
        let back = Job { grace: true, ..job(2, None) };
        assert_eq!(decide(hot, &[slowed(1), back], MAX), Action::Slow(id(2)), "it continues, but on the slower cores");
        let quick = Job { young: true, ..job(3, None) };
        assert_eq!(decide(hot, &[job(2, None), quick], MAX), Action::Slow(id(2)), "`rm` is done in a moment");
        let quick = Job { young: true, ..job(3, None) };
        assert_eq!(decide(hot, &[slowed(1), quick], MAX), Action::Wait, "and it is not paused either");
        let stuck = |n| Job { starved: true, cool: true, ..slowed(n) };
        assert_eq!(decide(hot, &[stuck(1), stuck(2)], MAX), Action::Restore(id(1)));
        let first = Job { restored: true, ..job(1, None) };
        assert_eq!(decide(hot, &[first, stuck(2)], MAX), Action::Wait, "one at a time");
    }
    #[test]
    fn the_last_big_job_makes_room_while_you_use_the_mac() {
        let you = |j: Job| Job { yields: true, ..j };
        assert_eq!(decide(full(), &[you(job(1, None))], MAX), Action::Pause(id(1)));
        assert_eq!(decide(full(), &[you(job(1, None)), you(job(2, None))], MAX), Action::Pause(id(2)), "the last one last");
        assert_eq!(decide(full(), &[you(job(1, Some(60)))], MAX), Action::Wait, "and it stays away");
        assert_eq!(decide(full(), &[you(job(1, Some(90)))], MAX), Action::Resume(id(1)), "but not for good");
        let long = |secs| Job { long: true, room: Room::Short, ..job(1, Some(secs)) };
        let tight = State { health: Health::Strained, ..full() };
        assert_eq!(decide(tight, &[job(2, None), long(90)], MAX), Action::Wait, "fewer turns move less memory");
        assert_eq!(decide(tight, &[job(2, None), long(450)], MAX), Action::Resume(id(1)));
        assert_eq!(decide(full(), &[job(1, Some(60))], MAX), Action::Resume(id(1)), "you left");
        assert_eq!(decide(calm(), &[you(job(1, Some(60)))], MAX), Action::Resume(id(1)));
        // Memory looks fine because it paused. That is not the moment to bring it back.
        let away = |secs| you(job(1, Some(secs)));
        assert_eq!([3, 44].map(|s| decide(calm(), &[away(s)], MAX)), [Action::Wait; 2]);
        assert_eq!([3, 44].map(|s| decide(tight, &[away(s)], MAX)), [Action::Wait; 2]);
        assert_eq!(decide(tight, &[away(45)], MAX), Action::Resume(id(1)), "there is room, and nothing else runs");
        assert_eq!(decide(tight, &[Job { room: Room::Short, ..away(60) }], MAX), Action::Wait, "no room for it yet");
        assert_eq!(decide(tight, &[Job { long: true, ..away(200) }], MAX), Action::Wait, "long ones take longer turns");
        assert_eq!(decide(tight, &[Job { long: true, ..away(225) }], MAX), Action::Resume(id(1)));
        assert_eq!(decide(tight, &[job(1, Some(3))], MAX), Action::Resume(id(1)), "you left");
        let small = you(Job { huge: false, ..job(1, None) });
        assert_eq!(decide(full(), &[small], MAX), Action::Wait, "a small one frees nothing");
    }
    #[test]
    fn a_pause_lasts_long_enough_to_help() {
        assert_eq!(decide(full(), &[job(1, Some(0))], MAX), Action::Wait);
        assert_eq!(decide(full(), &[job(1, Some(10))], MAX), Action::Resume(id(1)), "something goes on again");
        assert_eq!(decide(calm(), &[job(1, Some(0))], MAX), Action::Resume(id(1)));
    }
    #[test]
    fn a_job_that_nobody_waits_for_pauses_first() {
        let left = |n| Job { unattended: true, ..job(n, None) };
        assert_eq!(decide(full(), &[left(1), job(2, None)], MAX), Action::Pause(id(1)), "even if it is the oldest");
        assert_eq!(decide(full(), &[job(1, None), left(2), job(3, None)], MAX), Action::Pause(id(2)));
        let small = Job { big: false, ..job(2, None) };
        assert_eq!(decide(full(), &[left(1), small], MAX), Action::Pause(id(1)), "critical, so every bit helps");
        assert_eq!(decide(full(), &[left(1)], MAX), Action::Wait, "something always goes on");
    }
    #[test]
    fn a_job_that_nobody_waits_for_gets_longer_breaks() {
        let held = |n, unattended| Job { unattended, ..job(n, Some(100)) };
        assert_eq!(decide(full(), &[job(1, None), held(2, false)], MAX), Action::Resume(id(2)));
        assert_eq!(decide(full(), &[job(1, None), held(2, true)], MAX), Action::Wait);
        assert_eq!(decide(full(), &[held(2, true)], MAX), Action::Resume(id(2)), "one always goes on");
    }
    #[test]
    fn the_greedy_agent_gives_way_first_also_with_the_oldest_job() {
        let because = |cause| State { health: Health::Strained, cause, why: "" };
        let greedy = Job { over: true, ..job(1, None) };
        let all = [greedy, job(2, None), job(3, None)];
        assert_eq!(decide(because(Cause::Fair), &all, MAX), Action::Slow(id(1)));
        assert_eq!(decide(because(Cause::Load), &all, MAX), Action::Slow(id(1)));
        let light = Job { light: true, ..job(2, None) };
        assert_eq!(decide(because(Cause::Load), &[slowed(1), light.clone()], MAX), Action::Wait, "it would starve there");
        for heat in [1, 2] {
            let rest = Job { cool: true, behind: true, ..slowed(1) };
            assert_eq!(decide(v(1, 80, heat), &[rest, light.clone()], MAX), Action::Wait, "it makes little heat");
        }
        let back = Job { behind: true, slowed_for: Some(MAX / 9), ..light.clone() };
        assert_eq!(decide(v(1, 80, 1), &[Job { behind: true, ..slowed(1) }, back], MAX), Action::Restore(id(2)));
        assert_eq!(decide(full(), &[job(1, None), light], MAX), Action::Pause(id(2)), "memory is another matter");
        let moved = [Job { over: true, behind: true, ..slowed(1) }, job(2, None), job(3, None)];
        assert_eq!(decide(because(Cause::Fair), &moved, MAX), Action::Wait, "the others keep their speed");
        assert_eq!(decide(because(Cause::Behind), &moved, MAX), Action::Wait);
        assert_eq!(decide(calm(), &moved, MAX), Action::Restore(id(1)));
    }
    #[test]
    fn low_memory_pauses_only_what_frees_some_and_keeps_your_apps_first() {
        let small = |n| Job { big: false, ..job(n, None) };
        assert_eq!(decide(full(), &[job(1, None), job(2, None), small(3)], MAX), Action::Pause(id(2)));
        assert_eq!(decide(full(), &[job(1, None), small(3)], MAX), Action::Wait);
        let restored = Job { restored: true, ..job(2, None) };
        assert_eq!(decide(full(), &[job(1, None), restored.clone()], MAX), Action::Pause(id(2)));
        assert_eq!(decide(v(1, 80, 1), &[job(1, None), restored], MAX), Action::Wait, "not slowed again yet");
        assert_eq!(decide(full(), &[slowed(1)], MAX), Action::Restore(id(1)), "nobody is there, so it should finish");
        assert_eq!(decide(full(), &[Job { behind: true, ..slowed(1) }], MAX), Action::Wait);
    }
    #[test]
    fn a_big_job_comes_back_when_it_fits_and_not_with_others() {
        let held = |n, room| Job { room, ..job(n, Some(20)) };
        assert_eq!(decide(calm(), &[job(1, None), held(2, Room::Fits)], MAX), Action::Resume(id(2)));
        assert_eq!(decide(calm(), &[job(1, None), held(2, Room::Short)], MAX), Action::Wait);
        assert_eq!(decide(calm(), &[held(2, Room::Short)], MAX), Action::Resume(id(2)), "one always goes on");
        assert_eq!(decide(calm(), &[job(1, None), held(2, Room::Short), held(3, Room::Free)], MAX), Action::Resume(id(3)));
        let late = Job { paused_for: Some(MAX), ..held(2, Room::Short) };
        assert_eq!(decide(full(), &[job(1, None), late.clone()], MAX), Action::Resume(id(2)), "agents would give up on it");
        let settling = Job { settling: true, grace: true, ..job(1, None) };
        assert_eq!(decide(full(), &[settling.clone(), late], MAX), Action::Wait);
        assert_eq!(decide(calm(), &[settling.clone(), held(2, Room::Fits)], MAX), Action::Wait);
        assert_eq!(decide(calm(), &[settling, held(3, Room::Free)], MAX), Action::Resume(id(3)));
        let of = |away: u64, free: u64| Room::of(away << 20, free << 20, 8 << 30, 15);
        assert_eq!((of(10, 0), of(900, 2300), of(1600, 2300)), (Room::Free, Room::Fits, Room::Short));
    }
    #[test]
    fn a_small_job_does_not_take_the_place_of_the_last_big_one() {
        let swapping = State { health: Health::Danger, cause: Cause::Memory, why: "the Mac keeps moving memory to the disk" };
        let jobs = [Job { big: false, ..job(1, None) }, job(2, None)];
        assert_eq!(decide(swapping, &jobs, MAX), Action::Wait);
        assert_eq!(decide(full(), &jobs, MAX), Action::Pause(id(2)), "critical is different");
    }
    /// A Mac with room for 4 GB of jobs that each use all their memory all the time.
    /// Returns the seconds of work done, and the GB moved to and from the disk.
    fn replay(sizes: &[f64], by_size: bool) -> (u32, f64) {
        const ROOM: f64 = 4000.0;
        let n = sizes.len();
        let (mut here, mut paused, mut back) = (vec![0.0; n], vec![None; n], vec![None::<u32>; n]);
        let (mut work, mut moved, mut calm_for, mut quiet) = (0, 0.0, 0, 0);
        let mut swapping = Swapping::default();
        for now in 0..1200 {
            let mut speed = 0.0;
            for i in (0..n).filter(|i| paused[*i].is_none()).collect::<Vec<_>>() {
                let want = (sizes[i] - here[i]).min(500.0);
                let mut full: f64 = here.iter().sum::<f64>() + want - ROOM;
                // Memory of paused jobs goes first, then that of the others.
                let mut others: Vec<usize> = (0..n).filter(|o| *o != i).collect();
                others.sort_by_key(|o| paused[*o].is_none());
                for o in others {
                    let out = here[o].min(full.max(0.0));
                    here[o] -= out;
                    full -= out;
                    speed += out;
                }
                here[i] += want;
                speed += want;
                work += (here[i] >= sizes[i] * 0.95) as u32;
            }
            moved += speed / 1000.0;
            let state = swapping.state(speed as u64).unwrap_or(calm());
            calm_for = if state.health == Health::Calm { calm_for + 1 } else { 0 };
            if now < quiet || (state.health == Health::Calm && calm_for < 10) {
                continue;
            }
            let free = ROOM - (0..n).filter(|i| paused[*i].is_none()).map(|i| sizes[i]).sum::<f64>();
            let jobs: Vec<Job> = (0..n)
                .map(|i| Job {
                    hungry: false,
                    grace: back[i].is_some_and(|t| now - t < 30),
                    settling: by_size && back[i].is_some_and(|t| now - t < 10),
                    room: if !by_size || sizes[i] - here[i] < 64.0 {
                        Room::Free
                    } else if free >= sizes[i] {
                        Room::Fits
                    } else {
                        Room::Short
                    },
                    ..job(i as u64, paused[i].map(|t: u32| (now - t) as u64))
                })
                .collect();
            match decide(state, &jobs, MAX) {
                Action::Pause(j) => paused[j.start as usize] = Some(now),
                Action::Resume(j) => (paused[j.start as usize], back[j.start as usize]) = (None, Some(now)),
                _ => continue,
            }
            quiet = now + 3;
        }
        (work, moved)
    }
    #[test]
    fn turns_by_size_move_less_memory_and_get_more_done() {
        for sizes in [&[2000.0, 1600.0, 1700.0, 700.0][..], &[1900.0, 1900.0, 1900.0], &[500.0, 3000.0, 600.0, 700.0]] {
            let (old, new) = (replay(sizes, false), replay(sizes, true));
            assert!(new.0 >= old.0 && new.1 < old.1 * 0.6, "{sizes:?}: {old:?} {new:?}");
            println!("{sizes:?}: before {} s of work, {:.0} GB moved; now {} s, {:.0} GB", old.0, old.1, new.0, new.1);
        }
    }
    #[test]
    fn a_warm_spell_ends_only_after_a_while() {
        let (start, s) = (Instant::now(), Duration::from_secs);
        let mut warm = Warm::default();
        let mut see = |thermal, at| warm.see(thermal, start + s(at), s(30));
        assert_eq!((see(0, 0), see(1, 10), see(0, 20), see(2, 70), see(0, 99)), (None, None, None, None, None));
        assert_eq!((see(0, 100), see(0, 101)), (Some(s(60)), None));
    }
    #[test]
    fn the_last_job_runs_on_purpose_and_the_log_says_so() {
        assert_eq!(decide(full(), &[job(1, None)], MAX), Action::Wait);
        assert!(nothing_more(Some("seeds.py")).ends_with("for now: seeds.py"));
        assert_eq!(nothing_more(None), "nothing left to hold back");
    }
    #[test]
    fn heat_does_not_pause_what_is_cool_already() {
        let cool = |n| Job { cool: true, behind: true, ..slowed(n) };
        assert_eq!(decide(v(1, 80, 2), &[slowed(1), slowed(2)], MAX), Action::Pause(id(2)));
        assert_eq!(decide(v(1, 80, 2), &[cool(1), cool(2)], MAX), Action::Wait);
        assert_eq!(decide(full(), &[cool(1), job(2, None)], MAX), Action::Pause(id(2)), "low memory still does");
        assert_eq!(decide(full(), &[cool(1)], MAX), Action::Wait, "and does not speed up jobs on a hot Mac");
    }
    #[test]
    fn what_you_use_goes_first() {
        let mut s = Sharing::default();
        assert_eq!(s.state(100, 100, 301.0, true, false), None, "nobody is there");
        assert_eq!(s.state(100, 100, 1.0, true, false).unwrap().cause, Cause::Share);
        let share = s.state(100, 100, 1.0, true, false).unwrap();
        assert_eq!(decide(share, &[job(1, None), job(2, None)], MAX), Action::Slow(id(2)));
        assert_eq!(decide(share, &[job(1, None), slowed(2)], MAX), Action::Slow(id(1)), "then the oldest too");
        let long = Job { slowed_for: Some(MAX * 9), ..job(1, None) };
        assert_eq!(decide(share, std::slice::from_ref(&long), MAX), Action::Wait, "the slower cores are no pause");
        (0..9).for_each(|_| assert!(s.state(0, 60, 1.0, true, true).is_none_or(|x| x.health != Health::Calm)));
        let behind = s.state(0, 60, 1.0, true, true).unwrap();
        assert_eq!(behind.cause, Cause::Behind);
        assert_eq!(decide(behind, &[long, job(2, None)], MAX), Action::Wait);
        assert_eq!(Sharing::default().state(100, 70, 1.0, true, false), None, "other cores are free");
        assert_eq!(Sharing::default().state(100, 100, 1.0, false, false), None, "busy, but fine");
        let stuck = Job { starved: true, ..slowed(1) };
        assert_eq!(decide(behind, &[stuck], MAX), Action::Restore(id(1)));
        assert_eq!(s.state(0, 0, 1.0, true, false), None, "one small job may stay where it is");
        (0..20).for_each(|_| assert!(s.state(5, 20, 1.0, true, true).is_none_or(|s| s.cause == Cause::Behind)));
        assert_eq!(s.state(5, 20, 1.0, true, true), None, "there is room again");
        assert_eq!(s.state(90, 90, 301.0, true, true), None, "you left, so they get everything");
    }
    #[test]
    fn swapping_all_the_time_counts_but_a_burst_does_not() {
        let mut s = Swapping::default();
        assert!(s.state(150).is_none_or(|s| s.health != Health::Danger), "opening a big app");
        (0..20).for_each(|_| assert!(s.state(0).is_none_or(|x| x.health != Health::Calm)));
        assert_eq!(s.state(0), None);
        (0..30).for_each(|_| assert!(s.state(60).is_none_or(|x| x.health != Health::Calm)));
        assert_eq!(s.state(60).unwrap().health, Health::Danger);
    }

    #[test]
    fn a_slowed_job_that_stands_still_gets_full_speed() {
        let hot = v(1, 80, 2);
        let stuck = Job { starved: true, ..slowed(2) };
        assert_eq!(decide(hot, &[slowed(1), stuck.clone()], MAX), Action::Restore(id(2)));
        assert_ne!(decide(hot, &[slowed(1), slowed(2)], MAX), Action::Restore(id(2)));
        let held = Job { paused_for: Some(Duration::from_secs(5)), ..stuck };
        assert_ne!(decide(hot, &[slowed(1), held], MAX), Action::Restore(id(2)));
    }
    #[test]
    fn only_a_crisis_is_worth_a_notification() {
        let v = |level, free_pct, thermal, disk_mb| Vitals { level, free_pct, swap_used: 8 << 30, thermal, disk_mb };
        let fine = v(2, 28, 0, 99_999);
        for (quiet, growth, stalls) in [
            (fine, 2 << 30, 0),
            (fine, 0, 2),
            (v(2, 12, 2, 99_999), 1 << 30, 0),
            (v(1, 80, 0, 900), 0, 0),
            (v(4, 28, 0, 99_999), 0, 0),
            (v(2, 5, 0, 99_999), 0, 0),
        ] {
            assert_eq!(crisis(quiet, growth, stalls), None, "{quiet:?}");
        }
        assert!(crisis(v(4, 10, 0, 99_999), 0, 0).is_some() && crisis(v(2, 4, 0, 99_999), 0, 0).is_some());
        assert!(crisis(v(2, 28, 0, 900), 1 << 30, 0).is_some() && crisis(fine, 0, 3).is_some());
        assert_eq!(crisis(v(1, 80, 3, 99_999), 0, 0).unwrap().0, Cause::Heat);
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
    fn a_long_load_is_eased_one_by_one_and_given_back_one_by_one() {
        let mut b = Budget::new(75.0);
        (0..15).for_each(|_| assert!(!b.see(100, 0)));
        assert_eq!(b.state(false), None, "a short burst is free");
        (0..30).for_each(|_| assert!(!b.see(100, 0)));
        let load = b.state(false).unwrap();
        assert_eq!((load.health, load.cause), (Health::Strained, Cause::Load));
        assert_eq!(decide(load, &[job(1, None), job(2, None)], MAX), Action::Slow(id(2)));
        assert_eq!(decide(load, &[job(1, None), slowed(2)], MAX), Action::Slow(id(1)), "the oldest last");
        assert_eq!(decide(load, &[slowed(1), slowed(2)], MAX), Action::Wait);
        (0..10).for_each(|_| assert!(!b.see(10, 0)));
        let steady = b.state(true).unwrap();
        assert_eq!(steady.cause, Cause::Steady);
        assert_eq!(decide(steady, &[slowed(1), job(2, None)], MAX), Action::Wait, "neither way");
        (0..20).for_each(|_| assert!(!b.see(10, 0)));
        assert_eq!(b.state(true), None);
        assert_eq!(decide(calm(), &[slowed(1), slowed(2)], MAX), Action::Restore(id(1)));
    }
    #[test]
    fn the_limit_learns_what_this_mac_can_take() {
        let mut b = Budget::new(75.0);
        assert!(b.see(100, 1) && b.limit == 60.0, "heat lowers it at once");
        (0..9000).for_each(|_| _ = b.see(100, 2));
        assert_eq!(b.limit, 60.0, "but some always stays");
        let mut from_the_top = Budget::new(100.0);
        (0..31).for_each(|_| _ = from_the_top.see(100, 1));
        assert_eq!(from_the_top.limit, 70.0, "and further while it lasts");
        (0..5000).for_each(|_| _ = b.see(0, 0));
        assert!(b.limit <= 65.0, "doing nothing proves nothing");
        let mut b = Budget::new(75.0);
        (0..5000).for_each(|_| _ = b.see(100, 0));
        assert_eq!(b.limit, 100.0, "a Mac that stays cool is soon left alone");
    }
    #[test]
    fn a_cool_mac_with_little_to_do_gives_jobs_everything() {
        // Learned by an older version, on a Mac that was often warm.
        let mut b = Budget::new(20.0);
        (0..3000).for_each(|_| _ = b.see(55, 0));
        assert_eq!(b.state(false), None);
        (0..200).for_each(|_| _ = b.see(30, 0));
        assert_eq!(b.state(true), None, "and what was slowed gets its speed back");
        (0..200).for_each(|_| _ = b.see(100, 0));
        assert_eq!(b.state(false).unwrap().cause, Cause::Load, "a full load still eases off in time");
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
    fn tight_memory_slows_the_newest_but_neither_pauses_nor_resumes() {
        let jobs = [job(1, None), job(2, None), job(3, Some(5))];
        assert_eq!(decide(v(2, 20, 0), &jobs, MAX), Action::Slow(id(2)));
        assert_eq!(decide(v(2, 20, 0), &[job(1, None), slowed(2), job(3, Some(5))], MAX), Action::Wait);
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
        assert_eq!(decide(full(), &[job(2, Some(15))], MAX), Action::Resume(id(2)));
        let jobs = [job(1, None), job(2, Some(5)), job(3, Some(91))];
        assert_eq!(decide(full(), &jobs, MAX), Action::Resume(id(3)));
    }
    #[test]
    fn grace_protects_a_job_that_just_resumed() {
        let late = Job { grace: true, ..job(3, None) };
        assert_eq!(decide(full(), &[job(1, None), job(2, None), late], MAX), Action::Pause(id(2)));
    }
}
