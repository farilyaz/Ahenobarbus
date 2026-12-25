//! Watches the Mac and pauses the newest heavy job before everything freezes.
use crate::{
    agents::{self, App},
    alert::Alerts,
    byhand,
    fair::{Fair, Use},
    handover::{self, Paused},
    jobs::{self, Table, Work},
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

struct Held {
    name: String,
    local: bool,
    unattended: bool,
    members: Vec<Id>,
    since: Instant,
    /// A person paused it in the dashboard, so only a person lets it go on.
    by_hand: bool,
    /// A big one that stopped because memory was short.
    made_room: bool,
}
impl Held {
    /// Memory that has to come back before it can really go on.
    fn away(&self, table: &Table) -> u64 {
        self.members.iter().filter_map(|id| table.get(&id.pid)).map(|p| p.away).sum()
    }
}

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
const LAG: Duration = Duration::from_millis(200);
/// Checks that a crisis has to last before you hear about it. Holding jobs back
/// often ends it sooner.
const CRISIS: u32 = 10;
/// A slowed job that got almost nothing done for this many checks goes back to
/// full speed for a while. Other programs can fill the slower cores completely.
const STARVED: u32 = 15;
/// Percent of one core.
const ALMOST_NOTHING: u64 = 4;

#[derive(Default)]
struct Touched {
    held: HashMap<Id, Held>,
    slowed: HashMap<Id, Slowed>,
    /// The program was replaced, so the new version should go on from here.
    updated: bool,
}

struct Slowed {
    name: String,
    since: Instant,
    members: HashSet<Id>,
    /// Only to stay cool, which happens too often to report each time.
    quiet: bool,
    /// When we last looked how far it got, and its CPU time then.
    mark: (Instant, u64),
}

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

/// How long ago that was, for the time a program started.
fn age(start: u64) -> Duration {
    std::time::UNIX_EPOCH.elapsed().unwrap_or_default().saturating_sub(Duration::from_micros(start))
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
fn slow(root: Id, name: &str, quiet: bool, table: &Table, t: &mut Touched, keeper: &mut Keeper) -> io::Result<()> {
    let s = t.slowed.entry(root).or_insert_with(|| Slowed {
        name: name.into(),
        since: Instant::now(),
        members: HashSet::new(),
        quiet,
        mark: (Instant::now(), 0),
    });
    for p in jobs::tree(root.pid, &jobs::children(table)).iter().filter_map(|p| table.get(p)) {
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
    for id in &held.members {
        mac::signal(*id, libc::SIGCONT);
    }
    held.members.iter().try_for_each(|id| keeper.free(*id))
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
    let mut touched = Touched::default();
    let (paused, slowed) = handover::take(&mut keeper)?;
    for s in slowed {
        println!("still slowed: {}", s.name);
        let since = Instant::now().checked_sub(s.since).unwrap_or_else(Instant::now);
        let members = s.members.into_iter().collect();
        touched.slowed.insert(s.root, Slowed { name: s.name, since, members, quiet: s.quiet, mark: (Instant::now(), 0) });
    }
    for p in paused {
        println!("still paused: {}", p.name);
        let since = Instant::now().checked_sub(p.since).unwrap_or_else(Instant::now);
        let (local, unattended, by_hand, made_room) = (p.local, p.unattended, p.by_hand, p.made_room);
        touched.held.insert(p.root, Held { name: p.name, local, unattended, members: p.members, since, by_hand, made_room });
    }
    let result = watch(&o, tick, &mut keeper, &mut touched);
    if touched.updated {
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
    let paused = |(id, h): (&Id, &Held)| Paused {
        root: *id,
        name: h.name.clone(),
        members: h.members.clone(),
        since: h.since.elapsed(),
        local: h.local,
        unattended: h.unattended,
        by_hand: h.by_hand,
        made_room: h.made_room,
    };
    let all: Vec<Paused> = t.held.iter().map(paused).collect();
    let slow = |(id, s): (&Id, &Slowed)| handover::Slow {
        root: *id,
        name: s.name.clone(),
        members: s.members.iter().copied().collect(),
        since: s.since.elapsed(),
        quiet: s.quiet,
    };
    let slowed: Vec<handover::Slow> = t.slowed.iter().map(slow).collect();
    match std::env::current_exe().and_then(|me| handover::give(&all, &slowed).and_then(|()| keeper.hand_over()).map(|()| me)) {
        Ok(me) => std::process::Command::new(me).args(std::env::args_os().skip(1)).exec(),
        Err(e) => e,
    }
}

fn watch(o: &Options, tick: Duration, keeper: &mut Keeper, t: &mut Touched) -> io::Result<()> {
    mac::remember();
    let me = std::process::id() as i32;
    let uid = unsafe { libc::getuid() };
    let mut recent: HashMap<Id, Instant> = HashMap::new();
    let mut restored: HashMap<Id, Instant> = HashMap::new();
    let mut cpu: HashMap<Id, u64> = HashMap::new();
    let mut swap: VecDeque<(Instant, u64)> = VecDeque::new();
    let mut alerts = Alerts::new(o.notify);
    let mut ticks = mac::cpu_ticks();
    let (mut slow_ticks, mut slow_at) = (ticks, Instant::now());
    let (mut cores, mut budget, mut eased) = (mac::core_ticks(), budget(), None::<Instant>);
    let testing = std::env::var_os("AHENO_TEST_VITALS").is_some();
    let (mut sharing, mut swapping) = (policy::Sharing::default(), policy::Swapping::default());
    let (mut share, mut churn) = (None::<State>, None::<State>);
    let mut swapped = mac::swapped();
    let mut shared: Option<Instant> = None;
    // The oldest job moves only if moving the others was not enough.
    // Whether each of the last eight looks came late.
    let mut naps = 0u8;
    // CPU time that the jobs of each agent used since the last check.
    let (mut fair, mut even, mut by_agent) =
        (Fair::new(cores.len(), mac::fast_cores()), None::<State>, HashMap::<Id, (u64, u64)>::new());
    let mut evened: Option<Instant> = None;
    let mut others_moved = Instant::now();
    let mut told_stuck: Option<Instant> = None;
    let mut cooling = policy::Cooling::default();
    let mut late = Duration::ZERO;
    let mut strict = false;
    let mut last_health = None;
    // The most memory each job has used, and what to remember it as.
    let mut needs: HashMap<Id, (Option<(String, std::path::PathBuf)>, u64)> = HashMap::new();
    let mut warm = policy::Warm::default();
    let mut settling: Option<(Id, Instant)> = None;
    // Since when it is hot while you use the Mac.
    let mut hot_since: Option<Instant> = None;
    let mut overload = policy::Overload::new();
    let mut lagged_at: Option<Instant> = None;
    let mut storage_low = 0f32;
    let mut looked_at = Instant::now();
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
    let mut freezes: Vec<Instant> = vec![];
    // The same for a crisis.
    let mut crisis: Option<(Instant, HashMap<Id, u64>)> = None;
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
        let load = budget.state(!t.slowed.is_empty()).filter(|_| !strict && prevent);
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
        // In checks of a second, however often we look. Tests have shorter ones.
        let since_look = looked_at.elapsed().as_secs_f32() / tick.as_secs_f32();
        looked_at = Instant::now();
        freezes.retain(|at| at.elapsed() < Duration::from_secs(30));
        if late >= LAG && !testing {
            lagged_at = Some(Instant::now());
        }
        if late >= FREEZE && !testing {
            freezes.push(Instant::now());
        }
        if let Some((cause, title)) = policy::crisis(vitals, growth, freezes.len()) {
            let (since, before) =
                crisis.get_or_insert_with(|| (Instant::now(), table.values().map(|p| (p.id, p.cpu_ns)).collect()));
            if since.elapsed() >= tick * CRISIS {
                let text = match cause {
                    Cause::Heat => {
                        busiest_app(&table, before).map(|app| format!("{app} uses the most CPU. Closing it cools your Mac down."))
                    }
                    _ => biggest_app(&table).map(|(app, mem)| {
                        format!(
                            "{app} uses the most memory, {:.1} GB. Closing it helps the most.",
                            mem as f64 / (1u64 << 30) as f64
                        )
                    }),
                };
                let text = text.unwrap_or("Save your work, and close what you do not need.".into());
                if alerts.send(crate::alert::CRISIS, &format!("ahenobarbus: {title}"), &text) {
                    say(&format!("notified you: {title}. {text}"));
                }
            }
        } else {
            crisis = None;
            let there = now.health == Health::Danger && mac::untouched() < HERE;
            let lags = lagged_at.is_some_and(|at| at.elapsed() < Duration::from_secs(10));
            let felt = lags || vitals.level >= 4 || vitals.free_pct <= o.pause_below;
            if overload.see(now, felt, there, since_look) {
                let busy = apps.iter().map(|a| a.busy).sum::<usize>();
                let who = if busy > 1 { format!("{busy} agents are working at once. ") } else { String::new() };
                let gb = |mem: u64| mem as f64 / (1u64 << 30) as f64;
                let mut most = app_sizes(&table);
                most.extend(biggest_job.clone());
                most.sort_by_key(|(_, mem)| std::cmp::Reverse(*mem));
                let most: Vec<_> = most.into_iter().filter(|(_, mem)| *mem > 512 << 20).take(2).collect();
                let most: Vec<_> = most.iter().map(|(app, mem)| format!("{app} uses {:.1} GB", gb(*mem))).collect();
                let most = if most.is_empty() { String::new() } else { format!("{}. ", most.join(", ")) };
                let text = format!("{who}{most}Close what you do not need, or your Mac will keep lagging.");
                if alerts.send(crate::alert::OVERLOAD, "ahenobarbus: too much is running, your Mac is getting cooked", &text) {
                    say(&format!("notified you: too much is running. {text}"));
                }
            }
        }
        // Builds use a lot for a moment, so it has to stay low.
        storage_low = if policy::storage(vitals.disk_mb, None).is_some() { storage_low + since_look } else { 0.0 };
        if storage_low >= 60.0 || vitals.disk_mb >= policy::STORAGE_FINE {
            if let Some(text) = alerts.storage(vitals.disk_mb) {
                say(&format!("notified you: {text}"));
            }
        }
        if o.only.is_none() && (agents_at.elapsed() >= tick * 2 || agent_cpu.is_empty()) {
            let found = agents::find(&table);
            apps = agents::apps(&agent_cpu, &found, agents_at.elapsed().as_nanos() as u64);
            agents_at = Instant::now();
            agent_cpu = found.iter().map(|a| (a.id, a.cpu_ns)).collect();
            talks = found.iter().map(|a| (a.id, a.writing.unwrap_or(1).max(1))).collect();
            let busy = apps.iter().map(|a| a.busy).sum::<usize>();
            if alerts.too_many(busy, o.max_agents) {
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
                t.updated = true;
                return Err(io::Error::other("updated"));
            }
        }
        let mut work = jobs::find(&table, o.only, &services, me, uid, &mac::args, &crate::is_queued);
        if o.locals && o.only.is_none() {
            let allowed = allowed_apps();
            let may = |p: &mac::Proc| {
                !allowed.is_empty() && agents::app_name(&mac::path(p.id.pid)).is_some_and(|a| allowed.iter().any(|n| n == a))
            };
            work.extend(jobs::locals(&table, &services, &may, me, uid, &mac::args, &crate::is_queued));
        }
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
                } else if !w.stopped {
                    let name = format!("{} (pid {}, {} MB)", w.name, w.id.pid, w.mem >> 20);
                    say(&format!("paused {name}, as you asked"));
                    let members = pause(w, keeper)?;
                    let (local, unattended, since) = (w.local, w.unattended, Instant::now());
                    t.held.insert(w.id, Held { name, local, unattended, members, since, by_hand: true, made_room: false });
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
        let cooling = cooling.see(vitals.thermal, Instant::now(), tick * 600);
        let behind = !strict && (share.is_some() || even.is_some() || cooling);
        // Typing that shows up seconds later is what we are here to prevent.
        // Asked only when something is held back, or has to be.
        let here = (now.health == Health::Danger || !t.held.is_empty()) && mac::untouched() < HERE;
        // The slower cores make little heat, but if a Mac stays hot, less has to run there too.
        let hot = now.health == Health::Danger && now.cause == Cause::Heat && here;
        hot_since = if hot { hot_since.or(Some(Instant::now())) } else { None };
        let too_hot = hot_since.is_some_and(|at| at.elapsed() >= tick * 60);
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
            if w.stopped && !t.held.contains_key(&w.id) && !recent.contains_key(&w.id) {
                theirs.insert(w.id, Instant::now());
            }
            if theirs.contains_key(&w.id) || (w.stopped && !t.held.contains_key(&w.id)) {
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
            let hungry = percent >= if strict { o.min_cpu / 2 } else { o.min_cpu };
            let slowed_for = t.slowed.get(&w.id).map(|s| s.since.elapsed());
            if (w.mem >> 20 >= o.min_mb || hungry || slowed_for.is_some()) && !t.held.contains_key(&w.id) {
                let grace = recent.get(&w.id).is_some_and(|at| at.elapsed() < GRACE);
                list.push(Job {
                    id: w.id,
                    paused_for: None,
                    room: Room::Free,
                    settling: settling.is_some_and(|(id, at)| id == w.id && at.elapsed() < tick * SETTLE),
                    grace,
                    young: age(w.id.start) < tick * 5,
                    restored: restored.contains_key(&w.id),
                    slowed_for,
                    hungry,
                    starved: t.slowed.get_mut(&w.id).is_some_and(|s| {
                        let (since, before) = s.mark;
                        // The first look only takes the CPU time.
                        if before > 0 && since.elapsed() < tick * STARVED {
                            return false;
                        }
                        s.mark = (Instant::now(), w.cpu_ns.max(1));
                        before > 0
                            && w.cpu_ns.saturating_sub(before) * 100 / (since.elapsed().as_nanos() as u64).max(1) < ALMOST_NOTHING
                    }),
                    local: w.local,
                    unattended: w.unattended,
                    long: here && age(w.id.start) >= LONG,
                    big: w.mem >> 20 >= o.min_mb,
                    yields: you_wait && !w.local,
                    huge: o.min_mb == 0 || w.mem >= (o.min_mb << 20).max(ram / 25),
                    behind,
                    cool: slowed_for.is_some() && mac::has_cool_cores() && vitals.thermal < 3 && !too_hot,
                    over: fair.over(w.owner) && !w.local,
                    light: fair.light(w.owner) && !w.local && !cooling,
                    app: w.local && agents::app_name(&mac::path(w.id.pid)).is_some(),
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
            if budget.see(fast, vitals.thermal) {
                let _ = std::fs::write(crate::home().join("budget"), format!("{}", budget.limit));
                say(&format!("learned: long jobs may keep the fast cores {:.0}% busy on this Mac", budget.limit));
            }
            if alerts.cpu_over(total_cpu, o.cpu_cap) {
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
                slow(id, "", false, &table, t, keeper)?;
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
            settling: false,
            grace: false,
            young: false,
            restored: false,
            slowed_for: t.slowed.get(id).map(|s| s.since.elapsed()),
            hungry: false,
            starved: false,
            local: h.local,
            unattended: h.unattended,
            long: here && age(id.start) >= LONG,
            big: true,
            huge: true,
            yields: here && h.made_room && !h.local,
            behind,
            cool: false,
            over: false,
            light: false,
            app: false,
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
                    slow(id, &name, quiet, &table, t, keeper)?;
                    if !quiet {
                        say(&format!("slowed {name}: {}", state.why));
                    } else {
                        println!("eased {name}");
                        if state.cause == Cause::Share {
                            if shared.is_none_or(|at| at.elapsed() > tick * 3600) {
                                say(&format!("you are using the Mac, so jobs moved to the slower cores, starting with {name}"));
                            }
                            shared = Some(Instant::now());
                            continue;
                        }
                        if state.cause == Cause::Fair {
                            let owner = |id: Id| work.iter().find(|w| w.id == id).map(|w| w.owner);
                            if let Some(agent) = owner(id) {
                                let percent = percents.get(&id).map_or(0, |p| *p) as f32 / cores.len().max(1) as f32;
                                let over = fair.moved(agent, percent);
                                list.iter_mut().filter(|j| owner(j.id) == Some(agent)).for_each(|j| j.over = over);
                            }
                            if evened.is_none_or(|at| at.elapsed() > tick * 600) {
                                let (n, limit) = (fair.working(), fair.limit);
                                say(&format!(
                                    "{n} agents share the CPU, up to {limit:.0}% each, so {name} moved to the slower cores"
                                ));
                            }
                            evened = Some(Instant::now());
                            continue;
                        }
                        if eased.is_none_or(|at| at.elapsed() > tick * 600) {
                            say(&format!("easing off before it gets warm, starting with {name}"));
                        }
                        eased = Some(Instant::now());
                        // The effect shows slowly, so give each step more time.
                        quiet_until = Instant::now() + tick * 5;
                    }
                }
                Action::Restore(id) => {
                    let s = t.slowed.remove(&id).expect("came from this list");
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
                    let members = pause(w, keeper)?;
                    if members.is_empty() {
                        quiet_until = Instant::now(); // Nothing was stopped, so look again right away.
                        continue;
                    }
                    say(&format!("paused {name}: {}", state.why));
                    let made_room = state.cause == Cause::Memory && list.iter().any(|j| j.id == id && j.huge);
                    if too_hot && state.cause == Cause::Heat && mac::has_cool_cores() {
                        // One at a time, to see whether that is enough.
                        hot_since = Instant::now().checked_sub(tick * 45);
                        list.iter_mut().filter(|j| j.slowed_for.is_some()).for_each(|j| j.cool = true);
                    }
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
                    let (since, before) =
                        stuck.get_or_insert_with(|| (Instant::now(), table.values().map(|p| (p.id, p.cpu_ns)).collect()));
                    let long = since.elapsed() >= tick * SETTLE;
                    if state.cause == Cause::Heat {
                        if long && !asked_help {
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
                        let gb = mem as f64 / (1u64 << 30) as f64;
                        // One job always runs, so that something finishes. Say so, or it looks forgotten.
                        let kept = list.iter().find(|j| j.big && j.paused_for.is_none()).map(|j| label(j.id).1);
                        let what = policy::nothing_more(kept.as_deref());
                        say(&format!("{what}. {app} uses the most memory: {gb:.1} GB"));
                    }
                }
                Action::Wait => (stuck, asked_help, steps) = (None, false, 0),
            }
        }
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
