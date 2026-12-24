//! What people see: `aheno` live, or `aheno status` once.
use crate::{
    agents::{self, App},
    balance,
    bars::{self, ink, Cells, Hue, Ink, PAST, WIDE},
    byhand, guard, jobs, keeper, lists, mac,
    policy::{self, Health},
    queue,
};
use std::{
    collections::HashSet,
    env, fs,
    io::{self, IsTerminal, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub const CPU_CAP: u32 = 75;
/// More rows than this are only counted.
const JOBS: usize = 5;
/// Jobs below both of these do not matter to your Mac, so they are not shown.
/// Percent of the whole Mac, and MB.
const BUSY: f32 = 3.0;
const BIG: u64 = 300;
const LABEL: usize = 18;
const CLOSE: &str = "press q to close";
const WIDTH: usize = 64;
/// Where the graphs start.
const GRAPH: usize = 22;
/// Room for values, such as `10 agents`, and the gap before them.
const VALUES: usize = 13;
/// A shorter graph than this says nothing.
const SHORTEST: usize = 8;
const BRIGHT: Ink = ink(Hue::White, 0.95);
const SOFT: Ink = ink(Hue::White, 0.62);
const DIM: Ink = ink(Hue::White, 0.4);
/// Enough to look alive, and cheap enough not to add heat.
const FRAME: Duration = Duration::from_millis(120);

/// Colour that disappears when output is not a terminal, or NO_COLOR is set.
#[derive(Clone, Copy)]
pub struct Paint {
    color: bool,
    /// Dark text, for a light terminal.
    day: bool,
}

impl Paint {
    pub fn auto() -> Self {
        let color = io::stdout().is_terminal() && env::var_os("NO_COLOR").is_none();
        Self { color, day: color && light_terminal() }
    }
    /// One line. The background stays that of the terminal.
    fn line(self, cells: &Cells) -> String {
        if !self.color {
            return cells.iter().map(|c| c.ch).collect::<String>().trim_end().into();
        }
        let color = |c: &bars::Cell| c.ink.color(self.day);
        let mut out = String::new();
        for run in cells.chunk_by(|a, b| color(a) == color(b)) {
            let text: String = run.iter().map(|c| c.ch).collect();
            out += &format!("\x1b[38;5;{}m{text}", color(&run[0]));
        }
        out + "\x1b[0m"
    }
}

/// Asks the terminal for its background colour. Dark if it does not say.
fn light_terminal() -> bool {
    let ours = unsafe { libc::tcgetpgrp(libc::STDIN_FILENO) == libc::getpgrp() };
    let keys = if ours { Keys::open() } else { Keys(None) };
    if keys.0.is_none() {
        return false;
    }
    // Every terminal answers the second question, so its answer ends the wait.
    let mut out = io::stdout();
    if out.write_all(b"\x1b]11;?\x1b\\\x1b[c").and_then(|_| out.flush()).is_err() {
        return false;
    }
    let (start, mut answer) = (Instant::now(), vec![]);
    while start.elapsed() < Duration::from_millis(600) {
        answer.extend(keys.read());
        let text = String::from_utf8_lossy(&answer);
        if text.split_once("\x1b[?").is_some_and(|(_, end)| end.contains('c')) {
            return is_light(&text);
        }
        thread::sleep(Duration::from_millis(5));
    }
    false
}

/// `rgb:ffff/ffff/ffff`, with one to four digits for each colour.
fn is_light(answer: &str) -> bool {
    let Some((_, rgb)) = answer.split_once("rgb:") else { return false };
    let part = |s: &str| {
        let hex: String = s.chars().take_while(char::is_ascii_hexdigit).take(4).collect();
        let most = 16f32.powi(hex.len() as i32) - 1.0;
        u32::from_str_radix(&hex, 16).ok().map(|n| n as f32 / most)
    };
    let parts: Vec<f32> = rgb.splitn(3, '/').filter_map(part).collect();
    matches!(parts[..], [r, g, b] if r * 0.3 + g * 0.59 + b * 0.11 > 0.5)
}

fn hue(h: Health) -> Hue {
    match h {
        Health::Calm => Hue::Green,
        Health::Strained => Hue::Amber,
        Health::Danger => Hue::Red,
    }
}

/// Process names can hold anything, including codes that would garble a terminal.
fn clean(name: &str, width: usize) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    if name.chars().count() <= width {
        return format!("{name:<width$}");
    }
    name.chars().take(width - 1).chain(['…']).collect()
}

/// Puts pieces next to each other at fixed columns.
#[derive(Default)]
struct Line(Cells);

impl Line {
    fn at(mut self, column: usize, cells: Cells) -> Self {
        self.0.resize(column, bars::cell(' ', ink(Hue::White, 0.0)));
        self.0.extend(cells);
        self
    }
    fn say(self, column: usize, text: &str, i: Ink) -> Self {
        self.at(column, bars::text(text, i))
    }
    fn dimmed(mut self, by: f32) -> Self {
        for c in &mut self.0 {
            c.ink.light *= by;
        }
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    Working,
    Slowed,
    /// By you, in this dashboard.
    Held,
    Paused,
    /// Not started yet: `aheno hook` waits for room.
    Waiting,
}

/// A job, or several with the same name in the same state.
#[derive(Clone)]
struct Row {
    name: String,
    pid: i32,
    start: u64,
    /// All of them, if there are several.
    ids: Vec<mac::Id>,
    count: usize,
    /// Percent of the whole Mac, so jobs add up to the CPU line.
    cpu: f32,
    mem: u64,
    state: State,
    /// Yours, not an agent's.
    local: bool,
    /// Rows fade in and out.
    light: f32,
}

impl Row {
    /// One word or number is enough: how much it uses, or why it does not.
    fn value(&self) -> (String, Ink) {
        match self.state {
            // Listed for its memory, not its CPU.
            State::Working if self.cpu < BUSY && self.mem >> 20 >= BIG => (format!("{:.1} GB", self.mem as f32 / 1e9), SOFT),
            State::Working => (format!("{:.0}%", self.cpu), SOFT),
            State::Slowed => ("slowed".into(), ink(Hue::Amber, 0.8)),
            State::Held => ("you paused".into(), ink(Hue::Red, 0.95)),
            State::Paused => ("paused".into(), ink(Hue::Red, 0.95)),
            State::Waiting => ("waiting".into(), DIM),
        }
    }
}

/// How many jobs there are in all, listed or not.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Count {
    running: usize,
    paused: usize,
    waiting: usize,
    /// Also counted as running.
    slowed: usize,
    /// Left out of the list. Paused ones do nothing, so they are never in it.
    more: usize,
}

/// Joins jobs that only differ in number, and keeps the biggest. Oldest first
/// within each state, so rows stay in place while their numbers change.
fn group(jobs: Vec<Row>, limit: usize) -> (Vec<Row>, Count) {
    let mut count = Count::default();
    let mut rows: Vec<Row> = vec![];
    for j in jobs {
        match j.state {
            State::Working => count.running += 1,
            State::Slowed => (count.running, count.slowed) = (count.running + 1, count.slowed + 1),
            State::Waiting => count.waiting += 1,
            // Listed, or you could not let it go on.
            State::Held => count.paused += 1,
            State::Paused => {
                count.paused += 1;
                continue;
            }
        }
        match rows.iter_mut().find(|r| (&r.name, r.state, r.local) == (&j.name, j.state, j.local)) {
            Some(r) => {
                r.count += 1;
                r.ids.extend(j.ids);
                r.cpu += j.cpu;
                r.mem += j.mem;
                (r.start, r.pid) = (r.start, r.pid).min((j.start, j.pid));
            }
            None => rows.push(j),
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse((r.state == State::Held, (r.cpu * 80.0) as u64 + (r.mem >> 20))));
    count.more = rows.iter().skip(limit).map(|r| r.count).sum();
    rows.truncate(limit);
    rows.sort_by_key(|r| (r.state, r.start, r.pid));
    (rows, count)
}

#[derive(Clone)]
struct View {
    vitals: policy::Vitals,
    cpu: f32,
    used: f32,
    past: Vec<u32>,
    cap: u32,
    guard: &'static str,
    strict: bool,
    apps: Vec<App>,
    rows: Vec<Row>,
    count: Count,
    /// Stays open until you close it.
    live: bool,
    /// The job you selected with the arrow keys.
    pick: Option<mac::Id>,
}

pub fn heat(level: u64) -> &'static str {
    ["normal", "warm", "hot", "v. hot", "max"][level.min(4) as usize]
}

/// Every line is a name, a graph and a value. `space`: how many lines fit, and
/// how many columns. The numbers matter most, so the graphs give way first.
fn draw(v: &View, frame: usize, space: (usize, usize)) -> Vec<Cells> {
    let (space, columns) = (space.0, space.1.min(WIDTH));
    let wide = columns.saturating_sub(GRAPH + VALUES).min(WIDE);
    let wide = if wide < SHORTEST { 0 } else { wide };
    let values = if wide == 0 { GRAPH.min(columns.saturating_sub(VALUES - 3)) } else { GRAPH + wide + 3 };
    // Names give way too, when even that is not enough.
    let label = LABEL.min(values.saturating_sub(4)).max(4);
    let now = policy::assess(v.vitals, 0, policy::PAUSE_BELOW);
    let row = |name: &str, i: Ink, graph: Cells, value: &str, j: Ink| {
        let line = Line::default().say(2, clean(name, label).trim_end(), i);
        if wide == 0 { line } else { line.at(GRAPH, graph) }.say(values, value, j)
    };
    let mut parts: Vec<Vec<Line>> = vec![];
    parts.push(vec![Line::default().say(2, "ahenobarbus", BRIGHT).say(GRAPH, now.why, ink(hue(now.health), 0.85))]);

    let over = v.cpu.round() as u32 > v.cap;
    let full = match v.vitals.free_pct {
        f if f <= policy::PAUSE_BELOW => Hue::Red,
        f if f < policy::PAUSE_BELOW + 10 => Hue::Amber,
        _ => Hue::White,
    };
    let tint = |h: Hue| if h == Hue::White { SOFT } else { ink(h, 0.9) };
    let warm = [Hue::White, Hue::Amber, Hue::Red, Hue::Red, Hue::Red][v.vitals.thermal.min(4) as usize];
    // One reading makes no chart, so `aheno status` gets a bar.
    let high = if over { Hue::Red } else { Hue::White };
    let cpu = if v.past.is_empty() { bars::level(v.cpu, high, wide) } else { bars::history(&v.past, v.cap, wide) };
    let percent = |p: f32| format!("{p:.0}%");
    parts.push(vec![
        row("cpu", DIM, cpu, &percent(v.cpu), tint(high)),
        row("memory", DIM, bars::level(v.used, full, wide), &percent(v.used), tint(full)),
        row(
            "heat",
            DIM,
            if wide == 0 { vec![] } else { bars::fuse(v.vitals.thermal, wide, frame) },
            heat(v.vitals.thermal),
            tint(warm),
        ),
    ]);

    parts.push(vec![]);
    for a in &v.apps {
        let i = if a.busy > 0 { BRIGHT } else { SOFT };
        let count = format!("{} agent{}", a.agents, if a.agents == 1 { "" } else { "s" });
        // Who takes the most?
        let share = format!("{count} {:.0}%", a.cpu);
        let count = if a.cpu >= 1.0 && share.len() < VALUES { share } else { count };
        parts[2].push(row(&a.name, i, bars::agents(a.agents, a.busy, frame, wide), &count, DIM));
    }
    if v.apps.is_empty() {
        parts[2].push(Line::default().say(2, "no agents", DIM));
    }

    let c = v.count;
    let all = [(c.running, "running"), (c.paused, "paused"), (c.waiting, "waiting")];
    let all: Vec<String> = all.iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}")).collect();
    let all = if all.is_empty() { "nothing heavy".into() } else { all.join(", ") };
    parts.push(vec![Line::default().say(2, "background jobs", DIM).say(GRAPH, &all, DIM)]);
    for r in &v.rows {
        // Same train for every job. Slowed ones move slower, held ones stand still.
        let pace = match r.state {
            State::Working => frame,
            State::Slowed => frame / 4,
            State::Held | State::Paused | State::Waiting => 0,
        };
        let mut cells = bars::train(r.cpu, pace, wide);
        let dim = match r.state {
            State::Working | State::Slowed => 1.0,
            State::Held | State::Paused => 0.45,
            State::Waiting => 0.5 + (frame as f32 * 0.2417).sin() * 0.25,
        };
        cells.iter_mut().for_each(|c| c.ink.light *= dim);
        let name = match r.count {
            1 => r.name.clone(),
            n => format!("{} ×{n}", clean(&r.name, LABEL - 4).trim_end()),
        };
        let (value, i) = r.value();
        parts[3].push(row(&name, if r.state == State::Working { BRIGHT } else { SOFT }, cells, &value, i).dimmed(r.light));
        if v.pick.is_some_and(|id| r.ids.contains(&id)) {
            let line = parts[3].last_mut().expect("just added");
            line.0[0] = bars::cell('›', BRIGHT);
        }
    }
    if c.more > 0 {
        parts[3].push(Line::default().say(2, &format!("+ {} more", c.more), DIM));
    }

    let foot = match v.guard {
        "off" => "protection is off, turn it on: aheno setup".into(),
        on => {
            let strict = if v.strict { ", strict" } else { "" };
            let calm = if on == "on" && c.slowed + c.paused + c.waiting == 0 { ", nothing held back" } else { "" };
            format!("guard {on}{strict}{calm}")
        }
    };
    let quiet = ink(Hue::White, 0.3);
    let mut foot = vec![Line::default().say(2, &foot, quiet)];
    if v.live {
        // On the same line if it fits, and never cut off.
        let used = foot[0].0.len();
        let picked = v.rows.iter().find(|r| v.pick.is_some_and(|id| r.ids.contains(&id)));
        let hint = match picked.map(|r| r.state) {
            _ if v.guard != "on" => "",
            Some(State::Held) => "p lets it go on, ",
            Some(State::Waiting) => "",
            Some(_) => "p pauses it, ",
            None if v.rows.is_empty() => "",
            None => "↑↓ pick a job, ",
        };
        let fits = |t: &String| used + t.chars().count() + 2 <= columns;
        if let Some(text) = [format!("{hint}{CLOSE}"), CLOSE.into()].into_iter().find(fits) {
            foot[0].0.extend(bars::text(&format!(", {text}"), quiet));
        } else {
            foot = vec![Line::default().say(2, CLOSE, quiet)];
            if space > 20 {
                foot.insert(0, Line::default().say(2, if v.guard == "off" { "off: aheno setup" } else { "guard on" }, quiet));
            }
        }
    }
    parts.push(foot);

    // A short terminal gets no empty lines, so that the jobs still fit.
    let gaps = space > parts.iter().map(|p| p.len() + 1).sum();
    let mut out = vec![];
    for part in parts {
        out.extend(gaps.then(Line::default));
        out.extend(part);
    }
    // The last line says how to close it, so it stays.
    if out.len() > space {
        let foot = out.pop();
        out.truncate(space.saturating_sub(1));
        out.extend(foot);
    }
    let cut = |mut l: Line| {
        l.0.truncate(columns);
        l.0
    };
    out.into_iter().map(cut).collect()
}

