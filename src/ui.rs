//! What people see: `aheno status` once, or `aheno top` live.
use crate::{
    bars::{self, Cells, Ink, WIDTH},
    jobs, mac,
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
/// Enough to look alive, and cheap enough not to add heat.
const FRAME: Duration = Duration::from_millis(120);

/// Styles that disappear when output is not a terminal, or NO_COLOR is set.
#[derive(Clone, Copy)]
pub struct Paint(bool);

impl Paint {
    pub fn auto() -> Self {
        Self(io::stdout().is_terminal() && env::var_os("NO_COLOR").is_none())
    }
    fn code(self, code: &str, text: &str) -> String {
        if self.0 {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.into()
        }
    }
    pub fn bold(self, t: &str) -> String {
        self.code("1", t)
    }
    pub fn dim(self, t: &str) -> String {
        self.code("2", t)
    }
    pub fn health(self, h: Health, t: &str) -> String {
        self.code(
            match h {
                Health::Calm => "32",
                Health::Strained => "33",
                Health::Danger => "31",
            },
            t,
        )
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

fn paint(p: Paint, cells: &Cells) -> String {
    let run = |part: &[(char, Ink)]| {
        let text: String = part.iter().map(|c| c.0).collect();
        match part[0].1 {
            Ink::On => text,
            Ink::Off => p.dim(&text),
            Ink::Alarm => p.health(Health::Danger, &text),
        }
    };
    cells.chunk_by(|a, b| a.1 == b.1).map(run).collect()
}

#[derive(Clone)]
struct Row {
    name: String,
    pid: i32,
    /// 100 is one full core, as in Activity Monitor.
    cpu: f32,
    mem: u64,
    note: &'static str,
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
    agents: usize,
    agent_mem: u64,
    rows: Vec<Row>,
    /// Paused jobs that are not listed.
    hidden: usize,
}

fn draw(v: &View, frame: usize, p: Paint) -> String {
    let now = policy::assess(v.vitals, 0, policy::PAUSE_BELOW);
    let line = |label: &str, cells: Cells, value: String, note: String| {
        format!("  {}  {} {value:>6}  {note}", p.dim(&clean(label, LABEL)), paint(p, &cells)).trim_end().to_string()
    };
    let heat = ["normal", "warm", "hot", "v. hot", "max"][v.vitals.thermal.min(4) as usize];
    let busy = v.cores.iter().filter(|c| **c >= 50).count();
    let swap = v.vitals.swap_used as f32 * 100.0 / v.ram.max(1) as f32;
    let cap = format!("cap {}%", v.cap);
    let mut lines = vec![
        String::new(),
        format!("  {}  {}", p.bold(&clean("ahenobarbus", LABEL)), p.health(now.health, now.why)),
        String::new(),
        line(
            "cpu",
            bars::smooth(v.cpu, v.cap),
            format!("{:.0}%", v.cpu),
            if v.cpu.round() as u32 > v.cap { p.health(Health::Danger, &format!("over {cap}")) } else { p.dim(&cap) },
        ),
        line("cores", bars::lights(&v.cores), format!("{busy}/{}", v.cores.len()), p.dim("busy")),
        line("memory", bars::water(v.used, frame), format!("{:.0}%", v.used), p.dim(&format!("of {}", size(v.ram)))),
        line("swap", bars::fade(swap, frame), size(v.vitals.swap_used), String::new()),
        line("heat", bars::fuse(v.vitals.thermal, frame), heat.into(), String::new()),
    ];
    if !v.past.is_empty() {
        lines.insert(4, line("", bars::history(&v.past, v.cap), String::new(), p.dim("last 26 seconds")));
    }
    lines.push(String::new());
    for r in &v.rows {
        // Motion means something: slowed jobs crawl, and paused ones stand still.
        let pace = match r.note {
            "paused" => 0,
            "slowed" => frame / 4,
            _ => frame,
        };
        let mut cells = bars::JOBS[r.pid as usize % bars::JOBS.len()](r.cpu, pace);
        if r.note == "paused" {
            cells.iter_mut().for_each(|c| c.1 = Ink::Off);
        }
        let mut note = p.dim(&format!("{:>7}  {:<5}", size(r.mem), r.pid));
        if !r.note.is_empty() {
            note += &format!("  {}", p.health(Health::Strained, r.note));
        }
        lines.push(line(&r.name, cells, format!("{:.0}%", r.cpu), note));
    }
    if v.hidden > 0 {
        lines.push(format!("  {}", p.dim(&format!("{:LABEL$}  and {} more paused", "", v.hidden))));
    }
    if !v.rows.is_empty() {
        lines.push(String::new());
    }
    let agents = match v.agents {
        0 => "no agents running".into(),
        n => format!("{n} agent{} using {}", if n == 1 { "" } else { "s" }, size(v.agent_mem)),
    };
    lines.push(format!(
        "  {}",
        p.dim(&format!("guard {}  ·  {agents}{}", v.guard, if v.rows.is_empty() { "  ·  no jobs" } else { "" }))
    ));
    lines.push(String::new());
    lines.join("\n")
}

fn guard_mode() -> &'static str {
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
    let uid = unsafe { libc::getuid() };
    let find = |t: &jobs::Table| jobs::find(t, None, services, std::process::id() as i32, uid, &mac::args, &crate::is_queued);
    let (before, ticks, cores, start) = (find(&mac::processes()), mac::cpu_ticks(), mac::core_ticks(), Instant::now());
    thread::sleep(gap);
    let cores = cores.iter().zip(mac::core_ticks()).map(|(a, b)| mac::share(*a, b)).collect();
    let table = mac::processes();
    let (cpu, nanos) = (mac::cpu_percent(ticks, mac::cpu_ticks()), start.elapsed().as_nanos().max(1) as u64);
    let mut rows: Vec<Row> = find(&table)
        .into_iter()
        .map(|w| {
            let old = before.iter().find(|b| b.id == w.id).map_or(w.cpu_ns, |b| b.cpu_ns);
            let note = match table.get(&w.id.pid) {
                Some(p) if p.stopped => "paused",
                Some(p) if p.slowed => "slowed",
                _ => "",
            };
            Row { name: w.name, pid: w.id.pid, cpu: (w.cpu_ns.saturating_sub(old) * 100 / nanos) as f32, mem: w.mem, note }
        })
        .collect();
    // Heaviest first: a full core counts about as much as 1 GB.
    rows.sort_by_key(|r| std::cmp::Reverse(r.cpu as u64 * 10 + (r.mem >> 20)));
    rows.retain(|r| r.cpu >= 1.0 || r.mem >> 20 >= 20 || !r.note.is_empty());
    // A few paused jobs are news, a long list of them is noise.
    let (mut seen, mut hidden) = (0, 0);
    rows.retain(|r| {
        let paused = r.note == "paused";
        seen += paused as usize;
        let hide = paused && seen > 3;
        hidden += hide as usize;
        !hide
    });
    rows.truncate(limit);
    let kids = jobs::children(&table);
    let agents: Vec<_> = table.values().filter(|p| jobs::is_agent(p)).collect();
    let all: HashSet<i32> = agents.iter().flat_map(|p| jobs::tree(p.id.pid, &kids)).collect();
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
        agents: agents.len(),
        agent_mem: all.iter().filter_map(|p| table.get(p)).map(|p| p.mem).sum(),
        rows,
        hidden,
    }
}

pub fn status() {
    let view = look(Duration::from_millis(400), &crate::agent_services(), 8);
    println!("{}", draw(&view, 0, Paint::auto()));
}

static QUIT: AtomicBool = AtomicBool::new(false);
extern "C" fn quit(_: i32) {
    QUIT.store(true, Ordering::Relaxed);
}

/// A made-up busy half minute, to see what everything looks like.
fn demo(second: usize) -> View {
    let s = second % 26;
    let cpu = [9, 12, 31, 38, 57, 63, 88, 97, 100, 100, 99, 92, 81, 70, 66, 61, 58, 55, 52, 60, 63, 66, 48, 30, 18, 10][s];
    let used = [41, 42, 45, 49, 54, 59, 64, 69, 74, 79, 83, 86, 87, 84, 81, 78, 75, 72, 70, 71, 72, 70, 62, 54, 47, 42][s];
    let thermal = [0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 2, 2, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0][s];
    let job = |name: &str,
               pid,
               mb: u64,
               cpu: usize,
               run: std::ops::Range<usize>,
               slow: std::ops::Range<usize>,
               pause: std::ops::Range<usize>| {
        let note = if pause.contains(&s) {
            "paused"
        } else if slow.contains(&s) {
            "slowed"
        } else {
            ""
        };
        let cpu = match note {
            "paused" => 0,
            "slowed" => cpu / 4,
            _ => cpu + (s * 7 + pid as usize) % 9,
        };
        run.contains(&s).then(|| Row { name: name.into(), pid, cpu: cpu as f32, mem: mb << 20, note })
    };
    let rows: Vec<Row> = [
        job("cargo test", 4122, 610, 84, 1..24, 0..0, 0..0),
        job("train.py", 4189, 940, 78, 3..23, 9..19, 0..0),
        job("pytest", 4202, 420, 71, 5..23, 8..18, 0..0),
        job("vitest", 4215, 380, 66, 6..22, 7..18, 11..17),
    ]
    .into_iter()
    .flatten()
    .collect();
    View {
        vitals: policy::Vitals { level: 1, free_pct: 100 - used, swap_used: (used as u64) << 24, thermal },
        cpu: cpu as f32,
        used: used as f32,
        cores: (0..8).map(|i| if i * 100 < cpu * 8 { 90 } else { 5 }).collect(),
        past: vec![],
        cap: CPU_CAP,
        ram: 8 << 30,
        guard: "on (demo, nothing here is real)",
        agents: 4,
        agent_mem: rows.iter().map(|r| r.mem).sum::<u64>() + (700 << 20),
        rows,
        hidden: 0,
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
            past.drain(..past.len().saturating_sub(WIDTH));
            target = Some(v);
        }
        if let Some(t) = &target {
            let view = glide(shown.as_ref(), t, &past);
            let text = draw(&view, frame, p) + &format!("\n  {}", p.dim("ctrl-c to close"));
            // Clear the rest of each line instead of the screen, so nothing flickers.
            let body = text.lines().take(rows()).collect::<Vec<_>>().join("\x1b[K\r\n");
            if let Err(e) = write!(out, "\x1b[H{body}\x1b[K\x1b[J").and_then(|_| out.flush()) {
                break Err(e);
            }
            shown = Some(view);
            frame += 1;
        }
        thread::sleep(FRAME);
    };
    let _ = write!(out, "\x1b[?7h\x1b[?25h\x1b[?1049l");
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
            if let Some(o) = old.rows.iter().find(|o| o.pid == r.pid) {
                r.cpu = ease(o.cpu, r.cpu);
            }
        }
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
            agents: 1,
            agent_mem: 600 << 20,
            rows: vec![Row {
                name: "a-really-long-script-name-that-never-ends.py".into(),
                pid: 99999,
                cpu: 180.0,
                mem: 83 << 20,
                note: "slowed",
            }],
            hidden: 2,
        }
    }

    #[test]
    fn plain_output_has_no_codes_and_fits_80_columns() {
        let text = draw(&view(), 0, Paint(false));
        assert!(!text.contains('\x1b'));
        assert!(text.lines().all(|l| l.chars().count() <= 80), "{text}");
        for part in ["over cap 75%", "6/8", "49%", "hot", "1 agent using 600 MB", "180%", "slowed", "…"] {
            assert!(text.contains(part), "missing {part}:\n{text}");
        }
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
            let held = v.rows.iter().any(|r| !r.note.is_empty());
            assert!(now.health != Health::Danger || held, "second {s}");
            assert!(v.rows.first().is_none_or(|oldest| oldest.note.is_empty()));
        }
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
