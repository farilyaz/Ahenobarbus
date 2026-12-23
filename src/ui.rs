//! What people see: `aheno status` once, or `aheno top` live.
use crate::{
    agents::{self, App},
    balance,
    bars::{self, ink, Cells, Hue, Ink, BACKGROUND, CHART, PAST},
    guard, jobs, mac,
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
const LABEL: usize = 18;
const WIDTH: usize = 80;
const BRIGHT: Ink = ink(Hue::White, 0.95);
const SOFT: Ink = ink(Hue::White, 0.62);
const DIM: Ink = ink(Hue::White, 0.4);
/// Enough to look alive, and cheap enough not to add heat.
const FRAME: Duration = Duration::from_millis(120);

/// Colour that disappears when output is not a terminal, or NO_COLOR is set.
#[derive(Clone, Copy)]
pub struct Paint(bool);

impl Paint {
    pub fn auto() -> Self {
        Self(io::stdout().is_terminal() && env::var_os("NO_COLOR").is_none())
    }
    /// One line on our own dark background, so it looks the same in any theme.
    fn line(self, cells: &Cells) -> String {
        if !self.0 {
            let plain = |c: &bars::Cell| match c.lower {
                Some(_) => '█',
                None => c.ch,
            };
            return cells.iter().map(plain).collect::<String>().trim_end().into();
        }
        let mut out = format!("\x1b[48;5;{BACKGROUND}m");
        for run in cells.chunk_by(|a, b| (a.ink.color(), a.lower.map(Ink::color)) == (b.ink.color(), b.lower.map(Ink::color))) {
            let under = run[0].lower.map_or(BACKGROUND, Ink::color);
            let text: String = run.iter().map(|c| c.ch).collect();
            out += &format!("\x1b[38;5;{};48;5;{under}m{text}", run[0].ink.color());
        }
        let rest = WIDTH.saturating_sub(cells.len());
        out + &format!("\x1b[48;5;{BACKGROUND}m{:rest$}", "")
    }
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

fn size(bytes: u64) -> String {
    let mb = bytes >> 20;
    if mb < 1000 {
        format!("{mb} MB")
    } else {
        format!("{:.1} GB", bytes as f64 / (1u64 << 30) as f64)
    }
}

/// Puts pieces next to each other at fixed columns.
#[derive(Default)]
struct Line(Cells);

impl Line {
    fn at(mut self, column: usize, cells: Cells) -> Self {
        self.0.resize(column, bars::cell(' ', ink(Hue::White, 0.0)));
        self.0.extend(cells);
        self.0.truncate(WIDTH);
        self
    }
    fn say(self, column: usize, text: &str, i: Ink) -> Self {
        self.at(column, bars::text(text, i))
    }
    /// Text that ends before `column`.
    fn until(self, column: usize, text: &str, i: Ink) -> Self {
        self.say(column.saturating_sub(text.chars().count()), text, i)
    }
    fn dimmed(mut self, by: f32) -> Self {
        for c in &mut self.0 {
            c.ink.light *= by;
            c.lower = c.lower.map(|l| ink(l.hue, l.light * by));
        }
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    Working,
    Slowed,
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
    fn state(&self) -> (&'static str, Ink) {
        match self.state {
            State::Working if self.cpu < 1.0 => ("idle", DIM),
            State::Working => ("working", BRIGHT),
            State::Slowed => ("slowed", ink(Hue::Amber, 0.8)),
            State::Paused => ("paused", ink(Hue::Red, 0.95)),
            State::Waiting => ("waiting", SOFT),
        }
    }
}

/// Joins jobs that only differ in number. Oldest first within each state, so
/// rows stay in place while their numbers change.
fn group(jobs: Vec<Row>, limit: usize) -> (Vec<Row>, usize) {
    let mut rows: Vec<Row> = vec![];
    for j in jobs {
        match rows.iter_mut().find(|r| (&r.name, r.state, r.local) == (&j.name, j.state, j.local)) {
            Some(r) => {
                r.count += 1;
                r.cpu += j.cpu;
                r.mem += j.mem;
                (r.start, r.pid) = (r.start, r.pid).min((j.start, j.pid));
            }
            None => rows.push(j),
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse((r.cpu * 80.0) as u64 + (r.mem >> 20)));
    let hidden = rows.iter().skip(limit).map(|r| r.count).sum();
    rows.truncate(limit);
    rows.sort_by_key(|r| (r.state, r.start, r.pid));
    (rows, hidden)
}

#[derive(Clone)]
struct View {
    vitals: policy::Vitals,
    cpu: f32,
    used: f32,
    cores: Vec<u32>,
    past: Vec<u32>,
    cap: u32,
    ram: u64,
    guard: &'static str,
    strict: bool,
    apps: Vec<App>,
    rows: Vec<Row>,
    /// Smaller jobs that are not listed.
    hidden: usize,
}

pub fn heat(level: u64) -> &'static str {
    ["normal", "warm", "hot", "v. hot", "max"][level.min(4) as usize]
}

/// `space`: how many lines fit. A short terminal gets a smaller header.
fn draw(v: &View, frame: usize, space: usize) -> Vec<Cells> {
    let now = policy::assess(v.vitals, 0, policy::PAUSE_BELOW);
    let color = hue(now.health);
    let small = space < 18 + v.apps.len().max(1) + v.rows.len().max(1);
    let mut out: Vec<Line> = vec![];

    let (agents, busy) = v.apps.iter().fold((0, 0), |(a, b), app| (a + app.agents, b + app.busy));
    let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let waiting = v.rows.iter().filter(|r| r.state == State::Waiting).map(|r| r.count).sum::<usize>();
    let running = v.rows.iter().filter(|r| r.state != State::Waiting).map(|r| r.count).sum::<usize>() + v.hidden;
    let mut facts = format!("{}, {busy} working", count(agents, "agent"));
    if small {
        out.push(Line::default().say(2, "ahenobarbus", BRIGHT).say(22, now.why, ink(color, 0.9)));
    } else {
        out.push(Line::default());
        let mut logo = bars::logo(frame).into_iter();
        let mut row = |text: &str, i: Ink| Line::default().at(2, logo.next().expect("three lines")).say(49, text, i);
        out.push(row(now.why, ink(color, 0.95)));
        out.push(row(&facts, SOFT));
        facts = count(running, "job");
        if waiting > 0 {
            facts += &format!(", {waiting} waiting");
        }
        out.push(row(&facts, SOFT));
        out.push(Line::default());
    }

    let over = v.cpu.round() as u32 > v.cap;
    let cap = format!("{}cap {}%", if over { "over " } else { "" }, v.cap);
    out.push(
        Line::default()
            .say(2, "cpu", DIM)
            .until(18 + CHART, &cap, if over { ink(Hue::Red, 0.9) } else { DIM })
            .say(42, "memory", DIM)
            .until(58 + CHART, &format!("of {}", size(v.ram)), DIM),
    );
    let full = match v.vitals.free_pct {
        f if f <= policy::PAUSE_BELOW => Hue::Red,
        f if f < policy::PAUSE_BELOW + 10 => Hue::Amber,
        _ => Hue::White,
    };
    let past = if v.past.is_empty() { vec![v.cpu as u32; PAST] } else { v.past.clone() };
    let left = bars::number(v.cpu, if over { Hue::Red } else { Hue::White }).into_iter().zip(bars::history(&past, v.cap));
    let right = bars::number(v.used, full).into_iter().zip(bars::water(v.used, full, frame));
    for ((a, chart), (b, tank)) in left.zip(right) {
        out.push(Line::default().at(2, a).at(18, chart).at(42, b).at(58, tank));
    }
    if !small {
        out.push(Line::default());
    }
    let cores = v.cores.iter().filter(|c| **c >= 50).count();
    let swap = v.vitals.swap_used as f32 * 100.0 / v.ram.max(1) as f32;
    out.push(
        Line::default()
            .say(2, "cores", DIM)
            .at(9, bars::cores(&v.cores))
            .until(18 + CHART, &format!("{cores}/{}", v.cores.len()), SOFT)
            .say(42, "swap", DIM)
            .at(49, bars::fade(swap, 20))
            .until(58 + CHART, &size(v.vitals.swap_used), SOFT),
    );
    let hot = [SOFT, ink(Hue::Amber, 0.85), ink(Hue::Red, 0.95), ink(Hue::Red, 1.0), ink(Hue::Red, 1.0)];
    out.push(Line::default().say(2, "heat", DIM).at(9, bars::fuse(v.vitals.thermal, 60, frame)).until(
        58 + CHART,
        heat(v.vitals.thermal),
        hot[v.vitals.thermal.min(4) as usize],
    ));

    // Agents and jobs share their columns, so they can be compared.
    let row = |name: &str, i: Ink, cells: Cells, cpu: f32| {
        Line::default().say(2, clean(name, LABEL).trim_end(), i).at(22, cells).until(55, &format!("{cpu:.0}%"), SOFT)
    };
    out.push(Line::default());
    for a in &v.apps {
        let i = if a.busy > 0 { BRIGHT } else { SOFT };
        let line = row(&a.name, i, bars::agents(a.agents, a.busy, frame), a.cpu).until(64, &size(a.mem), DIM);
        out.push(line.say(67, &count(a.agents, "agent"), i));
    }
    if v.apps.is_empty() {
        out.push(Line::default().say(2, "no agents are running", DIM));
    }
    out.push(Line::default());
    for r in &v.rows {
        // Same train for every job. Slowed ones move slower, held ones stand still.
        let pace = match r.state {
            State::Working => frame,
            State::Slowed => frame / 4,
            State::Paused | State::Waiting => 0,
        };
        let mut cells = bars::train(r.cpu, pace);
        let dim = match r.state {
            State::Working | State::Slowed => 1.0,
            State::Paused => 0.45,
            State::Waiting => 0.5 + (frame as f32 * 0.2417).sin() * 0.25,
        };
        cells.iter_mut().for_each(|c| c.ink.light *= dim);
        let name = match r.count {
            1 => r.name.clone(),
            n => format!("{} ×{n}", clean(&r.name, LABEL - 4).trim_end()),
        };
        let mut line = row(&name, if r.state == State::Working { BRIGHT } else { SOFT }, cells, r.cpu);
        if r.state != State::Waiting {
            line = line.until(64, &size(r.mem), DIM);
        }
        let (state, i) = r.state();
        line = line.say(67, state, i);
        if r.local {
            line = line.say(75, "yours", DIM);
        }
        out.push(line.dimmed(r.light));
    }
    if v.rows.is_empty() {
        out.push(Line::default().say(2, "no heavy jobs", DIM));
    }
    let mut foot = format!("guard {}{}", v.guard, if v.strict { ", strict" } else { "" });
    if v.hidden > 0 {
        foot = format!("and {} smaller  ·  {foot}", v.hidden);
    }
    if !small {
        out.push(Line::default());
    }
    out.push(Line::default().say(2, &foot, DIM));
    out.into_iter().map(|l| l.0).collect()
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
fn look(gap: Duration, services: &HashSet<i32>, limit: usize) -> View {
    let (uid, me) = (unsafe { libc::getuid() }, std::process::id() as i32);
    let allowed = guard::allowed_apps();
    let may = |p: &mac::Proc| agents::app_name(&mac::path(p.id.pid)).is_some_and(|a| allowed.iter().any(|n| n == a));
    let find = |t: &jobs::Table| {
        let mut all = jobs::find(t, None, services, me, uid, &mac::args, &crate::is_queued);
        all.extend(jobs::locals(t, &may, me, uid, &mac::args, &crate::is_queued));
        all
    };
    let table = agents::processes();
    let old_agents = agents::find(&table).iter().map(|a| (a.id, a.cpu_ns)).collect();
    let (before, ticks, cores, start) = (find(&table), mac::cpu_ticks(), mac::core_ticks(), Instant::now());
    thread::sleep(gap);
    let cores: Vec<u32> = cores.iter().zip(mac::core_ticks()).map(|(a, b)| mac::share(*a, b)).collect();
    let table = agents::processes();
    let (cpu, nanos) = (mac::cpu_percent(ticks, mac::cpu_ticks()), start.elapsed().as_nanos().max(1) as u64);
    let whole = nanos * cores.len().max(1) as u64;
    let mut found: Vec<Row> = find(&table)
        .into_iter()
        .map(|w| {
            let old = before.iter().find(|b| b.id == w.id).map_or(w.cpu_ns, |b| b.cpu_ns);
            let state = match table.get(&w.id.pid) {
                Some(p) if p.stopped => State::Paused,
                Some(p) if p.slowed => State::Slowed,
                _ => State::Working,
            };
            let cpu = w.cpu_ns.saturating_sub(old) as f32 * 100.0 / whole as f32;
            Row {
                name: w.name,
                pid: w.id.pid,
                start: w.id.start,
                count: 1,
                cpu: cpu.min(100.0),
                mem: w.mem,
                state,
                local: w.local,
                light: 1.0,
            }
        })
        .collect();
    found.retain(|r| r.cpu >= 1.0 || r.mem >> 20 >= 20 || r.state != State::Working);
    found.extend(balance::waiting().into_iter().map(|(id, name)| Row {
        name,
        pid: id.pid,
        start: id.start,
        count: 1,
        cpu: 0.0,
        mem: 0,
        state: State::Waiting,
        local: false,
        light: 1.0,
    }));
    let (rows, hidden) = group(found, limit);
    let mut apps = agents::apps(&old_agents, &agents::find(&table), nanos);
    apps.iter_mut().for_each(|a| a.cpu = (a.cpu / cores.len().max(1) as f32).min(100.0));
    let vitals = mac::vitals();
    View {
        vitals,
        cpu: cpu as f32,
        used: (100 - vitals.free_pct.clamp(0, 100)) as f32,
        cores,
        past: vec![],
        cap: settings().0,
        ram: mac::ram(),
        guard: guard_mode(),
        strict: crate::mode::strict(),
        apps,
        rows,
        hidden,
    }
}

pub fn status() {
    let view = look(Duration::from_millis(400), &crate::agent_services(), 8);
    let p = Paint::auto();
    let end = if p.0 { "\x1b[0m" } else { "" };
    draw(&view, 0, usize::MAX).iter().for_each(|l| println!("{}{end}", p.line(l)));
}

static QUIT: AtomicBool = AtomicBool::new(false);
extern "C" fn quit(_: i32) {
    QUIT.store(true, Ordering::Relaxed);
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
            count: 1,
            cpu: cpu as f32,
            mem: mb << 20,
            state,
            local: false,
            light: 1.0,
        })
    };
    let (rows, hidden) = group(jobs.into_iter().filter_map(row).collect(), 8);
    let cpu = (rows.iter().map(|r| r.cpu).sum::<f32>() as i32 + 6 + s as i32 % 4).min(100);
    View {
        vitals: policy::Vitals { level: 1, free_pct: 100 - used, swap_used: (used as u64) << 24, thermal },
        cpu: cpu as f32,
        used: used as f32,
        cores: (0..8).map(|i| if i * 100 < cpu * 8 { 90 } else { 5 }).collect(),
        past: vec![],
        cap: CPU_CAP,
        ram: 8 << 30,
        guard: "on (demo data)",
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
        hidden,
    }
}

pub fn top(pretend: bool) -> io::Result<()> {
    if !io::stdout().is_terminal() {
        return Err(io::Error::other("top needs a terminal. Try: aheno status"));
    }
    for s in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        unsafe { libc::signal(s, quit as extern "C" fn(i32) as libc::sighandler_t) };
    }
    let (send, views) = mpsc::channel();
    // Reading takes a while, so it happens apart from the drawing.
    thread::spawn(move || {
        for second in (0..).take_while(|_| pretend) {
            if send.send(demo(second)).is_err() {
                return;
            }
            thread::sleep(Duration::from_secs(1));
        }
        let (mut services, mut at, mut gap) = (crate::agent_services(), Instant::now(), 250);
        while send.send(look(Duration::from_millis(gap), &services, 12)).is_ok() {
            gap = 950;
            if at.elapsed() > Duration::from_secs(20) {
                (services, at) = (crate::agent_services(), Instant::now());
            }
        }
    });
    let p = Paint::auto();
    let mut out = io::stdout();
    // Use a separate screen, so your scrollback is untouched afterwards. No wrapping.
    write!(out, "\x1b[?1049h\x1b[?25l\x1b[?7l\x1b[2J")?;
    let mut shown: Option<View> = None;
    let mut target: Option<View> = None;
    let mut past = vec![];
    let mut frame = 0;
    let result = loop {
        if QUIT.load(Ordering::Relaxed) {
            break Ok(());
        }
        for v in views.try_iter() {
            past.push(v.cpu as u32);
            past.drain(..past.len().saturating_sub(PAST));
            target = Some(v);
        }
        if let Some(t) = &target {
            let view = glide(shown.as_ref(), t, &past);
            let space = rows();
            let mut lines = draw(&view, frame, space.saturating_sub(1));
            lines.push(Line::default().say(2, "ctrl-c to close", ink(Hue::White, 0.25)).0);
            lines.truncate(space);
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
    let _ = write!(out, "\x1b[0m\x1b[?7h\x1b[?25h\x1b[?1049l");
    let _ = out.flush();
    result
}

/// Moves the bars part of the way to the newest reading, so they glide.
fn glide(from: Option<&View>, to: &View, past: &[u32]) -> View {
    let ease = |a: f32, b: f32| if (b - a).abs() < 0.5 { b } else { a + (b - a) * 0.3 };
    let mut v = to.clone();
    v.past = past.to_vec();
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
        for a in &mut v.apps {
            if let Some(o) = old.apps.iter().find(|o| o.name == a.name) {
                a.cpu = ease(o.cpu, a.cpu);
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

fn rows() -> usize {
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    let ok = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) } == 0;
    if ok && size.ws_row > 0 {
        size.ws_row as usize
    } else {
        24
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, pid: i32, state: State) -> Row {
        Row { name: name.into(), pid, start: pid as u64, count: 1, cpu: 22.0, mem: 1200 << 20, state, local: false, light: 1.0 }
    }
    fn app(name: &str, agents: usize, busy: usize) -> App {
        App { name: name.into(), agents, busy, mem: 600 << 20, cpu: 12.0 }
    }
    fn view() -> View {
        View {
            vitals: policy::Vitals { level: 1, free_pct: 51, swap_used: 4 << 30, thermal: 2 },
            cpu: 91.0,
            used: 49.0,
            cores: vec![90, 90, 10, 90, 90, 90, 90, 10],
            past: vec![40, 91],
            cap: 75,
            ram: 8 << 30,
            guard: "on",
            strict: true,
            apps: vec![app("Claude app", 3, 1), app("Codex app", 2, 2)],
            rows: vec![
                Row { local: true, ..row("a-really-long-script-name-that-never-ends.py", 99999, State::Slowed) },
                row("make", 5, State::Waiting),
            ],
            hidden: 2,
        }
    }
    fn plain(v: &View, space: usize) -> Vec<String> {
        draw(v, 0, space).iter().map(|l| Paint(false).line(l)).collect()
    }

    #[test]
    fn plain_output_has_no_codes_and_fits_80_columns() {
        let lines = plain(&view(), 99);
        assert!(lines.iter().all(|l| l.chars().count() <= 80 && !l.contains('\x1b')));
        let text = lines.join("\n");
        let parts = [
            "the Mac is overheating",
            "5 agents, 3 working",
            "3 jobs, 1 waiting",
            "over cap 75%",
            "6/8",
            "hot",
            "Claude app",
            "3 agents",
            "Codex app",
            "2 agents",
            "22%",
            "1.2 GB",
            "slowed  yours",
            "waiting",
            "and 2 smaller",
            "guard on, strict",
            "…",
        ];
        for part in parts {
            assert!(text.contains(part), "missing {part}:\n{text}");
        }
    }
    #[test]
    fn a_short_terminal_keeps_the_jobs() {
        let v = view();
        let lines = plain(&v, 20);
        assert!(lines.len() <= 20 && lines.iter().any(|l| l.contains("waiting")), "{}", lines.join("\n"));
        assert!(lines[0].contains("ahenobarbus") && lines[0].contains("overheating"));
    }
    #[test]
    fn every_coloured_line_fills_the_same_width() {
        for l in draw(&view(), 7, 99) {
            let text = Paint(true).line(&l);
            let shown: String =
                text.split('\x1b').enumerate().map(|(i, s)| if i == 0 { s } else { &s[s.find('m').unwrap() + 1..] }).collect();
            assert_eq!(shown.chars().count(), WIDTH);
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
        let jobs = vec![row("b", 5, Paused), row("a", 9, Working), row("b", 4, Paused), row("b", 7, Working)];
        let (rows, hidden) = group(jobs.clone(), 8);
        let seen: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.pid, r.count, r.state)).collect();
        assert_eq!(seen, [("b", 7, 1, Working), ("a", 9, 1, Working), ("b", 4, 2, Paused)]);
        assert_eq!((rows[2].mem >> 20, hidden), (2400, 0));
        assert_eq!(group(jobs, 1).1, 2, "hidden jobs are counted");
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