pub fn guard_mode() -> &'static str {
    // The running guard holds this lock, and writes down its settings.
    if !crate::home().exists() || !matches!(queue::try_lock("guard"), Ok(None)) {
        return "off";
    }
    match settings().1 {
        true => "on",
        false => "watching only",
    }
}

pub fn save_settings(cap: u32, enforce: bool) -> io::Result<()> {
    fs::write(crate::home().join("settings"), format!("{cap} {}", enforce as u8))
}

fn settings() -> (u32, bool) {
    let text = fs::read_to_string(crate::home().join("settings")).unwrap_or_default();
    let mut n = text.split_whitespace().filter_map(|w| w.parse::<u32>().ok());
    (n.next().unwrap_or(CPU_CAP), n.next() == Some(1))
}

/// Looks twice, `gap` apart, because CPU use only exists over time.
fn look(gap: Duration, services: &jobs::Services) -> View {
    let (uid, me) = (unsafe { libc::getuid() }, std::process::id() as i32);
    let allowed = guard::allowed_apps();
    let may = |p: &mac::Proc| agents::app_name(&mac::path(p.id.pid)).is_some_and(|a| allowed.iter().any(|n| n == a));
    let find = |t: &jobs::Table| {
        let mut all = jobs::find(t, None, services, me, uid, &mac::args, &crate::is_queued);
        all.extend(jobs::locals(t, services, &may, me, uid, &mac::args, &crate::is_queued));
        all
    };
    let table = agents::processes();
    let old_agents = agents::find(&table).iter().map(|a| (a.id, a.cpu_ns)).collect();
    let (before, ticks, cores, start) = (find(&table), mac::cpu_ticks(), mac::core_ticks(), Instant::now());
    thread::sleep(gap);
    let cores: Vec<u32> = cores.iter().zip(mac::core_ticks()).map(|(a, b)| mac::share(*a, b)).collect();
    let table = agents::processes();
    // Other programs pause and slow things too. Only ours count as held back.
    let ours: HashSet<mac::Id> = keeper::touched().into_iter().collect();
    let by_hand = byhand::read();
    let (cpu, nanos) = (mac::cpu_percent(ticks, mac::cpu_ticks()), start.elapsed().as_nanos().max(1) as u64);
    let whole = nanos * cores.len().max(1) as u64;
    let mut found: Vec<Row> = find(&table)
        .into_iter()
        .filter(|w| ours.contains(&w.id) || table.get(&w.id.pid).is_none_or(|p| !p.stopped))
        .map(|w| {
            let old = before.iter().find(|b| b.id == w.id).map_or(w.cpu_ns, |b| b.cpu_ns);
            let state = match table.get(&w.id.pid) {
                Some(p) if p.stopped && by_hand.contains(&w.id) => State::Held,
                Some(p) if p.stopped => State::Paused,
                Some(p) if p.slowed && ours.contains(&w.id) => State::Slowed,
                _ => State::Working,
            };
            let cpu = w.cpu_ns.saturating_sub(old) as f32 * 100.0 / whole as f32;
            Row {
                name: w.name,
                pid: w.id.pid,
                start: w.id.start,
                ids: vec![w.id],
                count: 1,
                cpu: cpu.min(100.0),
                mem: w.mem,
                state,
                local: w.local,
                light: 1.0,
            }
        })
        .collect();
    found.retain(|r| r.cpu >= BUSY || r.mem >> 20 >= BIG || r.state != State::Working);
    found.extend(balance::waiting().into_iter().map(|balance::Waiting { id, name, .. }| Row {
        name,
        pid: id.pid,
        start: id.start,
        ids: vec![id],
        count: 1,
        cpu: 0.0,
        mem: 0,
        state: State::Waiting,
        local: false,
        light: 1.0,
    }));
    let (rows, count) = group(found, JOBS);
    let mut apps = agents::apps(&old_agents, &agents::find(&table), nanos);
    apps.iter_mut().for_each(|a| a.cpu = (a.cpu / cores.len().max(1) as f32).min(100.0));
    let vitals = mac::vitals();
    View {
        vitals,
        cpu: cpu as f32,
        used: (100 - vitals.free_pct.clamp(0, 100)) as f32,
        past: vec![],
        cap: settings().0,
        guard: guard_mode(),
        strict: crate::mode::strict(),
        apps,
        rows,
        count,
        live: false,
        pick: None,
    }
}

