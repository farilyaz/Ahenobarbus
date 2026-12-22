//! Watches the Mac and pauses the newest heavy job before everything freezes.
use crate::{
    alert::{Alerts, Kind},
    jobs::{self, Table, Work},
    keeper::Keeper,
    mac::{self, Id},
    policy::{self, Action, Cause, Health, Job, State},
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
}

struct Held {
    name: String,
    members: Vec<Id>,
    since: Instant,
}

const GRACE: Duration = Duration::from_secs(30);
/// Things must stay calm this many checks before we undo anything.
const SETTLE: u32 = 10;

#[derive(Default)]
struct Touched {
    held: HashMap<Id, Held>,
    slowed: HashMap<Id, Slowed>,
}

struct Slowed {
    name: String,
    since: Instant,
    members: HashSet<Id>,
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
fn slow(root: Id, name: &str, table: &Table, t: &mut Touched, keeper: &mut Keeper) -> io::Result<()> {
    let s = t.slowed.entry(root).or_insert_with(|| Slowed { name: name.into(), since: Instant::now(), members: HashSet::new() });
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

pub fn run(o: Options) -> io::Result<()> {
    let Some(_lock) = crate::queue::try_lock("guard")? else {
        return Err(io::Error::other("another guard is already running"));
    };
    for s in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        unsafe { libc::signal(s, stop as extern "C" fn(i32) as libc::sighandler_t) };
    }
    let tick = Duration::from_millis(std::env::var("AHENO_TICK_MS").ok().and_then(|s| s.parse().ok()).unwrap_or(1000).max(20));
    crate::ui::save_settings(o.cpu_cap, o.enforce)?;
    let mut keeper = Keeper::start()?;
    let mut touched = Touched::default();
    let result = watch(&o, tick, &mut keeper, &mut touched);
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

fn watch(o: &Options, tick: Duration, keeper: &mut Keeper, t: &mut Touched) -> io::Result<()> {
    let me = std::process::id() as i32;
    let uid = unsafe { libc::getuid() };
    let mut recent: HashMap<Id, Instant> = HashMap::new();
    let mut cpu: HashMap<Id, u64> = HashMap::new();
    let mut swap: VecDeque<u64> = VecDeque::new();
    let mut alerts = Alerts::new(o.notify);
    let mut ticks = mac::cpu_ticks();
    let mut last_health = None;
    let mut calm_checks = SETTLE;
    let mut last_look = Instant::now();
    let mut quiet_until = Instant::now();
    let mut services: HashSet<i32> = HashSet::new();
    let mut services_at: Option<Instant> = None;
    println!(
        "watching{}",
        if o.enforce { ". Heavy agent jobs may be slowed or paused for a while." } else { " only. Add --enforce to let it act." }
    );

    while !STOP.load(Ordering::Relaxed) {
        let vitals = mac::vitals();
        swap.push_back(vitals.swap_used);
        if swap.len() > 10 {
            swap.pop_front();
        }
        let growth = vitals.swap_used.saturating_sub(*swap.iter().min().unwrap_or(&0));
        let now = policy::assess(vitals, growth, o.pause_below);
        if last_health != Some(now.why) {
            let line = format!("{:?}: {} ({}% memory free)", now.health, now.why, vitals.free_pct);
            // Only danger is worth keeping in the history.
            if now.health == Health::Danger {
                say(&line)
            } else {
                println!("{line}")
            }
            last_health = Some(now.why);
        }
        if now.health == Health::Danger {
            let (kind, title) = match now.cause {
                Cause::Heat => (Kind::Heat, "Your Mac is overheating"),
                _ => (Kind::Memory, "Your Mac is running out of memory"),
            };
            let text = if o.enforce {
                "Ahenobarbus is holding back the newest agent jobs."
            } else {
                "Run `aheno top` to see what is using it."
            };
            alerts.send(kind, title, text);
        }
        calm_checks = if now.health == Health::Calm { calm_checks.saturating_add(1) } else { 0 };
        let state = if now.health == Health::Calm && calm_checks < SETTLE {
            State { health: Health::Strained, cause: Cause::Nothing, why: "settling down" }
        } else {
            now
        };

        let table = mac::processes();
        let elapsed = last_look.elapsed().as_nanos().max(1) as u64;
        last_look = Instant::now();
        if o.only.is_none() && services_at.is_none_or(|t| t.elapsed() > GRACE) {
            services = crate::agent_services();
            services_at = Some(Instant::now());
        }
        let work = jobs::find(&table, o.only, &services, me, uid, &mac::args, &crate::is_queued);
        let ticks_now = mac::cpu_ticks();
        let total_cpu = mac::cpu_percent(ticks, ticks_now);
        ticks = ticks_now;
        let mut busiest: Option<(u64, &str)> = None;
        let mut now_cpu = HashMap::new();
        let mut list: Vec<Job> = vec![];
        for w in &work {
            // Paused by another tool: not ours to manage, and not really running.
            if w.stopped && !t.held.contains_key(&w.id) {
                continue;
            }
            let used = cpu.get(&w.id).map_or(0, |before| w.cpu_ns.saturating_sub(*before));
            now_cpu.insert(w.id, w.cpu_ns);
            let percent = used * 100 / elapsed;
            if percent >= 25 && busiest.is_none_or(|(most, _)| percent > most) {
                busiest = Some((percent, &w.name));
            }
            let hungry = percent >= o.min_cpu;
            let slowed_for = t.slowed.get(&w.id).map(|s| s.since.elapsed());
            if (w.mem >> 20 >= o.min_mb || hungry || slowed_for.is_some()) && !t.held.contains_key(&w.id) {
                let grace = recent.get(&w.id).is_some_and(|at| at.elapsed() < GRACE);
                list.push(Job { id: w.id, paused_for: None, grace, slowed_for, hungry });
            }
        }
        if alerts.cpu_over(total_cpu, o.cpu_cap) {
            let who = busiest.map_or("No agent job stands out.".into(), |(_, name)| format!("Busiest agent job: {name}."));
            say(&format!("CPU at {total_cpu}%, over your {}% cap. {who}", o.cpu_cap));
            alerts.send(Kind::Cpu, &format!("CPU is at {total_cpu}%"), &format!("That is over your {}% cap. {who}", o.cpu_cap));
        }
        cpu = now_cpu;

        let alive = |id: &Id| table.get(&id.pid).map(|p| p.id) == Some(*id);
        // If a job was killed meanwhile, let any children it left carry on normally.
        for id in t.held.keys().filter(|i| !alive(i)).copied().collect::<Vec<_>>() {
            resume(&t.held.remove(&id).expect("listed"), keeper)?;
        }
        for id in t.slowed.keys().copied().collect::<Vec<_>>() {
            if alive(&id) {
                slow(id, "", &table, t, keeper)?;
            } else {
                unslow(id, &t.slowed.remove(&id).expect("listed"), keeper)?;
            }
        }
        list.extend(t.held.iter().map(|(id, h)| Job {
            id: *id,
            paused_for: Some(h.since.elapsed()),
            grace: false,
            slowed_for: t.slowed.get(id).map(|s| s.since.elapsed()),
            hungry: false,
        }));
        recent.retain(|_, at| at.elapsed() < GRACE);

        if Instant::now() >= quiet_until {
            let label = |id: Id| {
                let w = work.iter().find(|w| w.id == id).expect("came from this list");
                (w, format!("{} (pid {}, {} MB)", w.name, id.pid, w.mem >> 20))
            };
            let action = policy::decide(state, &list, o.max_pause);
            // Give macOS time to react before taking another step.
            quiet_until = Instant::now() + tick * if action == Action::Wait { 0 } else { 3 };
            match action {
                Action::Slow(id) | Action::Pause(id) if !o.enforce => {
                    let verb = if matches!(action, Action::Slow(_)) { "slow" } else { "pause" };
                    if recent.insert(id, Instant::now()).is_none() {
                        say(&format!("would {verb} {}: {}", label(id).1, state.why));
                    }
                }
                Action::Slow(id) => {
                    let name = label(id).1;
                    slow(id, &name, &table, t, keeper)?;
                    say(&format!("slowed {name}: {}", state.why));
                }
                Action::Restore(id) => {
                    let s = t.slowed.remove(&id).expect("came from this list");
                    say(&format!("full speed again: {}", s.name));
                    recent.insert(id, Instant::now());
                    unslow(id, &s, keeper)?;
                }
                Action::Pause(id) => {
                    let (w, name) = label(id);
                    let members = pause(w, keeper)?;
                    if members.is_empty() {
                        continue; // Nothing was stopped, so look again right away.
                    }
                    say(&format!("paused {name}: {}", state.why));
                    alerts.send(Kind::Paused, &format!("Paused {}", w.name), "It will carry on by itself. Nothing was lost.");
                    t.held.insert(id, Held { name, members, since: Instant::now() });
                }
                Action::Resume(id) => {
                    let h = t.held.remove(&id).expect("came from this list");
                    say(&format!("resumed {} after {}s", h.name, h.since.elapsed().as_secs()));
                    recent.insert(id, Instant::now());
                    resume(&h, keeper)?;
                }
                Action::Wait => {}
            }
        }
        thread::sleep(tick);
    }
    Ok(())
}
