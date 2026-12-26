//! Watches the Mac and pauses the newest heavy job before everything freezes.
use crate::{
    agents::{self, App},
    alert::Alerts,
    byhand,
    fair::{Fair, Use},
    handover::{self, Held, Slowed, Touched},
    jobs::{self, Kids, Table, Work},
    keeper::Keeper,
    lists,
    mac::{self, Id},
    mode,
    policy::{self, Action, Budget, Cause, Health, Job, Room, State},
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{self, Write},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

static STOP: AtomicBool = AtomicBool::new(false);
extern "C" fn stop(_: i32) {
    STOP.store(true, Ordering::Relaxed);
}

pub struct Options {
    pub enforce: bool,
    pub notify: bool,
    pub cpu_cap: u32,
    pub only: Option<i32>,
    pub pause_below: i32,
    pub min_mb: u64,
    pub min_cpu: u64,
    pub max_pause: Duration,
    pub max_agents: usize,
    /// Also hold back your own heavy programs when nothing else helps.
    pub locals: bool,
}

impl Held {
    /// Memory that has to come back before it can really go on.
    fn away(&self, table: &Table) -> u64 {
        self.members.iter().filter_map(|id| table.get(&id.pid)).map(|p| p.away).sum()
    }
}

const BY_HAND: &str = "a person paused it in the dashboard";
const GRACE: Duration = Duration::from_secs(30);
/// Seconds without a key or a mouse move until even the last big job may go on.
const HERE: f64 = 120.0;
/// A job that ran for this long is no command that an agent waits for impatiently.
const LONG: Duration = Duration::from_secs(600);
/// Things must stay calm this many ticks before we undo anything.
const SETTLE: u32 = 10;
/// Time between checks when things get tense, as a swarm needs only seconds.
const TENSE: Duration = Duration::from_millis(250);
/// Waking up this much too late means that everything else stalls too.
const STALL: Duration = Duration::from_millis(200);
/// On a Mac that copes, even a full one, we wake up at most 5 ms late.
const LATE: Duration = Duration::from_millis(20);
/// This long is close to a hang.
const FREEZE: Duration = Duration::from_secs(2);
/// Late enough for you to notice while you type.
const LAG: Duration = Duration::from_millis(100);
/// Checks that a crisis has to last before you hear about it. Holding jobs back
/// often ends it sooner.
const CRISIS: u32 = 10;
/// A slowed job that got almost nothing done for this many checks goes back to
/// full speed for a while. Other programs can fill the slower cores completely.
const STARVED: u32 = 15;
/// Checks from one rest to the next. Short enough that nothing takes a job for stuck.
const TURN: u32 = 8;
/// Percent of one core.
const ALMOST_NOTHING: u64 = 4;

impl Slowed {
    /// A build that took longer than usual should not be a mystery.
    fn report(&self) {
        let seconds = self.since.elapsed().as_secs();
        if seconds >= 60 {
            let name = self.name.split(" (pid").next().unwrap_or(&self.name);
            say(&format!("{name} ran on the slower cores for {seconds} s"));
        }
    }
}

/// For lines that would otherwise come again and again.
#[derive(Default)]
struct Every(Option<Instant>);

impl Every {
    /// True if it was quiet for `gap`.
    fn due(&mut self, gap: Duration) -> bool {
        self.0.replace(Instant::now()).is_none_or(|at| at.elapsed() > gap)
    }
}

/// How long ago that was, for the time a program started.
fn age(start: u64) -> Duration {
    Duration::from_micros(mac::now().saturating_sub(start))
}

/// Prints an event and keeps it for `aheno log`.
fn say(text: &str) {
    println!("{text}");
    log(text);
}

pub fn log(text: &str) {
    let path = crate::home().join("history.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1 << 20) {
        let _ = std::fs::rename(&path, path.with_extension("old"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}  {text}", mac::clock());
    }
}

/// Slows a job, including anything it has started since we last looked.
fn slow(root: Id, name: &str, quiet: bool, table: &Table, kids: &Kids, t: &mut Touched, keeper: &mut Keeper) -> io::Result<()> {
    let s = t.slowed.entry(root).or_insert_with(|| Slowed {
        name: name.into(),
        since: Instant::now(),
        members: HashSet::new(),
        quiet,
        mark: (Instant::now(), 0),
        why: String::new(),
    });
    for p in jobs::tree(root.pid, kids).iter().filter_map(|p| table.get(p)) {
        if !s.members.contains(&p.id) {
            keeper.slow(p.id)?;
            mac::set_slow(p.id, true);
            s.members.insert(p.id);
        }
    }
    Ok(())
}

fn unslow(root: Id, s: &Slowed, keeper: &mut Keeper) -> io::Result<()> {
    let table = mac::processes();
    // Children started a moment ago inherited the slowdown, so include them.
    let now = jobs::tree(root.pid, &jobs::children(&table)).into_iter().filter_map(|p| table.get(&p)).map(|p| p.id);
    let all: HashSet<Id> = s.members.iter().copied().chain(now).collect();
    for id in all {
        mac::set_slow(id, false);
        keeper.unslow(id)?;
    }
    Ok(())
}

fn pause(work: &Work, keeper: &mut Keeper) -> io::Result<Vec<Id>> {
    let mut done: Vec<Id> = vec![];
    // Stop the parent first, then look again for children it had just started.
    for _ in 0..5 {
        let table = mac::processes();
        if table.get(&work.id.pid).map(|p| p.id) != Some(work.id) {
            break;
        }
        let fresh: Vec<Id> = jobs::tree(work.id.pid, &jobs::children(&table))
            .iter()
            .filter_map(|p| table.get(p))
            .filter(|p| !p.stopped && !done.contains(&p.id))
            .map(|p| p.id)
            .collect();
        if fresh.is_empty() {
            break;
        }
        for id in fresh {
            keeper.hold(id)?;
            if mac::signal(id, libc::SIGSTOP) {
                done.push(id);
            } else {
                keeper.free(id)?;
            }
        }
    }
    Ok(done)
}

fn resume(held: &Held, keeper: &mut Keeper) -> io::Result<()> {
    wake(&held.members, keeper)
}

fn wake(members: &[Id], keeper: &mut Keeper) -> io::Result<()> {
    for id in members {
        mac::signal(*id, libc::SIGCONT);
    }
    members.iter().try_for_each(|id| keeper.free(*id))
}

/// What a job heats. The slower cores only help with the first one.
#[derive(Clone, Copy, PartialEq)]
enum Heats {
    Cpu,
    Memory,
    Graphics,
}

/// The last reading: when, graphics time per process, and bytes compressed.
type Reading = (Instant, HashMap<i32, u64>, u64);

/// Which jobs keep the Mac warm although they are slowed.
#[derive(Default)]
struct Heaters {
    last: Option<Reading>,
    /// When it last used a lot.
    jobs: HashMap<Id, (Instant, Heats)>,
}

impl Heaters {
    /// Percent of a core or of the graphics chip. Less makes no heat worth a rest.
    const CPU: u64 = 25;
    const GRAPHICS: u64 = 10;
    /// MB per second. Some is normal on a full Mac.
    const MEMORY: u64 = 600;

    /// Only on a warm Mac. `percents`: what each job uses of a core.
    fn see(&mut self, work: &[Work], kids: &Kids, percents: &HashMap<Id, u64>, big: u64, tick: Duration) {
        self.jobs.retain(|_, (at, _)| at.elapsed() < tick * 60);
        for (id, _) in percents.iter().filter(|(_, p)| **p >= Self::CPU) {
            self.jobs.entry(*id).or_insert((Instant::now(), Heats::Cpu));
        }
        if self.last.as_ref().is_some_and(|(at, ..)| at.elapsed() < tick * 5) {
            return;
        }
        let (graphics, squeezing) = (mac::fake_graphics(), mac::fake_squeezing());
        let now = if graphics.is_some() { HashMap::new() } else { crate::gpu::times() };
        let squeezed = mac::squeezed();
        if let Some((at, before, was)) = self.last.as_ref().filter(|(at, ..)| at.elapsed() < tick * 30) {
            let time = at.elapsed().as_nanos().max(1) as u64;
            let theirs = || work.iter().filter(|w| !w.local);
            let squeezing = squeezing.unwrap_or(squeezed.saturating_sub(*was) * 1000 / time);
            // macOS does not say for whom it does that. The biggest job needs the most room.
            let biggest = theirs().filter(|w| w.mem >= big).max_by_key(|w| w.mem).filter(|_| squeezing >= Self::MEMORY);
            if let Some(w) = biggest {
                self.jobs.insert(w.id, (Instant::now(), Heats::Memory));
            }
            for w in theirs() {
                let used = |pid: &i32| now.get(pid).map_or(0, |t| t.saturating_sub(*before.get(pid).unwrap_or(t)));
                let percent = jobs::tree(w.id.pid, kids).iter().map(used).sum::<u64>() * 100 / time;
                if graphics.unwrap_or(percent) >= Self::GRAPHICS {
                    self.jobs.insert(w.id, (Instant::now(), Heats::Graphics));
                }
            }
        }
        self.last = Some((Instant::now(), now, squeezed));
    }
    /// Something that slower cores change nothing about.
    fn beyond(&self, id: &Id) -> bool {
        self.jobs.get(id).is_some_and(|j| j.1 != Heats::Cpu)
    }
}

/// The limit it has learned, for people.
pub fn learned() -> String {
    match budget().limit {
        n if n >= 100.0 => "This Mac stays cool under long loads, so it is not eased early.".into(),
        n => format!("Long jobs may keep the fast cores {n:.0}% busy before they are eased. It learns this from your Mac."),
    }
}

/// Which file a program is right now. An update puts another one in its place.
fn version_of(program: &std::path::Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(program).ok().map(|m| (m.dev(), m.ino()))
}

/// What this Mac has shown it can take, kept between restarts.
fn budget() -> Budget {
    let text = std::fs::read_to_string(crate::home().join("budget")).unwrap_or_default();
    Budget::new(text.trim().parse().ok().filter(|n: &f32| n.is_finite()).unwrap_or(Budget::START))
}

/// Apps you allowed us to pause, one name per line.
pub fn allowed_apps() -> Vec<String> {
    let text = std::fs::read_to_string(crate::home().join("apps")).unwrap_or_default();
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

/// Memory per app, biggest first.
pub fn app_sizes(table: &Table) -> Vec<(String, u64)> {
    let mut sizes: HashMap<String, u64> = HashMap::new();
    for p in table.values() {
        if let Some(app) = agents::app_name(&mac::path(p.id.pid)) {
            *sizes.entry(agents::nice_name(app).into()).or_default() += p.mem;
        }
    }
    let mut sizes: Vec<_> = sizes.into_iter().collect();
    sizes.sort_by_key(|(name, mem)| (std::cmp::Reverse(*mem), name.clone()));
    sizes
}

/// The app that used the most CPU since `before`.
fn busiest_app(table: &Table, before: &HashMap<Id, u64>) -> Option<String> {
    let mut used: HashMap<&str, u64> = HashMap::new();
    let paths: Vec<_> = table.values().map(|p| (p, mac::path(p.id.pid))).collect();
    for (p, path) in &paths {
        if let (Some(app), Some(was)) = (agents::app_name(path), before.get(&p.id)) {
            *used.entry(app).or_default() += p.cpu_ns.saturating_sub(*was);
        }
    }
    used.into_iter().filter(|(_, ns)| *ns > 0).max_by_key(|(_, ns)| *ns).map(|(app, _)| agents::nice_name(app).into())
}

fn cpu_times(table: &Table) -> HashMap<Id, u64> {
    table.values().map(|p| (p.id, p.cpu_ns)).collect()
}

pub fn gb(mem: u64) -> String {
    format!("{:.1} GB", mem as f64 / (1u64 << 30) as f64)
}

fn biggest_app(table: &Table) -> Option<(String, u64)> {
    app_sizes(table).into_iter().next().filter(|(_, mem)| *mem > 512 << 20)
}

pub fn run(o: Options) -> io::Result<()> {
    let Some(_lock) = crate::queue::try_lock("guard")? else {
        return Err(io::Error::other("another guard is already running"));
    };
    for s in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        unsafe { libc::signal(s, stop as extern "C" fn(i32) as libc::sighandler_t) };
    }
    let tick = Duration::from_millis(std::env::var("AHENO_TICK_MS").ok().and_then(|s| s.parse().ok()).unwrap_or(1000).max(20));
    let _ = crate::ui::save_settings(o.cpu_cap, o.enforce);
    let mut keeper = Keeper::start()?;
    let mut touched = handover::take(&mut keeper)?;
    touched.slowed.values().for_each(|s| println!("still slowed: {}", s.name));
    touched.held.values().for_each(|h| println!("still paused: {}", h.name));
    let mut updated = false;
    let result = watch(&o, tick, &mut keeper, &mut touched, &mut updated);
    // The next guard decides for itself who rests.
    for (_, members) in touched.rests.drain() {
        let _ = wake(&members, &mut keeper);
    }
    if updated {
        // Only comes back if that did not work.
        let e = start_again(&touched, &mut keeper);
        handover::cancel();
        say(&format!("could not start the new version: {e}"));
    }
    for (id, s) in &touched.slowed {
        say(&format!("full speed again: {}", s.name));
        let _ = unslow(*id, s, &mut keeper);
    }
    for h in touched.held.values() {
        say(&format!("resumed {}", h.name));
        let _ = resume(h, &mut keeper);
    }
    result
}

/// Turns into the new version, with the same process id. macOS does not notice.
fn start_again(t: &Touched, keeper: &mut Keeper) -> io::Error {
    use std::os::unix::process::CommandExt;
    match std::env::current_exe().and_then(|me| handover::give(t).and_then(|()| keeper.hand_over()).map(|()| me)) {
        Ok(me) => std::process::Command::new(me).args(std::env::args_os().skip(1)).exec(),
        Err(e) => e,
    }
}

/// What a person should hear about.
struct Warnings {
    alerts: Alerts,
    tick: Duration,
    looked_at: Instant,
    freezes: Vec<Instant>,
    /// Since when, and how much CPU everything had used by then.
    crisis: Option<(Instant, HashMap<Id, u64>)>,
    overload: policy::Overload,
    /// How long, in checks of a second.
    storage_low: f32,
}

impl Warnings {
    fn new(notify: bool, tick: Duration) -> Self {
        let (alerts, overload) = (Alerts::new(notify), policy::Overload::new());
        Self { alerts, tick, looked_at: Instant::now(), freezes: vec![], crisis: None, overload, storage_low: 0.0 }
    }

    /// `felt`: memory is really almost gone, or the Mac lags. `busy`: agents at work.
    #[allow(clippy::too_many_arguments)]
    fn see(
        &mut self,
        vitals: policy::Vitals,
        growth: u64,
        now: State,
        felt: bool,
        table: &Table,
        biggest_job: &Option<(String, u64)>,
        busy: usize,
    ) {
        // In checks of a second, however often we look. Tests have shorter ones.
        let since_look = self.looked_at.elapsed().as_secs_f32() / self.tick.as_secs_f32();
        self.looked_at = Instant::now();
        self.freezes.retain(|at| at.elapsed() < Duration::from_secs(30));
        if let Some((cause, title)) = policy::crisis(vitals, growth, self.freezes.len()) {
            let (since, before) = self.crisis.get_or_insert_with(|| (Instant::now(), cpu_times(table)));
            if since.elapsed() >= self.tick * CRISIS {
                let text = match cause {
                    Cause::Heat => {
                        busiest_app(table, before).map(|app| format!("{app} uses the most CPU. Closing it cools your Mac down."))
                    }
                    _ => biggest_app(table)
                        .map(|(app, mem)| format!("{app} uses the most memory, {}. Closing it helps the most.", gb(mem))),
                };
                let text = text.unwrap_or("Save your work, and close what you do not need.".into());
                if self.alerts.send(crate::alert::CRISIS, &format!("ahenobarbus: {title}"), &text) {
                    say(&format!("notified you: {title}. {text}"));
                }
            }
        } else {
            self.crisis = None;
            let there = now.health == Health::Danger && mac::untouched() < HERE;
            if self.overload.see(now, felt, there, since_look) {
                let who = if busy > 1 { format!("{busy} agents are working at once. ") } else { String::new() };
                let mut most = app_sizes(table);
                most.extend(biggest_job.clone());
                most.sort_by_key(|(_, mem)| std::cmp::Reverse(*mem));
                let most = most.into_iter().filter(|(_, mem)| *mem > 512 << 20).take(2);
                let most: Vec<_> = most.map(|(app, mem)| format!("{app} uses {}", gb(mem))).collect();
                let most = if most.is_empty() { String::new() } else { format!("{}. ", most.join(", ")) };
                let text = format!("{who}{most}Close what you do not need, or your Mac will keep lagging.");
                if self.alerts.send(crate::alert::OVERLOAD, "ahenobarbus: too much is running, your Mac is getting cooked", &text)
                {
                    say(&format!("notified you: too much is running. {text}"));
                }
            }
        }
        // Builds use a lot for a moment, so it has to stay low.
        let low = policy::storage(vitals.disk_mb, None).is_some();
        self.storage_low = if low { self.storage_low + since_look } else { 0.0 };
        if self.storage_low >= 60.0 || vitals.disk_mb >= policy::STORAGE_FINE {
            if let Some(text) = self.alerts.storage(vitals.disk_mb) {
                say(&format!("notified you: {text}"));
            }
        }
    }
}

fn watch(o: &Options, tick: Duration, keeper: &mut Keeper, t: &mut Touched, updated: &mut bool) -> io::Result<()> {
    mac::remember();
    let mut recent: HashMap<Id, Instant> = HashMap::new();
    let mut restored: HashMap<Id, Instant> = HashMap::new();
    let mut cpu: HashMap<Id, u64> = HashMap::new();
    let mut swap: VecDeque<(Instant, u64)> = VecDeque::new();
    let mut ticks = mac::cpu_ticks();
    let (mut slow_ticks, mut slow_at) = (ticks, Instant::now());
    let (mut cores, mut budget) = (mac::core_ticks(), budget());
    let testing = std::env::var_os("AHENO_TEST_VITALS").is_some();
    let (mut sharing, mut swapping) = (policy::Sharing::default(), policy::Swapping::default());
    let (mut share, mut churn) = (None::<State>, None::<State>);
    let mut swapped = mac::swapped();
    let (mut shared, mut evened, mut eased) = (Every::default(), Every::default(), Every::default());
    // Whether each of the last eight looks came late.
    let mut naps = 0u8;
    // CPU time that the jobs of each agent used since the last check.
    let (mut fair, mut even, mut by_agent) =
        (Fair::new(cores.len(), mac::fast_cores()), None::<State>, HashMap::<Id, (u64, u64)>::new());
    // The oldest job moves only if moving the others was not enough.
    let mut others_moved = Instant::now();
    let mut told_stuck: Option<Instant> = None;
    let (mut heat, mut heaters) = (policy::Heat::new(), Heaters::default());
    let (began, mut rested) = (Instant::now(), Every::default());
    let mut late = Duration::ZERO;
    let mut strict = false;
    let mut last_health = None;
    // The most memory each job has used, and what to remember it as.
    let mut needs: HashMap<Id, (Option<(String, std::path::PathBuf)>, u64)> = HashMap::new();
    let mut warm = policy::Warm::default();
    let mut settling: Option<(Id, Instant)> = None;
    let mut published = vec![];
    let mut warnings = Warnings::new(o.notify, tick);
    let mut lagged: Vec<Instant> = vec![];
    let mut biggest_job: Option<(String, u64)> = None;
    let mut theirs: HashMap<Id, Instant> = HashMap::new();
    let ram = mac::ram();
    let mut said: HashMap<&str, Instant> = HashMap::new();
    let mut settled_at = Instant::now();
    let mut last_look = Instant::now();
    let mut quiet_until = Instant::now();
    let mut services = jobs::Services::new();
    let mut services_at: Option<Instant> = None;
    let mut agent_cpu: HashMap<Id, u64> = HashMap::new();
    // One Codex program can be several agents.
    let mut talks: HashMap<Id, usize> = HashMap::new();
    let mut agents_at = Instant::now();
    let mut apps: Vec<App> = vec![];
    let mut crowded = false;
    let mut over_cap = false;
    // Since when nothing helps, and how much CPU everything had used by then.
    let mut stuck: Option<(Instant, HashMap<Id, u64>)> = None;
    let mut asked_help = false;
    let program = std::env::current_exe().ok();
    let started_as = program.as_deref().and_then(version_of);
    println!(
        "watching{}",
        if o.enforce { ". Heavy agent jobs may be slowed or paused for a while." } else { " only. Add --enforce to let it act." }
    );

    while !STOP.load(Ordering::Relaxed) {
        let vitals = mac::vitals();
        swap.push_back((Instant::now(), vitals.swap_used));
        swap.retain(|(at, _)| at.elapsed() <= tick * 10);
        let growth = vitals.swap_used.saturating_sub(swap.iter().map(|s| s.1).min().unwrap_or(0));
        if let Some(spell) = warm.see(vitals.thermal, Instant::now(), tick * 30).filter(|s| *s >= tick * 30) {
            say(&format!("the Mac was warm for {} s, and is cool again", spell.as_secs()));
        }
        let ticks_now = mac::cpu_ticks();
        let cpu_now = mac::cpu_percent(ticks, ticks_now);
        ticks = ticks_now;
        if strict != mode::strict() {
            strict = !strict;
            say(if strict { "strict mode is on" } else { "strict mode is off" });
        }
        let mut now =
            if strict { policy::assess_strict(vitals, growth, cpu_now) } else { policy::assess(vitals, growth, o.pause_below) };
        if late >= STALL && !testing && (now.health, now.cause) != (Health::Danger, Cause::Memory) {
            now = State { health: Health::Danger, cause: Cause::Memory, why: "the Mac is stalling" };
        }
        // Swapping hard, though macOS says that there is memory left.
        let worse = churn.filter(|c| c.health == Health::Danger && now.health != Health::Danger);
        if let Some(c) = churn.filter(|_| worse.is_some() || now.health == Health::Calm) {
            now = c;
        }
        lagged.retain(|at| at.elapsed() < Duration::from_secs(10));
        if late >= LAG && !testing {
            lagged.push(Instant::now());
        }
        // Once is chance.
        let lags = lagged.len() >= 2;
        if !strict {
            now = policy::slow_first(now, lags);
        }
        if last_health != Some(now.why) {
            let line = format!("{} ({}% of memory free)", now.why, vitals.free_pct);
            // Only danger is worth keeping in the history.
            let known = said.insert(now.why, Instant::now()).is_some_and(|at| at.elapsed() < tick * 60);
            if now.health == Health::Danger && now.cause != Cause::Cpu && !known {
                say(&line)
            } else {
                println!("{line}")
            }
            last_health = Some(now.why);
        }
        if now.health != Health::Calm {
            let checks = if now.cause == Cause::Cpu { 3 } else { SETTLE };
            settled_at = settled_at.max(Instant::now() + tick * checks);
        }
        // Before it gets warm, or while it is only that.
        let prevent = now.health == Health::Calm || (now.health == Health::Strained && now.cause == Cause::Heat);
        let load = budget.state(!t.slowed.is_empty());
        let stay = heat.state().filter(|_| now.health == Health::Calm);
        let load = load.filter(|l| l.cause == Cause::Load).or(stay).or(load).filter(|_| !strict && prevent);
        let yours = share.filter(|_| !strict && now.health != Health::Danger);
        let evenly = even.filter(|_| !strict && now.health == Health::Calm);
        let state = if now.health == Health::Calm && crowded && over_cap {
            State { health: Health::Strained, cause: Cause::Crowd, why: "too many agents at once" }
        } else {
            // First what has to move, and then what may stay where it is.
            let moving = yours.filter(|s| s.cause == Cause::Share);
            let moving = moving.or(load.filter(|l| l.cause == Cause::Load)).or(evenly.filter(|f| f.cause == Cause::Fair));
            moving.or(yours).or(load).or(evenly).unwrap_or(if now.health == Health::Calm && Instant::now() < settled_at {
                State { health: Health::Strained, cause: Cause::Nothing, why: "settling down" }
            } else {
                now
            })
        };

        let table = agents::processes();
        if late >= FREEZE && !testing {
            warnings.freezes.push(Instant::now());
        }
        let felt = lags || vitals.level >= 4 || vitals.free_pct <= o.pause_below;
        let busy = apps.iter().map(|a| a.busy).sum();
        warnings.see(vitals, growth, now, felt, &table, &biggest_job, busy);
        if o.only.is_none() && (agents_at.elapsed() >= tick * 2 || agent_cpu.is_empty()) {
            let found = agents::find(&table);
            apps = agents::apps(&agent_cpu, &found, agents_at.elapsed().as_nanos() as u64);
            agents_at = Instant::now();
            agent_cpu = found.iter().map(|a| (a.id, a.cpu_ns)).collect();
            talks = found.iter().map(|a| (a.id, a.working.unwrap_or(1).max(1))).collect();
            let busy = apps.iter().map(|a| a.busy).sum::<usize>();
            if warnings.alerts.too_many(busy, o.max_agents) {
                crowded = true;
                let who = agents::summary(&apps);
                say(&format!("{busy} agents are working at once: {who}"));
            }
            crowded &= busy > o.max_agents;
        }
        let elapsed = last_look.elapsed().as_nanos().max(1) as u64;
        last_look = Instant::now();
        if o.only.is_none() && services_at.is_none_or(|t| t.elapsed() > tick * 30) {
            mac::reap();
            services = mac::services();
            services_at = Some(Instant::now());
            lists::refresh();
            // Updated meanwhile. Undo everything and end; macOS starts the new version.
            let now = program.as_deref().and_then(version_of);
            if started_as.is_some()
                && now.is_some()
                && now != started_as
                && std::env::var_os("XPC_SERVICE_NAME").is_some_and(|n| n.to_string_lossy().starts_with(crate::login::LABEL))
            {
                say("updated, starting again with the new version");
                *updated = true;
                return Err(io::Error::other("updated"));
            }
        }
        let kids = jobs::children(&table);
        let work = jobs::all(&table, &kids, o.only, o.locals, &services);
        if o.enforce {
            let wanted = byhand::read();
            let done: Vec<Id> = t.held.iter().filter(|(id, h)| h.by_hand && !wanted.contains(id)).map(|(id, _)| *id).collect();
            for id in done {
                let h = t.held.remove(&id).expect("listed");
                say(&format!("resumed {}, as you asked", h.name));
                recent.insert(id, Instant::now());
                resume(&h, keeper)?;
            }
            for w in work.iter().filter(|w| wanted.contains(&w.id)) {
                if let Some(h) = t.held.get_mut(&w.id) {
                    h.by_hand = true;
                    h.why = BY_HAND.into();
                } else if !w.stopped {
                    let name = format!("{} (pid {}, {} MB)", w.name, w.id.pid, w.mem >> 20);
                    say(&format!("paused {name}, as you asked"));
                    let members = pause(w, keeper)?;
                    let (local, unattended, since) = (w.local, w.unattended, Instant::now());
                    t.held.insert(
                        w.id,
                        Held { name, local, unattended, members, since, by_hand: true, made_room: false, why: BY_HAND.into() },
                    );
                }
            }
        }
        for w in &work {
            let s = needs.entry(w.id).or_insert_with(|| {
                let args = mac::args(w.id.pid);
                let name = crate::balance::heavy_words(&args);
                (name.and_then(|n| Some((n, crate::balance::project(&args, mac::folder(w.id.pid)?)))), 0)
            });
            s.1 = s.1.max(w.mem);
        }
        needs.retain(|id, (what, most)| {
            let runs = table.get(&id.pid).is_some_and(|p| p.id == *id);
            if let (false, Some((name, folder))) = (runs, what) {
                let _ = crate::sizes::ran(name, folder, *most, age(id.start).as_secs());
            }
            runs
        });
        // Reasons can change every second. A hot Mac stays hot while memory is the bigger problem.
        let cooling = heat.cooling();
        let behind = !strict && (share.is_some() || even.is_some() || cooling);
        // Typing that shows up seconds later is what we are here to prevent.
        // Asked only when something is held back, or has to be.
        let here = (now.health == Health::Danger || !t.held.is_empty()) && mac::untouched() < HERE;
        let you_wait = here && (now.health, now.cause) == (Health::Danger, Cause::Memory);
        // Closing one that is paused would not help much.
        biggest_job = work.iter().filter(|w| !t.held.contains_key(&w.id)).max_by_key(|w| w.mem).map(|w| (w.name.clone(), w.mem));
        let mut busiest: Option<(u64, &str)> = None;
        let (mut now_cpu, mut percents) = (HashMap::new(), HashMap::<Id, u64>::new());
        let mut list: Vec<Job> = vec![];
        theirs.retain(|_, at| at.elapsed() < GRACE * 2);
        for w in &work {
            // Paused by another tool: not ours to manage, and not really running. Some tools
            // let a job run for a moment every few seconds. It is still theirs then.
            let stopped = w.stopped && !t.held.contains_key(&w.id) && !t.rests.contains_key(&w.id);
            if stopped && !recent.contains_key(&w.id) {
                theirs.insert(w.id, Instant::now());
            }
            if theirs.contains_key(&w.id) || stopped {
                continue;
            }
            let used = cpu.get(&w.id).map_or(0, |before| w.cpu_ns.saturating_sub(*before));
            now_cpu.insert(w.id, w.cpu_ns);
            let percent = used * 100 / elapsed;
            percents.insert(w.id, percent);
            if !w.local {
                let (all, full_speed) = by_agent.entry(w.owner).or_default();
                *all += used;
                *full_speed += if t.slowed.contains_key(&w.id) { 0 } else { used };
            }
            if percent >= 25 && busiest.is_none_or(|(most, _)| percent > most) {
                busiest = Some((percent, &w.name));
            }
            let beyond = cooling && heaters.beyond(&w.id);
            let hungry = beyond || percent >= if strict { o.min_cpu / 2 } else { o.min_cpu };
            let slowed_for = t.slowed.get(&w.id).map(|s| s.since.elapsed());
            if (w.mem >> 20 >= o.min_mb || hungry || slowed_for.is_some()) && !t.held.contains_key(&w.id) {
                let grace = recent.get(&w.id).is_some_and(|at| at.elapsed() < GRACE);
                list.push(Job {
                    id: w.id,
                    settling: settling.is_some_and(|(id, at)| id == w.id && at.elapsed() < tick * SETTLE),
                    grace,
                    young: age(w.id.start) < tick * 5,
                    restored: restored.contains_key(&w.id),
                    slowed_for,
                    hungry,
                    // Such a job may need little CPU.
                    starved: !beyond
                        && t.slowed.get_mut(&w.id).is_some_and(|s| {
                            let (since, before) = s.mark;
                            // The first look only takes the CPU time.
                            if before > 0 && since.elapsed() < tick * STARVED {
                                return false;
                            }
                            s.mark = (Instant::now(), w.cpu_ns.max(1));
                            before > 0
                                && w.cpu_ns.saturating_sub(before) * 100 / (since.elapsed().as_nanos() as u64).max(1)
                                    < ALMOST_NOTHING
                        }),
                    local: w.local,
                    unattended: w.unattended,
                    long: here && age(w.id.start) >= LONG,
                    big: w.mem >> 20 >= o.min_mb,
                    yields: you_wait && !w.local,
                    huge: o.min_mb == 0 || w.mem >= (o.min_mb << 20).max(ram / 25),
                    behind,
                    cool: vitals.thermal < 3,
                    over: fair.over(w.owner) && !w.local,
                    light: fair.light(w.owner) && !w.local && !cooling,
                    app: w.local && agents::app_name(&mac::path(w.id.pid)).is_some(),
                    ..Job::default()
                });
            }
        }
        if slow_at.elapsed() >= tick {
            let total_cpu = mac::cpu_percent(slow_ticks, ticks);
            let since = slow_at.elapsed();
            (slow_ticks, slow_at) = (ticks, Instant::now());
            over_cap = total_cpu > o.cpu_cap;
            let new = mac::core_ticks();
            let fast = mac::fast_percent(&cores, &new);
            cores = new;
            let untouched = mac::untouched();
            naps = naps << 1 | (late >= LATE && !testing) as u8;
            let struggling =
                churn.is_some() || naps.count_ones() >= 2 || (now.health == Health::Danger && now.cause == Cause::Memory);
            let next = sharing.state(fast, total_cpu, untouched, struggling, !t.slowed.is_empty());
            if next != share {
                let what = next.map_or("nothing to share", |s| if s.cause == Cause::Share { "make room" } else { "keep it so" });
                println!("{what}: fast cores {fast}% busy, last touched {untouched:.0}s ago");
            }
            share = next;
            let whole = (since.as_nanos() as f32 * cores.len().max(1) as f32).max(1.0);
            let percent = |ns: u64| ns as f32 * 100.0 / whole;
            let used = by_agent.drain().map(|(id, (all, full))| {
                (id, Use { all: percent(all), full_speed: percent(full), agents: talks.get(&id).copied().unwrap_or(1) })
            });
            let used = used.collect();
            even = fair.state(total_cpu, &used, untouched, !t.slowed.is_empty());
            let moved = mac::swapped();
            churn = swapping.state(mac::swap_speed(swapped, moved, since));
            swapped = moved;
            heat.see(vitals.thermal);
            if budget.see(fast, vitals.thermal) {
                let _ = std::fs::write(crate::home().join("budget"), format!("{}", budget.limit));
                say(&format!("learned: long jobs may keep the fast cores {:.0}% busy on this Mac", budget.limit));
            }
            if warnings.alerts.cpu_over(total_cpu, o.cpu_cap) {
                let who = busiest.map_or("No agent job stands out.".into(), |(_, name)| format!("Busiest agent job: {name}."));
                say(&format!("CPU at {total_cpu}%, over your {}% cap. {who}", o.cpu_cap));
            }
        }
        cpu = now_cpu;

        let alive = |id: &Id| table.get(&id.pid).map(|p| p.id) == Some(*id);
        // If a job was killed meanwhile, let any children it left carry on normally.
        for id in t.held.keys().filter(|i| !alive(i) || !work.iter().any(|w| w.id == **i)).copied().collect::<Vec<_>>() {
            resume(&t.held.remove(&id).expect("listed"), keeper)?;
        }
        // Not ours any more, for example because you just protected it.
        let ours = |id: &Id| work.iter().any(|w| w.id == *id);
        for id in t.slowed.keys().copied().collect::<Vec<_>>() {
            if alive(&id) && ours(&id) {
                slow(id, "", false, &table, &kids, t, keeper)?;
            } else {
                let s = t.slowed.remove(&id).expect("listed");
                s.report();
                unslow(id, &s, keeper)?;
            }
        }
        list.extend(t.held.iter().filter(|(_, h)| !h.by_hand).map(|(id, h)| Job {
            id: *id,
            paused_for: Some(h.since.elapsed()),
            room: Room::of(h.away(&table), ram / 100 * vitals.free_pct.max(0) as u64, ram, o.pause_below),
            slowed_for: t.slowed.get(id).map(|s| s.since.elapsed()),
            local: h.local,
            unattended: h.unattended,
            long: here && age(id.start) >= LONG,
            big: true,
            huge: true,
            yields: here && h.made_room && !h.local,
            behind,
            ..Job::default()
        }));
        recent.retain(|_, at| at.elapsed() < GRACE);
        restored.retain(|_, at| at.elapsed() < GRACE);

        // Cooling takes a while, so look at the effect of each step first. A swarm
        // can fill memory within seconds, so there half of the jobs stop at once,
        // and in strict mode all that may.
        // Swapping is slow and steady, so there one job at a time is enough.
        let urgent = state.health == Health::Danger && (strict || (state.cause == Cause::Memory && worse.is_none()));
        // Yours are not counted: they go one by one, once pausing agents did not help.
        let running = list.iter().filter(|j| j.paused_for.is_none() && !j.local).count();
        let mut steps = match (urgent, strict) {
            (true, true) => running.max(1),
            (true, false) => running.div_ceil(2).max(1),
            _ => 1,
        };
        // Moving to the efficient cores harms nothing, so for heat all jobs move at once.
        // Then see if that is enough before pausing any.
        let mut moved = false;
        // Room for your apps cannot wait for that.
        let over = share.filter(|s| s.cause == Cause::Share && !strict && now.cause != Cause::Heat);
        while steps > 0 && (urgent || Instant::now() >= quiet_until || over.is_some()) {
            let label = |id: Id| {
                let w = work.iter().find(|w| w.id == id).expect("came from this list");
                (w, format!("{} (pid {}, {} MB)", w.name, id.pid, w.mem >> 20))
            };
            // Your apps come first whatever else is wrong, and most of all then.
            let oldest =
                list.iter().filter(|j| !j.local).map(|j| j.id).min_by_key(|id| id.start).unwrap_or(Id { pid: 0, start: 0 });
            let make_room = over.map(|s| (s, policy::decide(s, &list, o.max_pause))).filter(|(_, a)| match a {
                Action::Slow(id) => *id != oldest || Instant::now() >= others_moved + tick * 4,
                _ => false,
            });
            let (state, action) = match make_room {
                Some(found) => found,
                None if !urgent && Instant::now() < quiet_until => break,
                None if strict => (state, policy::decide_strict(state, &list)),
                None => (state, policy::decide(state, &list, o.max_pause)),
            };
            if state.cause == Cause::Share && action != Action::Slow(oldest) {
                others_moved = Instant::now();
            }
            let at_once =
                matches!(action, Action::Slow(_)) && (strict || matches!(state.cause, Cause::Heat | Cause::Share | Cause::Fair));
            if moved && !at_once && !strict {
                quiet_until = Instant::now() + tick * 3;
                break;
            }
            moved |= at_once;
            if !at_once {
                steps -= 1;
                quiet_until = Instant::now() + tick * if action == Action::Wait || urgent { 0 } else { 3 };
            }
            // So that the next step sees what this one did.
            for j in list.iter_mut() {
                match action {
                    Action::Slow(id) if id == j.id => j.slowed_for = Some(Duration::ZERO),
                    Action::Pause(id) if id == j.id => j.paused_for = Some(Duration::ZERO),
                    _ => {}
                }
            }
            match action {
                Action::Slow(id) | Action::Pause(id) if !o.enforce => {
                    let verb = if matches!(action, Action::Slow(_)) { "slow" } else { "pause" };
                    if recent.insert(id, Instant::now()).is_none() {
                        say(&format!("would {verb} {}: {}", label(id).1, state.why));
                    }
                }
                Action::Slow(id) => {
                    let name = label(id).1;
                    let quiet = matches!(state.cause, Cause::Load | Cause::Share | Cause::Fair);
                    slow(id, &name, quiet, &table, &kids, t, keeper)?;
                    t.slowed.entry(id).and_modify(|s| s.why = state.why.into());
                    if !quiet {
                        say(&format!("slowed {name}: {}", state.why));
                        continue;
                    }
                    println!("eased {name}");
                    match state.cause {
                        Cause::Share => {
                            if shared.due(tick * 3600) {
                                say(&format!("you are using the Mac, so jobs moved to the slower cores, starting with {name}"));
                            }
                        }
                        Cause::Fair => {
                            let owner = |id: Id| work.iter().find(|w| w.id == id).map(|w| w.owner);
                            if let Some(agent) = owner(id) {
                                let percent = percents.get(&id).map_or(0, |p| *p) as f32 / cores.len().max(1) as f32;
                                let over = fair.moved(agent, percent);
                                list.iter_mut().filter(|j| owner(j.id) == Some(agent)).for_each(|j| j.over = over);
                            }
                            if evened.due(tick * 600) {
                                let (n, limit) = (fair.working(), fair.limit);
                                say(&format!(
                                    "{n} agents share the CPU, up to {limit:.0}% each, so {name} moved to the slower cores"
                                ));
                            }
                        }
                        _ => {
                            if eased.due(tick * 600) {
                                say(&format!("easing off before it gets warm, starting with {name}"));
                            }
                            // The effect shows slowly, so give each step more time.
                            quiet_until = Instant::now() + tick * 5;
                        }
                    }
                }
                Action::Restore(id) => {
                    let s = t.slowed.remove(&id).expect("came from this list");
                    heat.gave_back();
                    let why = match list.iter().find(|j| j.id == id) {
                        Some(j) if j.starved => ". It got almost nothing done",
                        Some(j) if j.light => ". It uses very little",
                        _ => "",
                    };
                    let text = format!("full speed again: {}{why}", s.name);
                    s.report();
                    if s.quiet {
                        println!("{text}")
                    } else {
                        say(&text)
                    }
                    // It had its rest. Only one that came back early is left alone for a while.
                    if state.health != Health::Calm {
                        restored.insert(id, Instant::now());
                    }
                    unslow(id, &s, keeper)?;
                    steps = 0;
                }
                Action::Pause(id) => {
                    let (w, name) = label(id);
                    // Never freeze the app you are using right now.
                    if w.local && mac::front_app() == Some(id.pid) {
                        recent.insert(id, Instant::now());
                        list.retain(|j| j.id != id);
                        steps += 1;
                        continue;
                    }
                    if let Some(members) = t.rests.remove(&id) {
                        wake(&members, keeper)?;
                    }
                    let members = pause(w, keeper)?;
                    if members.is_empty() {
                        quiet_until = Instant::now(); // Nothing was stopped, so look again right away.
                        continue;
                    }
                    say(&format!("paused {name}: {}", state.why));
                    let made_room = state.cause == Cause::Memory && list.iter().any(|j| j.id == id && j.huge);
                    t.held.insert(
                        id,
                        Held {
                            name,
                            local: w.local,
                            unattended: w.unattended,
                            members,
                            since: Instant::now(),
                            by_hand: false,
                            made_room,
                            why: state.why.into(),
                        },
                    );
                }
                Action::Resume(id) => {
                    let h = t.held.remove(&id).expect("came from this list");
                    say(&format!("resumed {} after {}s", h.name, h.since.elapsed().as_secs()));
                    recent.insert(id, Instant::now());
                    if h.away(&table) >= policy::LITTLE {
                        settling = Some((id, Instant::now()));
                    }
                    resume(&h, keeper)?;
                    steps = 0;
                }
                Action::Wait
                    if state.health == Health::Danger
                        && matches!(state.cause, Cause::Memory | Cause::Heat)
                        && o.only.is_none() =>
                {
                    // Everything we may touch is held already. If that does not
                    // help within a few checks, the rest is up to you.
                    steps = 0;
                    let (since, before) = stuck.get_or_insert_with(|| (Instant::now(), cpu_times(&table)));
                    let long = since.elapsed() >= tick * SETTLE;
                    if state.cause == Cause::Heat {
                        if long && !asked_help && heat.at_its_limit() {
                            asked_help = true;
                            let app = busiest_app(&table, before).unwrap_or("Something else".into());
                            say(&format!("still hot, and nothing left to hold back. {app} uses the most CPU"));
                        }
                    } else if let Some((app, mem)) = biggest_app(&table).filter(|_| long && !asked_help) {
                        asked_help = true;
                        // It can come and go all evening.
                        if told_stuck.is_some_and(|at: Instant| at.elapsed() < tick * 600) {
                            continue;
                        }
                        told_stuck = Some(Instant::now());
                        // One job always runs, so that something finishes. Say so, or it looks forgotten.
                        let kept = list.iter().find(|j| j.big && j.paused_for.is_none()).map(|j| label(j.id).1);
                        let what = policy::nothing_more(kept.as_deref());
                        say(&format!("{what}. {app} uses the most memory: {}", gb(mem)));
                    }
                }
                Action::Wait => (stuck, asked_help, steps) = (None, false, 0),
            }
        }
        if heat.cooling() && o.enforce && !work.is_empty() {
            let big = if o.min_mb == 0 { 0 } else { (o.min_mb << 20).max(ram / 25) };
            heaters.see(&work, &kids, &percents, big, tick);
        }
        // All rest at the same time, so that the chip does too.
        let now_in_turn = began.elapsed().as_secs_f32() / (tick * TURN).as_secs_f32() % 1.0;
        let rests = |id: &Id| {
            let heats = heaters.jobs.get(id).filter(|_| !strict && t.slowed.contains_key(id) && !t.held.contains_key(id));
            heats.is_some_and(|(_, what)| now_in_turn >= heat.work(*what != Heats::Cpu || !mac::has_cool_cores()))
        };
        let (sleepy, awake): (Vec<_>, Vec<_>) = work.iter().partition(|w| rests(&w.id));
        let over: Vec<Id> =
            t.rests.keys().filter(|id| awake.iter().any(|w| w.id == **id) || !ours(id) || !alive(id)).copied().collect();
        for id in over {
            wake(&t.rests.remove(&id).expect("listed"), keeper)?;
        }
        for w in sleepy {
            if t.rests.contains_key(&w.id) || theirs.contains_key(&w.id) || w.stopped {
                continue;
            }
            if let Some(s) = t.slowed.get_mut(&w.id) {
                s.why = "the Mac is warm, so it rests for a few seconds in between".into();
            }
            // Others see from this that it is not paused.
            handover::publish(t, &mut published);
            let members = pause(w, keeper)?;
            t.rests.insert(w.id, members);
            if rested.due(tick * 600) {
                let what = match heaters.jobs.get(&w.id).map(|j| j.1) {
                    Some(Heats::Graphics) => "works on the graphics chip",
                    Some(Heats::Memory) => "keeps macOS busy making room in memory",
                    _ => "uses a lot of CPU",
                };
                say(&format!("cooling down: {} {what}, so it rests for a few seconds in between", w.name));
            }
        }
        handover::publish(t, &mut published);
        // Look closer only when seconds matter, as looking costs something too.
        let filling = now.health == Health::Danger && now.cause == Cause::Memory && worse.is_none();
        let tense = strict || filling || growth >= 64 << 20;
        let nothing = work.is_empty() && t.held.is_empty() && t.slowed.is_empty();
        let pace = match (nothing, tense) {
            // Nobody to look after. A job needs longer than this to become a problem.
            (true, false) if now.health == Health::Calm => tick * 3,
            (false, true) => tick.min(TENSE),
            _ => tick,
        };
        let asleep = Instant::now();
        thread::sleep(pace);
        late = asleep.elapsed().saturating_sub(pace);
    }
    Ok(())
}