/// A person is watching, in a terminal that can redraw.
pub fn can_be_live() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal() && env::var("TERM").is_ok_and(|t| t != "dumb")
}

/// The same for scripts and menu bars.
pub fn status_json() {
    let v = look(Duration::from_millis(400), &mac::services());
    let now = policy::assess(v.vitals, 0, policy::PAUSE_BELOW);
    let state = |r: &Row| match r.state {
        State::Working => "running",
        State::Slowed => "slowed",
        State::Held | State::Paused => "paused",
        State::Waiting => "waiting",
    };
    let jobs: Vec<_> = v
        .rows
        .iter()
        .map(|r| {
            serde_json::json!({ "name": r.name, "pid": r.pid, "count": r.count, "state": state(r),
                "cpu_percent": r.cpu.round() as u32, "memory_mb": r.mem >> 20, "yours": r.local })
        })
        .collect();
    let apps: Vec<_> = v
        .apps
        .iter()
        .map(|a| {
            serde_json::json!({ "name": a.name, "agents": a.agents, "working": a.busy,
            "cpu_percent": a.cpu.round() as u32, "memory_mb": a.mem >> 20 })
        })
        .collect();
    let out = serde_json::json!({
        "health": match now.health { Health::Calm => "fine", Health::Strained => "strained", Health::Danger => "danger" },
        "reason": now.why, "cpu_percent": v.cpu.round() as u32, "memory_used_percent": v.used.round() as u32,
        "heat": heat(v.vitals.thermal), "guard": v.guard, "mode": if v.strict { "strict" } else { "safe" },
        "agents": apps, "jobs": jobs,
        "count": { "running": v.count.running, "slowed": v.count.slowed, "paused": v.count.paused, "waiting": v.count.waiting },
    });
    println!("{out}");
}

pub fn status() {
    let view = look(Duration::from_millis(400), &mac::services());
    let p = Paint::auto();
    let columns = if p.color { size().1 } else { WIDTH };
    draw(&view, 0, (usize::MAX, columns)).iter().for_each(|l| println!("{}", p.line(l)));
}

static QUIT: AtomicBool = AtomicBool::new(false);
extern "C" fn quit(_: i32) {
    QUIT.store(true, Ordering::Relaxed);
}
/// Set after someone else stopped and continued us, as the shell may have
/// changed the terminal meanwhile.
static BACK: AtomicBool = AtomicBool::new(false);
extern "C" fn back(_: i32) {
    BACK.store(true, Ordering::Relaxed);
}

/// Uses a separate screen, so your scrollback is untouched afterwards. No wrapping.
const OPEN_SCREEN: &str = "\x1b[?1049h\x1b[?25l\x1b[?7l\x1b[2J";
const CLOSE_SCREEN: &str = "\x1b[0m\x1b[?7h\x1b[?25h\x1b[?1049l";
const CTRL_Z: u8 = 26;

/// Reads single keys while the dashboard is open, and puts the terminal back after.
struct Keys(Option<libc::termios>);

impl Keys {
    fn open() -> Self {
        let mut old: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut old) } != 0 {
            return Self(None);
        }
        let keys = Self(Some(old));
        keys.listen();
        keys
    }
    fn listen(&self) {
        let Some(mut new) = self.0 else { return };
        new.c_lflag &= !(libc::ICANON | libc::ECHO);
        // Never wait for a key.
        (new.c_cc[libc::VMIN], new.c_cc[libc::VTIME]) = (0, 0);
        // We must put the screen back before we stop, so Ctrl-Z is a key like any other.
        (new.c_cc[libc::VSUSP], new.c_cc[libc::VDSUSP]) = (libc::_POSIX_VDISABLE, libc::_POSIX_VDISABLE);
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, &new) };
    }
    fn restore(&self) {
        if let Some(old) = &self.0 {
            unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSANOW, old) };
        }
    }
    fn read(&self) -> Vec<u8> {
        let mut keys = [0u8; 32];
        let n =
            if self.0.is_some() { unsafe { libc::read(libc::STDIN_FILENO, keys.as_mut_ptr().cast(), keys.len()) } } else { 0 };
        keys[..n.max(0) as usize].to_vec()
    }
    /// Did these keys ask to close it?
    fn quit(keys: &[u8]) -> bool {
        // Escape alone closes too, but arrow keys also start with it.
        keys[..] == [27] || keys.iter().any(|k| b"qQ".contains(k))
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        self.restore();
    }
}

/// A made-up busy half minute, to see what everything looks like.
fn demo(second: usize) -> View {
    let s = second % 26;
    let used = [41, 42, 45, 49, 54, 59, 64, 69, 74, 79, 83, 86, 87, 84, 81, 78, 75, 72, 70, 71, 72, 70, 62, 54, 47, 42][s];
    let thermal = [0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 2, 2, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0][s];
    // Each job: name, pid, memory, CPU, and the seconds it runs, is slowed and is paused.
    type Span = std::ops::Range<usize>;
    let jobs: [(&str, i32, u64, usize, Span, Span, Span); 5] = [
        ("cargo test", 4122, 610, 30, 1..24, 0..0, 0..0),
        ("train.py", 4189, 940, 26, 3..23, 9..19, 0..0),
        ("pytest", 4202, 420, 19, 5..23, 8..18, 0..0),
        ("vitest", 4215, 380, 17, 6..22, 7..18, 11..17),
        ("next build", 4228, 0, 0, 7..20, 0..0, 0..0),
    ];
    let row = |(name, pid, mb, cpu, run, slow, pause): (&str, i32, u64, usize, Span, Span, Span)| {
        let (state, cpu) = match () {
            _ if name == "next build" => (State::Waiting, 0),
            _ if pause.contains(&s) => (State::Paused, 0),
            _ if slow.contains(&s) => (State::Slowed, cpu / 4),
            _ => (State::Working, cpu + (s * 7 + pid as usize) % 4),
        };
        run.contains(&s).then(|| Row {
            name: name.into(),
            pid,
            start: pid as u64,
            ids: vec![mac::Id { pid, start: pid as u64 }],
            count: 1,
            cpu: cpu as f32,
            mem: mb << 20,
            state,
            local: false,
            light: 1.0,
        })
    };
    let (rows, count) = group(jobs.into_iter().filter_map(row).collect(), JOBS);
    let cpu = (rows.iter().map(|r| r.cpu).sum::<f32>() as i32 + 6 + s as i32 % 4).min(100);
    View {
        vitals: policy::Vitals { level: 1, free_pct: 100 - used, swap_used: (used as u64) << 24, thermal, disk_mb: 99_999 },
        cpu: cpu as f32,
        used: used as f32,
        past: vec![],
        cap: CPU_CAP,
        guard: "on, demo data",
        strict: false,
        apps: {
            let live = |names: &[&str]| rows.iter().filter(|r| names.contains(&r.name.as_str())).collect::<Vec<_>>();
            let app = |name: &str, agents, jobs: Vec<&Row>| App {
                name: name.into(),
                agents,
                busy: jobs.len().min(agents),
                mem: jobs.iter().map(|r| r.mem).sum::<u64>() + ((agents as u64 * 170) << 20),
                cpu: jobs.iter().map(|r| r.cpu).sum::<f32>() + 1.0,
            };
            vec![
                app("Claude app", 3, live(&["cargo test", "pytest", "next build"])),
                app("Codex app", 2, live(&["train.py"])),
                app("Claude Code", 1, live(&["vitest"])),
            ]
        },
        rows,
        count,
        live: false,
        pick: None,
    }
}

pub fn top(pretend: bool) -> io::Result<()> {
    if !io::stdout().is_terminal() {
        return Err(io::Error::other("top needs a terminal. Try: aheno status"));
    }
    for s in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        unsafe { libc::signal(s, quit as extern "C" fn(i32) as libc::sighandler_t) };
    }
    unsafe { libc::signal(libc::SIGCONT, back as extern "C" fn(i32) as libc::sighandler_t) };
    let (send, views) = mpsc::channel();
    // Reading takes a while, so it happens apart from the drawing.
    thread::spawn(move || {
        for second in (0..).take_while(|_| pretend) {
            if send.send(demo(second)).is_err() {
                return;
            }
            thread::sleep(Duration::from_secs(1));
        }
        let (mut services, mut at, mut gap) = (mac::services(), Instant::now(), 250);
        while send.send(look(Duration::from_millis(gap), &services)).is_ok() {
            gap = 950;
            if at.elapsed() > Duration::from_secs(20) {
                (services, at) = (mac::services(), Instant::now());
                lists::refresh();
            }
        }
    });
    let p = Paint::auto();
    let keys = Keys::open();
    let mut out = io::stdout();
    write!(out, "{OPEN_SCREEN}")?;
    let mut shown: Option<View> = None;
    let mut target: Option<View> = None;
    let mut past = vec![];
    let mut frame = 0;
    let (mut pick, mut missing) = (None, 0);
    let result = loop {
        let typed = keys.read();
        if QUIT.load(Ordering::Relaxed) || Keys::quit(&typed) {
            break Ok(());
        }
        if typed.contains(&CTRL_Z) {
            keys.restore();
            let _ = write!(out, "{CLOSE_SCREEN}").and_then(|_| out.flush());
            // The whole group, as the shell expects. We go on here after `fg`.
            unsafe { libc::kill(0, libc::SIGTSTP) };
            BACK.store(true, Ordering::Relaxed);
        }
        if BACK.swap(false, Ordering::Relaxed) {
            keys.listen();
            let _ = write!(out, "{OPEN_SCREEN}");
        }
        for v in views.try_iter() {
            past.push(v.cpu as u32);
            past.drain(..past.len().saturating_sub(PAST));
            target = Some(v);
        }
        if let Some(t) = &target {
            let mut view = glide(shown.as_ref(), t, &past);
            if !pretend && t.guard == "on" {
                // A job that just went on is idle for a moment, and not listed. Wait for it.
                match choose(&t.rows, pick, &typed) {
                    None if pick.is_some() && missing < 40 => missing += 1,
                    now => (pick, missing) = (now, 0),
                }
                let row = t.rows.iter().find(|r| pick.is_some_and(|id| r.ids.contains(&id)));
                if let Some(r) = row.filter(|r| r.state != State::Waiting && typed.contains(&b'p')) {
                    // The guard sees it within a second.
                    let _ = byhand::set(&r.ids, r.state != State::Held);
                }
                view.pick = pick;
            }
            let lines = draw(&view, frame, size());
            // Clear the rest of each line instead of the screen, so nothing flickers.
            let body = lines.iter().map(|l| p.line(l)).collect::<Vec<_>>().join("\x1b[K\r\n");
            if let Err(e) = write!(out, "\x1b[H{body}\x1b[K\x1b[J").and_then(|_| out.flush()) {
                break Err(e);
            }
            shown = Some(view);
            frame += 1;
        }
        thread::sleep(FRAME);
    };
    let _ = write!(out, "{CLOSE_SCREEN}");
    let _ = out.flush();
    result
}

/// The selected job after these keys. It stays selected when rows move.
fn choose(rows: &[Row], pick: Option<mac::Id>, keys: &[u8]) -> Option<mac::Id> {
    let mut at = pick.and_then(|id| rows.iter().position(|r| r.ids.contains(&id)));
    let last = rows.len().checked_sub(1)?;
    for key in keys.windows(3).filter(|k| k[0] == 27 && b"[O".contains(&k[1])) {
        at = match (key[2], at) {
            (b'A', None) => Some(last),
            (b'A', Some(n)) => Some(n.saturating_sub(1)),
            (b'B', n) => Some(n.map_or(0, |n| (n + 1).min(last))),
            _ => at,
        };
    }
    at.map(|n| pick.filter(|id| rows[n].ids.contains(id)).unwrap_or(rows[n].ids[0]))
}

/// Moves the bars part of the way to the newest reading, so they glide.
fn glide(from: Option<&View>, to: &View, past: &[u32]) -> View {
    let ease = |a: f32, b: f32| if (b - a).abs() < 0.5 { b } else { a + (b - a) * 0.3 };
    let mut v = to.clone();
    v.past = past.to_vec();
    v.live = true;
    if let Some(old) = from {
        v.cpu = ease(old.cpu, to.cpu);
        v.used = ease(old.used, to.used);
        for r in &mut v.rows {
            if let Some(o) = old.rows.iter().find(|o| (o.pid, &o.name) == (r.pid, &r.name)) {
                r.cpu = ease(o.cpu, r.cpu);
                r.light = (o.light + 0.12).min(1.0);
            } else {
                r.light = 0.1;
            }
        }
        // Finished jobs stay for a moment while they fade out.
        let gone = |o: &&Row| o.light > 0.2 && !to.rows.iter().any(|r| (r.pid, &r.name) == (o.pid, &o.name));
        let leaving: Vec<Row> = old.rows.iter().filter(gone).map(|o| Row { light: o.light - 0.14, ..o.clone() }).collect();
        v.rows.extend(leaving);
        v.rows.sort_by_key(|r| (r.state, r.start, r.pid));
    }
    v
}

/// Lines and columns of the window.
fn size() -> (usize, usize) {
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) } == 0;
    if ok && size.ws_row > 0 {
        (size.ws_row as usize, if size.ws_col > 0 { size.ws_col as usize } else { 80 })
    } else {
        (24, 80)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, pid: i32, state: State) -> Row {
        Row {
            name: name.into(),
            pid,
            start: pid as u64,
            ids: vec![mac::Id { pid, start: pid as u64 }],
            count: 1,
            cpu: 22.0,
            mem: 1200 << 20,
            state,
            local: false,
            light: 1.0,
        }
    }
    fn app(name: &str, agents: usize, busy: usize) -> App {
        App { name: name.into(), agents, busy, mem: 600 << 20, cpu: 12.0 }
    }
    fn view() -> View {
        View {
            vitals: policy::Vitals { level: 1, free_pct: 51, swap_used: 4 << 30, thermal: 2, disk_mb: 99_999 },
            cpu: 91.0,
            used: 49.0,
            past: vec![40, 91],
            cap: 75,
            guard: "on",
            strict: true,
            apps: vec![app("Claude app", 3, 1), app("Codex app", 2, 2)],
            rows: vec![
                Row { local: true, ..row("a-really-long-script-name-that-never-ends.py", 99999, State::Slowed) },
                row("make", 5, State::Waiting),
            ],
            count: Count { running: 3, paused: 24, waiting: 1, slowed: 1, more: 2 },
            live: false,
            pick: None,
        }
    }
    fn plain(v: &View, space: usize) -> Vec<String> {
        draw(v, 0, (space, 80)).iter().map(|l| Paint { color: false, day: false }.line(l)).collect()
    }

    #[test]
    fn plain_output_has_no_codes_and_fits_a_narrow_window() {
        let lines = plain(&view(), 99);
        assert!(lines.iter().all(|l| l.chars().count() <= WIDTH && !l.contains('\x1b')));
        let text = lines.join("\n");
        let parts = [
            "ahenobarbus",
            "the Mac is overheating",
            "91%",
            "49%",
            "hot",
            "Claude app",
            "3 agents",
            "2 agents",
            "slowed",
            "waiting",
            "background jobs     3 running, 24 paused, 1 waiting",
            "+ 2 more",
            "guard on, strict",
            "…",
        ];
        for part in parts {
            assert!(text.contains(part), "missing {part}:\n{text}");
        }
    }
    #[test]
    fn the_terminal_keeps_its_own_background() {
        for l in draw(&view(), 0, (99, 80)) {
            let line = Paint { color: true, day: false }.line(&l);
            assert!(!line.contains("[48;") && line.ends_with("\x1b[0m"));
        }
    }
    #[test]
    fn light_and_dark_terminals_are_told_apart() {
        assert!(is_light("\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?1;2c"));
        assert!(is_light("\x1b]11;rgb:fd/f6/e3\x07"));
        for dark in ["\x1b]11;rgb:0000/1b1b/1f1f\x1b\\\x1b[?62c", "\x1b[?1;2c", "", "rgb:zz/ff"] {
            assert!(!is_light(dark), "{dark:?}");
        }
    }
    #[test]
    fn a_calm_mac_says_that_nothing_is_held_back() {
        let text = plain(&View { rows: vec![], count: Count::default(), strict: false, ..view() }, 99).join("\n");
        assert!(text.contains("nothing heavy") && text.contains("guard on, nothing held back"), "{text}");
        assert!(!plain(&view(), 99).join("\n").contains("nothing held back"));
    }
    #[test]
    fn a_small_window_keeps_the_numbers_and_the_way_out() {
        let live = View { live: true, ..view() };
        for (lines, columns) in [(40, 60), (24, 45), (24, 34), (12, 30), (6, 30), (40, 24)] {
            let text: Vec<String> =
                draw(&live, 3, (lines, columns)).iter().map(|l| Paint { color: false, day: false }.line(l)).collect();
            let all = text.join("\n");
            assert!(text.len() <= lines && text.iter().all(|l| l.chars().count() <= columns), "{lines}x{columns}\n{all}");
            assert!(all.contains("91%") && all.contains("49%") && all.contains("hot"), "{lines}x{columns}\n{all}");
            assert!(text.last().unwrap().contains(CLOSE), "{lines}x{columns}\n{all}");
        }
    }
    #[test]
    fn a_short_terminal_keeps_the_jobs() {
        let v = view();
        let lines = plain(&v, 11);
        assert!(lines.len() <= 11 && lines.iter().any(|l| l.contains("waiting")), "{}", lines.join("\n"));
        assert!(lines[0].contains("ahenobarbus") && lines[0].contains("overheating"));
    }
    #[test]
    fn names_graphs_and_values_line_up() {
        // The title and the heading of the jobs are text all the way.
        let heading = |l: &Cells| ["ah", "ba"].iter().any(|h| l[2..4].iter().map(|c| c.ch).eq(h.chars()));
        for l in draw(&view(), 7, (99, 80)).iter().filter(|l| l.len() > 51 && !heading(l)) {
            assert!(l[50].ch == ' ' && l[51].ch != ' ' && l[GRAPH - 1].ch == ' ');
        }
    }
    #[test]
    fn jobs_fade_in_and_out() {
        let (empty, full) = (View { rows: vec![], ..view() }, view());
        let mut now = glide(Some(&empty), &full, &[]);
        assert!(now.rows[0].light < 0.2);
        (0..10).for_each(|_| now = glide(Some(&now), &full, &[]));
        assert_eq!(now.rows[0].light, 1.0);
        now = glide(Some(&now), &empty, &[]);
        assert!(now.rows.len() == 2 && now.rows[0].light < 1.0);
        (0..10).for_each(|_| now = glide(Some(&now), &empty, &[]));
        assert!(now.rows.is_empty());
    }
    #[test]
    fn arrow_keys_pick_a_job_and_the_way_to_let_it_go_on_is_shown() {
        let rows = [row("a", 1, State::Working), row("b", 2, State::Held), row("c", 3, State::Working)];
        let id = |n: i32| Some(mac::Id { pid: n, start: n as u64 });
        assert_eq!((choose(&rows, None, b"x"), choose(&rows, None, b"\x1b[B")), (None, id(1)));
        assert_eq!((choose(&rows, id(1), b"\x1b[B\x1b[B\x1b[B"), choose(&rows, id(2), b"\x1bOA")), (id(3), id(1)));
        assert_eq!(choose(&rows, id(9), b""), None, "it has ended");
        assert_eq!(choose(&[], id(1), b"\x1b[B"), None);
        let v = View { rows: rows.to_vec(), live: true, strict: false, pick: id(2), ..view() };
        let text = plain(&v, 99);
        assert!(text.iter().any(|l| l.starts_with("› b") && l.contains("you paused")), "{}", text.join("\n"));
        assert!(text.last().unwrap().contains("p lets it go on, press q to close"));
        assert_eq!(group(rows.to_vec(), 1).0[0].name, "b", "always listed, or you could not let it go on");
    }
    #[test]
    fn strange_names_cannot_garble_the_terminal() {
        assert_eq!(clean("bad\x1b[2Jname", 12), "bad[2Jname  ");
    }
    #[test]
    fn the_demo_agrees_with_the_real_rules() {
        for s in 0..26 {
            let v = demo(s);
            let now = policy::assess(v.vitals, 0, policy::PAUSE_BELOW);
            let held = v.rows.iter().any(|r| r.state != State::Working);
            assert!(now.health != Health::Danger || held, "second {s}");
            assert!(v.rows.first().is_none_or(|oldest| oldest.state == State::Working));
        }
    }
    #[test]
    fn same_jobs_are_joined_and_rows_keep_their_order() {
        use State::*;
        let jobs =
            vec![row("b", 5, Slowed), row("a", 9, Working), row("b", 4, Slowed), row("b", 7, Working), row("c", 3, Paused)];
        let (rows, count) = group(jobs.clone(), 8);
        let seen: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.pid, r.count, r.state)).collect();
        assert_eq!(seen, [("b", 7, 1, Working), ("a", 9, 1, Working), ("b", 4, 2, Slowed)], "paused ones are only counted");
        assert_eq!(count, Count { running: 4, paused: 1, waiting: 0, slowed: 2, more: 0 });
        assert_eq!(rows[2].mem >> 20, 2400);
        assert_eq!(group(jobs, 1).1.more, 2, "hidden jobs are counted");
    }
    #[test]
    fn bars_glide_and_then_arrive() {
        let to = view();
        let mut now = View { cpu: 0.0, ..view() };
        now = glide(Some(&now), &to, &[]);
        assert!(now.cpu > 10.0 && now.cpu < 60.0);
        (0..30).for_each(|_| now = glide(Some(&now), &to, &[]));
        assert_eq!(now.cpu, 91.0);
    }
}
