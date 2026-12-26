//! `aheno hook`: agents run this before every shell command. A heavy command
//! waits here until there is room, and then starts unchanged.
use crate::{
    agents, guard, jobs,
    lists::{self, List},
    mac::{self, now},
    mode,
    policy::{self, Cause, Health, Room},
    queue, sizes,
};
use std::{
    collections::{HashMap, HashSet},
    env, fs, io,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

/// Commands that keep a Mac busy, with the subcommands that do so. None: all of them.
const HEAVY: &[(&str, Option<&[&str]>)] = &[
    ("cargo", Some(&["build", "b", "test", "t", "check", "c", "clippy", "bench", "doc", "nextest", "install", "run", "r"])),
    ("go", Some(&["build", "test", "vet", "run"])),
    ("swift", Some(&["build", "test"])),
    ("next", Some(&["build"])),
    ("vite", Some(&["build"])),
    ("cmake", Some(&["--build"])),
    ("npm", Some(&["test", "t"])),
    ("pnpm", Some(&["test", "t", "build", "lint"])),
    ("yarn", Some(&["test", "build", "lint"])),
    ("bun", Some(&["test", "build"])),
    ("make", None),
    ("ninja", None),
    ("xcodebuild", None),
    ("gradle", None),
    ("gradlew", None),
    ("mvn", None),
    ("rustc", None),
    ("pytest", None),
    ("tox", None),
    ("jest", None),
    ("vitest", None),
    ("tsc", None),
    ("webpack", None),
    ("rollup", None),
    ("turbo", None),
    ("mocha", None),
    ("eslint", None),
    ("playwright", None),
    ("cypress", None),
    ("bazel", Some(&["build", "test"])),
    ("deno", Some(&["test", "check", "bench", "compile"])),
    ("pre-commit", Some(&["run"])),
    ("just", Some(HEAVY_SCRIPTS)),
    ("task", Some(HEAVY_SCRIPTS)),
    ("dotnet", Some(&["build", "test", "publish"])),
    ("flutter", Some(&["build", "test"])),
    ("mypy", None),
    ("pyright", None),
    ("ruff", Some(&["check"])),
    ("ctest", None),
    ("sbt", None),
    ("rspec", None),
    ("rake", Some(HEAVY_SCRIPTS)),
    ("phpunit", None),
    ("mix", Some(&["test", "compile"])),
    ("zig", Some(&["build", "test"])),
    ("nix", Some(&["build"])),
    ("nx", Some(&["build", "test", "lint", "run-many", "affected"])),
    ("golangci-lint", Some(&["run"])),
    ("hatch", Some(&["test", "build"])),
    ("ffmpeg", None),
];
/// Words in script names that mean work: `npm run test:unit`, `python train.py`.
const HEAVY_SCRIPTS: &[&str] = &["test", "build", "lint", "typecheck", "type-check", "train", "bench", "render"];
/// Commands that only start another one.
const THROUGH: &[&str] = &[
    "time",
    "nice",
    "env",
    "npx",
    "bunx",
    "uvx",
    "exec",
    "command",
    "caffeinate",
    "sudo",
    "timeout",
    "gtimeout",
    "if",
    "then",
    "else",
    "elif",
    "while",
    "until",
    "do",
    "!",
    "{",
];
/// Options that are followed by a value, as in `pnpm --filter web test`.
fn with_value(program: &str) -> &'static [&'static str] {
    match program {
        "npm" => &["--prefix", "--workspace", "-w"],
        "pnpm" => &["--filter", "-F", "--dir", "-C"],
        "yarn" => &["--cwd"],
        "bun" => &["--filter", "--cwd"],
        "lerna" => &["--scope"],
        "docker" | "docker-compose" => &["--file", "-f", "--project-name", "-p", "--context"],
        _ => &[],
    }
}
/// What `make` and others do quickly.
const QUICK: &[&str] = &["help", "clean"];

/// Splits a shell line into commands and words. Quoted text stays one word, so
/// `git commit -m "cargo test"` is not mistaken for a test run.
fn commands(line: &str) -> Vec<Vec<String>> {
    let (mut all, mut words, mut word, mut open) = (vec![], vec![], String::new(), false);
    let mut quote = None;
    let mut chars = line.chars().peekable();
    let mut texts: Vec<(String, bool)> = vec![];
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some('"') | None, '\\') => word.extend(chars.next()),
            (Some(_), _) => word.push(c),
            (None, '\'' | '"') => (quote, open) = (Some(c), true),
            (None, '#') if !open && word.is_empty() => while chars.next_if(|c| *c != '\n').is_some() {},
            // `python3 - <<'EOF'`: what follows is a text for that program.
            (None, '<') if chars.next_if_eq(&'<').is_some() => {
                if chars.next_if_eq(&'<').is_none() {
                    while chars.next_if(|c| " \t-".contains(*c)).is_some() {}
                    let mut end = String::new();
                    while let Some(c) = chars.next_if(|c| !c.is_whitespace() && !";&|()<>".contains(*c)) {
                        end.extend(Some(c).filter(|c| !"'\"\\".contains(*c)));
                    }
                    let shell = words.iter().any(|w: &String| jobs::SHELLS.contains(&w.rsplit('/').next().unwrap_or(w)));
                    texts.push((end, shell));
                }
            }
            (None, _) if c.is_whitespace() || ";&|()".contains(c) => {
                if open || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                    open = false;
                }
                if ![' ', '\t'].contains(&c) && !words.is_empty() {
                    all.push(std::mem::take(&mut words));
                }
                for (end, shell) in if c == '\n' { std::mem::take(&mut texts) } else { vec![] } {
                    let rest: String = chars.clone().collect();
                    let mut size = 0;
                    let last = rest.split_inclusive('\n').find(|l| {
                        size += l.chars().count();
                        l.trim() == end
                    });
                    // Without an end it was something else, such as `$((1 << 4))`.
                    if last.is_some() && !shell {
                        chars.nth(size - 1);
                    }
                }
            }
            _ => word.push(c),
        }
    }
    if open || !word.is_empty() {
        words.push(word);
    }
    all.push(words);
    all
}

/// Where the heavy part of a command runs: agents like to write `cd app && cargo test`.
fn folder(line: &str, start: PathBuf) -> PathBuf {
    let all = commands(line);
    let at = after_cd(&all, start);
    match all.iter().find(|c| heavy_words(c).is_some()) {
        Some(words) => project(words, at),
        None => at,
    }
}

/// `make -C app`, `cargo test --manifest-path app/Cargo.toml`: the folder it works on.
pub fn project(words: &[String], at: PathBuf) -> PathBuf {
    let value = |flag: &str| {
        let i = words.iter().position(|w| w == flag || w.strip_prefix(flag).is_some_and(|r| r.starts_with('=')))?;
        words[i].split_once('=').map(|(_, v)| v).or(words.get(i + 1).map(String::as_str))
    };
    let to = ["-C", "--prefix", "--directory", "--cwd"].iter().find_map(|f| value(f)).map(PathBuf::from);
    let to = to.or_else(|| Some(PathBuf::from(value("--manifest-path")?).parent()?.to_path_buf()));
    // `make -C app` has moved there already once it runs.
    to.and_then(|to| at.join(to).canonicalize().ok()).filter(|p| p.is_dir()).unwrap_or(at)
}

fn after_cd(all: &[Vec<String>], start: PathBuf) -> PathBuf {
    let before = all.iter().take_while(|c| heavy_words(c).is_none());
    let at = before.filter(|c| c.len() == 2 && ["cd", "pushd"].contains(&c[0].as_str())).fold(start, |at, c| at.join(&c[1]));
    at.canonicalize().unwrap_or(at)
}

/// A short name for the heavy part of a command, or None if it is light.
pub fn heavy(line: &str) -> Option<String> {
    commands(line).iter().find_map(|c| heavy_words(c))
}

/// `./build.sh`, `scripts/run-tests.sh`: only the name counts, we do not read it.
fn script(word: &str) -> Option<String> {
    let name = word.rsplit('/').next()?;
    let stem =
        [".sh", ".bash", ".zsh"].iter().find_map(|end| name.strip_suffix(end)).or(word.starts_with("./").then_some(name))?;
    let work = |part: &str| HEAVY_SCRIPTS.contains(&part) || part == "tests";
    stem.split(['_', '-', '.']).any(work).then(|| name.to_string())
}

pub fn heavy_words(words: &[String]) -> Option<String> {
    let first = words.first()?;
    let rest = &words[1..];
    let lower = first.rsplit('/').next().unwrap_or(first).to_lowercase();
    let program = [".js", ".mjs", ".cjs"].iter().find_map(|end| lower.strip_suffix(end)).unwrap_or(&lower);
    let assigns =
        |w: &str| w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_alphanumeric() || c == '_'));
    if assigns(first) {
        return heavy_words(rest);
    }
    if program == "eval" {
        return heavy(&rest.join(" "));
    }
    // `cargo clippy` runs as `cargo-clippy clippy`.
    if let Some(sub) = program.strip_prefix("cargo-") {
        return heavy_words(&["cargo".into(), sub.into()]);
    }
    if jobs::SHELLS.contains(&program) {
        // `zsh -lc "cargo test"`
        let short = |w: &&String| w.starts_with('-') && !w.starts_with("--");
        if let Some(at) = rest.iter().position(|w| short(&w) && w.contains('c')) {
            return heavy(rest.get(at + 1)?);
        }
        return script(rest.iter().find(|w| !w.starts_with('-'))?);
    }
    if THROUGH.contains(&program) {
        let skip = rest.iter().take_while(|w| w.starts_with('-') || w.starts_with(|c: char| c.is_ascii_digit())).count();
        return heavy_words(&rest[skip..]);
    }
    if rest.iter().any(|w| ["--help", "--version", "-version", "-V", "--watch", "--watchAll"].contains(&w.as_str())) {
        return None; // Quick, or never finishes.
    }
    if let Some(name) = script(first) {
        return Some(name);
    }
    let options = with_value(program);
    let mut value = false;
    let left = rest.iter().filter(|w| {
        let skip = std::mem::replace(&mut value, options.contains(&w.as_str()));
        !(skip || value)
    });
    let left = left.cloned().collect::<Vec<_>>();
    // `pnpm -r test`
    let flags = if options.is_empty() { 0 } else { left.iter().take_while(|w| w.starts_with('-')).count() };
    let rest = &left[flags..];
    let named = |script: &str| script.split(['/', ':', '_', '-', '.']).any(|part| HEAVY_SCRIPTS.contains(&part));
    match program {
        "aheno" if rest.first().is_some_and(|w| w == "run") => {
            let skip = rest[1..].iter().take_while(|w| w.starts_with('-') || w.parse::<u64>().is_ok()).count();
            return heavy_words(&rest[1 + skip..]);
        }
        // `rspec` runs as `ruby /somewhere/bin/rspec`.
        "node" | "ruby" => return heavy_words(rest),
        "php" => {
            let test = rest.iter().any(|w| w == "test") && rest.first().is_some_and(|w| w == "artisan");
            return if test { Some("artisan test".into()) } else { heavy_words(rest) };
        }
        "bundle" if rest.first().is_some_and(|w| w == "exec") => return heavy_words(&rest[1..]),
        "yarn" if rest.first().is_some_and(|w| w == "workspace") => {
            return heavy_words(&[&["yarn".to_string()], rest.get(2..)?].concat());
        }
        "docker" | "docker-compose" => {
            let words: Vec<&str> = rest.iter().map(String::as_str).filter(|w| *w != "compose").collect();
            let first = words.iter().find(|w| !w.starts_with('-'))?;
            let builds = ["build", "buildx"].contains(first) || (*first == "up" && words.contains(&"--build"));
            return builds.then(|| "docker build".into());
        }
        "uv" | "poetry" if rest.first().is_some_and(|w| w == "run") => return heavy_words(&rest[1..]),
        "npm" | "pnpm" | "yarn" | "bun" | "lerna" if rest.first().is_some_and(|w| w == "run") => {
            return rest.get(1).filter(|s| named(s) && !s.contains("watch")).map(|s| format!("{program} {s}"));
        }
        p if p.starts_with("python") => {
            if let Some(at) = rest.iter().position(|w| w == "-m") {
                return heavy_words(&rest[at + 1..]);
            }
            // Installed tools run as `python /somewhere/bin/pytest`.
            if rest.first().is_some_and(|w| w.contains('/') && !w.ends_with(".py")) {
                return heavy_words(rest);
            }
            return crate::jobs::script_at(rest)
                .map(|i| &rest[i])
                .filter(|s| s.ends_with(".py") && named(s))
                .map(|s| s.rsplit('/').next().unwrap_or(s).to_string());
        }
        _ => {}
    }
    if lists::has(List::Heavy, program) {
        return Some(program.into());
    }
    let (_, subs) = HEAVY.iter().find(|(name, _)| *name == program)?;
    match subs {
        None => {
            let mut what = rest.iter().filter(|w| !w.starts_with('-')).peekable();
            let quick = what.peek().is_some() && what.all(|w| QUICK.contains(&w.as_str()));
            (!quick).then(|| program.into())
        }
        Some(subs) => {
            let sub = rest.iter().find(|w| subs.contains(&w.as_str()) || (!w.starts_with('-') && !w.starts_with('+')))?;
            subs.contains(&sub.as_str()).then(|| format!("{program} {sub}"))
        }
    }
}

/// A heavy command an agent is running right now.
struct Running {
    agent: i32,
    shell: mac::Id,
    name: String,
    cpu_ns: u64,
    stopped: bool,
    /// Memory that it usually needs and has not taken yet.
    coming: u64,
}

struct Scene {
    running: Vec<Running>,
    /// `aheno run` jobs that nobody above counted already, and when they started.
    queued: Vec<(String, u64)>,
    agent: Option<i32>,
    /// We are inside a heavy job, so waiting for it would never end.
    inside: bool,
}

/// Agents keep shells around that built something once, and now only wait for the next change.
fn only_waits(shell: &mac::Proc, tree: &[&mac::Proc], now: u64) -> bool {
    let age = now.saturating_sub(shell.id.start);
    let cpu = tree.iter().map(|p| p.cpu_ns / 1000).sum::<u64>();
    // A shell can also do the work itself.
    age > 10_000_000 && cpu < age / 20 && tree.iter().all(|p| p.name == "sleep" || jobs::SHELLS.contains(&p.name.as_str()))
}

/// Only in its first two minutes. After that it probably needs less than last time.
fn coming(shell: mac::Id, mem: u64) -> u64 {
    if now().saturating_sub(shell.start) > 120_000_000 {
        return 0;
    }
    let args = mac::args(shell.pid);
    let usual = heavy_words(&args).and_then(|n| sizes::expect(&n, &project(&args, mac::folder(shell.pid)?))).unwrap_or(0);
    usual.saturating_sub(mem)
}

fn scene() -> Scene {
    let table = mac::processes();
    let kids = jobs::children(&table);
    let testing = env::var_os("AHENO_TEST_AGENTS").is_some();
    // One that only rests for a few seconds still has its turn.
    let resting = crate::handover::slowed();
    let paused =
        |tree: &[i32]| tree.iter().filter_map(|k| table.get(k)).any(|k| k.stopped) && !tree.iter().any(|k| resting.contains(k));
    let mut running = vec![];
    let mut counted = HashSet::new();
    for a in table.values().filter(|p| jobs::is_agent(p) && agents::in_scope(p)) {
        let mut visit: Vec<i32> = kids.get(&a.id.pid).cloned().unwrap_or_default();
        while let Some(pid) = visit.pop() {
            let Some(p) = table.get(&pid).filter(|p| !jobs::is_agent(p)) else { continue };
            // Often a shell, but `zsh -c make` turns into `make` itself.
            if let Some(name) = heavy_words(&mac::args(pid)) {
                let all = jobs::tree(pid, &kids);
                let parts = || all.iter().filter_map(|k| table.get(k));
                if only_waits(p, &parts().collect::<Vec<_>>(), now()) {
                    continue;
                }
                let (cpu_ns, stopped) = (parts().map(|k| k.cpu_ns).sum(), paused(&all));
                let mem = parts().map(|k| k.mem).sum();
                let coming = coming(p.id, mem);
                running.push(Running { agent: a.id.pid, shell: p.id, name, cpu_ns, stopped, coming });
                counted.extend(all);
            } else {
                visit.extend(kids.get(&pid).into_iter().flatten());
            }
        }
    }
    let started = |p: &&mac::Proc| !testing && !counted.contains(&p.id.pid) && crate::is_queued(p);
    let queued = table.values().filter(started).filter_map(|p| {
        // Without a child it is still waiting itself.
        let job = kids.get(&p.id.pid)?.iter().filter_map(|k| table.get(k)).min_by_key(|k| k.id.start)?;
        (!paused(&jobs::tree(job.id.pid, &kids))).then(|| (job.name.clone(), job.id.start))
    });
    let queued = queued.collect();
    let me = std::process::id() as i32;
    let mut up = table.get(&me);
    let mut agent = None;
    for _ in 0..64 {
        let Some(p) = up else { break };
        if jobs::is_agent(p) {
            agent = Some(p.id.pid);
            break;
        }
        up = table.get(&p.ppid);
    }
    Scene { running, queued, agent, inside: counted.contains(&me) }
}

/// What a running job really does, measured over a few seconds.
struct Meter {
    at: Instant,
    cpu_ns: u64,
    /// Cores in use, once known.
    cores: Option<f32>,
    quiet_since: Option<Instant>,
}

impl Meter {
    fn new(cpu_ns: u64) -> Self {
        Self { at: Instant::now(), cpu_ns, cores: None, quiet_since: None }
    }
    fn read(&mut self, cpu_ns: u64) {
        let nanos = self.at.elapsed().as_nanos() as f32;
        if nanos >= 2e9 {
            let cores = cpu_ns.saturating_sub(self.cpu_ns) as f32 / nanos;
            self.quiet_since = if cores < 0.05 { self.quiet_since.or(Some(self.at)) } else { None };
            (self.at, self.cpu_ns, self.cores) = (Instant::now(), cpu_ns, Some(cores));
        }
    }
    fn weight(&self, spare: bool) -> f32 {
        weight(self.cores, spare, self.quiet_since.map_or(0, |t| t.elapsed().as_secs()))
    }
}

/// How much of a heavy job this is. A command that once ran a build may now only
/// be waiting for something, and a one-core script leaves room for others. That
/// only counts on a calm Mac with CPU to spare: on a full one, every job gets little.
fn weight(cores: Option<f32>, spare: bool, quiet_secs: u64) -> f32 {
    match cores {
        _ if quiet_secs >= 5 => 0.0,
        Some(c) if spare && c < 1.5 => 0.5,
        _ => 1.0,
    }
}

/// Something that ran for ten minutes will not be done soon, so waiting for it is no use.
/// The guard slows or pauses it when the Mac needs that.
fn endless(start: u64, now: u64) -> bool {
    now.saturating_sub(start) >= LONG * 1_000_000
}

/// How many heavy jobs may run together. A calm Mac takes more than a strained one.
fn limit(health: Health, slots: usize, cores: usize) -> usize {
    if health == Health::Calm {
        slots.max(cores / 4)
    } else {
        slots
    }
}

/// Seconds a command counts with when we do not know it yet, and the most that count.
const USUAL: u64 = 30;
const LONG: u64 = 600;
/// Milliseconds it takes to see how busy the CPU is.
const FIRST: u64 = 200;
/// Time between two commands that waited too long.
const APART: Duration = Duration::from_secs(10);
/// After this much longer, a command starts no matter what.
const GIVE_UP: Duration = Duration::from_secs(60);

/// Commands we let through within `age`.
fn granted(age: Duration) -> Vec<(u64, i32)> {
    let text = fs::read_to_string(crate::home().join("granted")).unwrap_or_default();
    let parse = |l: &str| l.split_once(' ').and_then(|(t, a)| Some((t.parse().ok()?, a.parse().ok()?)));
    text.lines().filter_map(parse).filter(|(t, _): &(u64, i32)| now().saturating_sub(*t) < age.as_micros() as u64).collect()
}

/// Of those, how many have not shown up yet.
fn starting(granted: &[(u64, i32)], running: &[Running]) -> usize {
    let agents: HashSet<i32> = granted.iter().map(|g| g.1).collect();
    let missing = |a: &i32| {
        let mine: Vec<u64> = granted.iter().filter(|g| g.1 == *a).map(|g| g.0).collect();
        let first = mine.iter().min().copied().unwrap_or(0);
        mine.len().saturating_sub(running.iter().filter(|r| r.agent == *a && r.shell.start >= first).count())
    };
    agents.iter().map(missing).sum()
}

/// What the command that starts right now will need. It is not running yet.
fn reserved(granted: &[(u64, i32)], running: &[Running]) -> u64 {
    if starting(granted, running) == 0 {
        return 0;
    }
    fs::read_to_string(crate::home().join("reserved")).ok().and_then(|t| t.trim().parse().ok()).unwrap_or(0)
}

fn note(pid: u32) -> PathBuf {
    crate::home().join("waiting").join(pid.to_string())
}

/// Commands that are waiting for room: what they are, and who waits.
pub struct Waiting {
    pub id: mac::Id,
    pub name: String,
    /// Seconds it usually runs.
    takes: u64,
}

pub fn waiting() -> Vec<Waiting> {
    let Ok(dir) = fs::read_dir(crate::home().join("waiting")) else { return vec![] };
    dir.flatten()
        .filter_map(|f| {
            let pid = f.file_name().to_str()?.parse::<i32>().ok()?;
            let id = mac::id_of(pid).filter(|_| mac::args(pid).get(1).is_some_and(|a| a == "hook"));
            if id.is_none() {
                let _ = fs::remove_file(f.path()); // It was stopped while waiting.
            }
            let text = fs::read_to_string(f.path()).ok()?;
            let (name, takes) = text.split_once('\n').unwrap_or((&text, ""));
            Some(Waiting { id: id?, name: name.into(), takes: takes.parse().unwrap_or(USUAL) })
        })
        .collect()
}

enum Turn {
    /// May start, and why it had to wait.
    Go(Option<String>),
    /// Only in strict mode: there was no room for a long time.
    No(String),
}

/// Waits until the command may start.
fn wait(name: &str, needs: Option<u64>, takes: u64, slots: usize, max: Duration) -> io::Result<Turn> {
    let turn = wait_in_line(name, needs, takes, slots, max);
    let _ = fs::remove_file(note(std::process::id()));
    turn
}

fn wait_in_line(name: &str, needs: Option<u64>, takes: u64, slots: usize, max: Duration) -> io::Result<Turn> {
    let strict = mode::strict();
    let since = Instant::now();
    let first = scene();
    let mine = mac::id_of(std::process::id() as i32);
    // First come, first served, but short ones may overtake: it counts when a command came
    // plus how long it takes. A long one still gets its turn, however many short ones come.
    let place = |id: mac::Id, takes: u64| (id.start + takes.min(LONG + 1) * 1_000_000, id.pid);
    // One that waits for much memory lets all others pass that fit, until its time is up.
    let takes_now = std::cell::Cell::new(takes);
    let tell = |n: u64| {
        takes_now.set(n);
        fs::write(note(std::process::id()), format!("{name}\n{n}"))
    };
    let my_turn = || !waiting().iter().any(|w| mine.is_some_and(|me| place(w.id, w.takes) < place(me, takes_now.get())));
    if first.inside {
        return Ok(Turn::Go(None));
    }
    let cores = thread::available_parallelism().map_or(4, |n| n.get());
    let mut why = None;
    let mut hold = |reason: String| -> io::Result<()> {
        if why.is_none() {
            why = Some(reason);
            fs::create_dir_all(crate::home().join("waiting"))?;
            tell(takes_now.get())?;
            mac::remember();
        }
        // Every look goes through all processes, so look less often once it takes longer.
        thread::sleep(Duration::from_millis(if since.elapsed() < Duration::from_secs(5) { 400 } else { 1000 }));
        Ok(())
    };
    let ram = mac::ram();
    let mut line = None;
    let mut meters: HashMap<mac::Id, Meter> = HashMap::new();
    let (mut ticks, mut ticks_at, mut spare, mut measured) = (mac::cpu_ticks(), Instant::now(), false, false);
    loop {
        let late = since.elapsed() >= max + GIVE_UP;
        if takes_now.get() != takes && since.elapsed() >= max {
            tell(takes)?;
        }
        if line.is_some() && !my_turn() {
            line = None; // One that may go first came.
        }
        if line.is_none() && !late {
            line = if my_turn() { queue::try_lock("line")? } else { None };
            if line.is_none() {
                if strict && since.elapsed() >= max {
                    return Ok(Turn::No("other heavy commands were ahead".into()));
                }
                hold("other heavy commands were ahead".into())?;
                continue;
            }
        }
        // The first look only needs to be long enough to be right.
        if ticks_at.elapsed() >= Duration::from_millis(if measured { 1000 } else { FIRST }) {
            measured = true;
            let new = mac::cpu_ticks();
            spare = mac::cpu_percent(ticks, new) < 70;
            (ticks, ticks_at) = (new, Instant::now());
        }
        let s = scene();
        let vitals = mac::vitals();
        let state = policy::assess(vitals, 0, policy::PAUSE_BELOW);
        let roomy = spare && !strict && state.health == Health::Calm;
        let queued: Vec<&str> =
            s.queued.iter().filter(|(_, start)| strict || !endless(*start, now())).map(|(name, _)| name.as_str()).collect();
        // These may not be running yet.
        let fresh = granted(Duration::from_secs(3));
        let mut busy = (queued.len() + starting(&fresh, &s.running)) as f32;
        let ahead = |r: &&Running| !r.stopped && (strict || !endless(r.shell.start, now()));
        for r in s.running.iter().filter(ahead) {
            let m = meters.entry(r.shell).or_insert_with(|| Meter::new(r.cpu_ns));
            m.read(r.cpu_ns);
            // Strict or strained means one at a time, however light it looks.
            busy += m.weight(roomy);
        }
        if strict {
            let why = if busy > 0.0 { Some("another heavy job was running") } else { mode::no_room().map(|s| s.why) };
            let Some(why) = why else { break };
            if since.elapsed() >= max {
                return Ok(Turn::No(why.into()));
            }
            hold(why.into())?;
            continue;
        }
        let full = state.health == Health::Danger && state.cause == Cause::Memory;
        let coming = s.running.iter().map(|r| r.coming).sum::<u64>() + reserved(&fresh, &s.running);
        // Known from earlier runs. Only worth waiting for if another job may free some.
        let free = ram / 100 * vitals.free_pct.max(0) as u64;
        let short = busy > 0.0
            && needs.is_some_and(|n| Room::of(n, free.saturating_sub(coming), ram, policy::PAUSE_BELOW) == Room::Short);
        // With nothing to wait for, low memory only delays a command for a minute.
        let blocked = short ||
            // On a full CPU another job adds heat, but no speed.
            busy >= limit(if spare { state.health } else { Health::Strained }, slots, cores) as f32 || (full && (busy > 0.0 || since.elapsed().as_secs() < 60));
        // Commands that waited too long still start one after another.
        let just_now = !granted(APART).is_empty();
        if blocked && !full && !measured {
            thread::sleep(Duration::from_millis(FIRST));
            continue;
        }
        if !blocked || (since.elapsed() >= max && !just_now) || since.elapsed() >= max + GIVE_UP {
            break;
        }
        hold(match needs {
            _ if full => "memory was almost out".into(),
            Some(n) if short => format!("it usually needs {:.1} GB of memory, and that was not free", n as f64 / 1e9),
            _ => {
                let mut names: Vec<&str> = s.running.iter().filter(ahead).map(|r| r.name.as_str()).chain(queued).collect();
                names.sort();
                names.dedup();
                names.truncate(3);
                let names = if names.is_empty() { String::new() } else { format!(" ({})", names.join(", ")) };
                format!("other heavy jobs were already running{names}")
            }
        })?;
        if short && takes_now.get() == takes && since.elapsed() < max {
            tell(LONG.max(takes) + 1)?;
        }
    }
    if let Some(agent) = first.agent {
        let mut recent = granted(APART);
        recent.push((now(), agent));
        let text: String = recent.iter().map(|(t, a)| format!("{t} {a}\n")).collect();
        fs::write(crate::home().join("reserved"), needs.unwrap_or(0).to_string())?;
        fs::write(crate::home().join("granted"), text)?;
    }
    Ok(Turn::Go(why))
}

fn deny(why: &str) {
    let out = serde_json::json!({ "hookSpecificOutput": {
        "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": why } });
    println!("{out}");
}

/// One more agent on a Mac that is out of memory makes everything worse, so
/// after a short wait the answer is no, with a reason the agent can act on.
fn new_agent() {
    let patience = Duration::from_secs(if env::var_os("AHENO_TEST_VITALS").is_some() { 1 } else { 20 });
    let since = Instant::now();
    while let Some(state) = mode::no_room() {
        if since.elapsed() >= patience {
            guard::log(&format!("refused one more agent: {}", state.why));
            let full = if state.cause == Cause::Memory && state.health == Health::Danger {
                "This Mac is almost out of memory".into()
            } else {
                format!("This Mac is in strict mode and has no room now ({})", state.why)
            };
            return deny(&format!("{full}, so aheno did not start another agent. Continue with the agents you have, or do this step yourself, and try again in a few minutes."));
        }
        thread::sleep(Duration::from_millis(500));
    }
}

/// Whatever goes wrong here, the command still runs.
pub fn hook(slots: usize, max: Duration) {
    let Ok(input) = serde_json::from_reader::<_, serde_json::Value>(io::stdin().lock()) else { return };
    if ["Agent", "Task", "spawn_agent"].iter().any(|t| input["tool_name"] == *t) {
        return new_agent();
    }
    let line = input["tool_input"]["command"].as_str().unwrap_or_default();
    let Some(name) = heavy(line) else { return };
    if input["tool_name"] != "Bash" || env::var_os("AHENO_JOB").is_some() {
        return;
    }
    let since = Instant::now();
    let start = input["cwd"].as_str().map(PathBuf::from).or_else(|| env::current_dir().ok()).unwrap_or_default();
    let folder = folder(line, start);
    let takes = sizes::takes(&name, &folder).unwrap_or(USUAL);
    let turn = wait(&name, sizes::expect(&name, &folder), takes, slots, max);
    let seconds = since.elapsed().as_secs().max(1);
    let why = match turn {
        Ok(Turn::Go(Some(why))) => why,
        Ok(Turn::No(why)) => {
            guard::log(&format!("did not start {name} after {seconds} s: {why}"));
            return deny(&format!("aheno did not start `{name}`: this Mac is in strict mode and had no room for {seconds} s, because {why}. Nothing is broken. Do something light, and try the same command again in a few minutes."));
        }
        _ => return,
    };
    guard::log(&format!("{name} waited {seconds} s, {why}"));
    let text =
        format!("aheno held `{name}` back for {seconds} s because {why}. This is normal, and the command itself is unchanged.");
    let out = serde_json::json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "additionalContext": text } });
    println!("{out}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_that_only_waits_is_no_build() {
        let any = mac::processes().into_values().next().unwrap();
        let program =
            |start, name: &str, cpu_ns| mac::Proc { id: mac::Id { pid: 3, start }, name: name.into(), cpu_ns, ..any.clone() };
        let waits = |start, name: &str, cpu_ns| {
            let (shell, child) = (program(start, "zsh", 0), program(start, name, cpu_ns));
            only_waits(&shell, &[&shell, &child], 60_000_000)
        };
        assert!(waits(1, "sleep", 9_000_000));
        assert!(!waits(1, "cargo", 0));
        assert!(!waits(1, "sh", 50_000_000_000), "it does the work itself");
        assert!(!waits(55_000_000, "sleep", 0), "its build is about to start");
    }
    #[test]
    fn nobody_waits_for_a_job_that_runs_for_hours() {
        let minute = 60_000_000;
        assert!(!endless(minute, 10 * minute) && endless(minute, 11 * minute));
        assert!(!endless(5, 0), "a clock that jumps back");
    }
    #[test]
    fn a_text_for_another_program_is_no_command() {
        for line in [
            "python3 - <<'E'\nmake\nE",
            "cat > a.sh <<EOF\ncargo test\nEOF\nls",
            "cat <<A <<B\nmake\nA\nmake\nB",
            "ls # make\n# don't make",
            "git commit -m 'x; make'",
        ] {
            assert_eq!(heavy(line), None, "{line}");
        }
        for line in [
            "cat > a <<EOF\nit's\nEOF\nmake",
            "python3 - <<E && make\nx\nE",
            "bash <<'E'\nmake\nE",
            "# don't wait\nmake",
            "echo $((1 << 4))\nmake",
            "cat <<< x\nmake",
            "cat<<E\n\u{e9}\nE\nmake",
        ] {
            assert_eq!(heavy(line).as_deref(), Some("make"), "{line}");
        }
        assert_eq!(heavy("echo a#b; cargo test").as_deref(), Some("cargo test"));
    }
    #[test]
    fn recognizes_loops_languages_and_scripts() {
        for (line, name) in [
            ("for i in 1 2; do make; done", "make"),
            ("if true; then cargo test; fi", "cargo test"),
            ("while ! make; do sleep 1; done", "make"),
            ("bundle exec rspec spec/a", "rspec"),
            ("ruby /x/bin/rspec", "rspec"),
            ("php artisan test", "artisan test"),
            ("vendor/bin/phpunit", "phpunit"),
            ("mix test", "mix test"),
            ("go run .", "go run"),
            ("lerna run test", "lerna test"),
            ("docker compose -f a.yml build web", "docker build"),
            ("docker compose up -d --build", "docker build"),
            ("docker buildx build .", "docker build"),
            ("pnpm --filter web test", "pnpm test"),
            ("pnpm -r --filter web run build", "pnpm build"),
            ("yarn workspace web build", "yarn build"),
            ("npm --prefix app test", "npm test"),
            ("./build.sh --fast", "build.sh"),
            ("bash -e scripts/run-tests.sh", "run-tests.sh"),
            ("sh -c 'make'", "make"),
            ("python3 render.py 4", "render.py"),
            ("python3 -u -W ignore src/render.py", "render.py"),
            ("pnpm -w test", "pnpm test"),
            ("make clean all", "make"),
            ("ffmpeg -i a.mov b.mp4", "ffmpeg"),
        ] {
            assert_eq!(heavy(line).as_deref(), Some(name), "{line}");
        }
        for line in [
            "make help",
            "ffmpeg -version",
            "rake db:migrate",
            "make clean",
            "docker compose up",
            "docker ps",
            "pnpm --filter test add x",
            "./start.sh",
            "bash deploy.sh",
            "/bin/test -f x",
            "test -f build.sh",
            "cat build.sh",
            "echo then make",
            "for t in build test; do echo $t; done",
        ] {
            assert_eq!(heavy(line), None, "{line}");
        }
    }
    #[test]
    fn knows_where_a_command_runs() {
        let at = |line: &str| folder(line, PathBuf::from("/no/such")).display().to_string();
        assert_eq!(at("cargo test"), "/no/such");
        assert_eq!(at("cd app && cargo test"), "/no/such/app");
        assert_eq!(at("cd /x; cd 'y z'; make && cd other"), "/x/y z");
        let dir = env::temp_dir().canonicalize().unwrap();
        let here = |line: &str| folder(line, "/".into()) == dir;
        let name = dir.display();
        assert!(here(&format!("make -j 4 -C {name}")) && here(&format!("npm --prefix={name} test")));
        assert!(here(&format!("cargo test --manifest-path {name}/Cargo.toml")) && here(&format!("pushd {name} && make")));
        assert!(!here("make -C /no/such") && !here("make -C"));
        assert_eq!(heavy("python3 /opt/bin/pytest -q").as_deref(), Some("pytest"));
        assert_eq!(heavy("python3 /opt/thing"), None);
        assert_eq!(heavy("/x/cargo-clippy clippy --locked").as_deref(), Some("cargo clippy"));
        assert_eq!(heavy("cargo-fmt fmt"), None);
    }
    #[test]
    fn heavy_commands_are_recognized() {
        for (line, name) in [
            ("cargo test --workspace", "cargo test"),
            ("cargo +nightly --locked build", "cargo build"),
            ("cd app && RUST_LOG=debug cargo clippy 2>&1 | tail -5", "cargo clippy"),
            ("npm test", "npm test"),
            ("npm run test:unit", "npm test:unit"),
            ("npx -y vitest run", "vitest"),
            ("./node_modules/.bin/tsc -p .", "tsc"),
            ("uv run pytest -q", "pytest"),
            ("python3 -m pytest", "pytest"),
            ("python scripts/train_model.py --epochs 3", "train_model.py"),
            ("aheno run --slots 2 make -j8", "make"),
            ("time ./gradlew assemble", "gradlew"),
            ("timeout 60 go test ./...", "go test"),
            ("echo start\ncargo build", "cargo build"),
            ("node /x/node_modules/vitest/vitest.mjs run", "vitest"),
            ("/Library/Python.app/Contents/MacOS/Python -m pytest", "pytest"),
        ] {
            assert_eq!(heavy(line).as_deref(), Some(name), "{line}");
        }
        // How Claude Code and Codex really start a command.
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let claude =
            ["/bin/zsh", "-c", "source /tmp/snap.sh 2>/dev/null || true && eval 'cargo test' < /dev/null && pwd -P >| /tmp/x"];
        assert_eq!(heavy_words(&words(&claude)).as_deref(), Some("cargo test"));
        assert_eq!(heavy_words(&words(&["zsh", "-lc", "npm run build"])).as_deref(), Some("npm build"));
    }
    #[test]
    fn light_commands_never_wait() {
        for line in [
            "",
            "ls -la",
            "git commit -m \"run cargo test && make\"",
            "grep -rn 'cargo test' .",
            "cat Makefile",
            "cargo --version",
            "cargo fmt",
            "npm run dev",
            "npm install",
            "next dev",
            "vitest --watch",
            "python server.py",
            "node server.js",
            "node my-mcp/build/index.js",
            "echo cargo test",
            "aheno check",
            "bash setup.sh",
            "unfinished 'quote",
        ] {
            assert_eq!(heavy(line), None, "{line}");
        }
    }
    #[test]
    fn a_job_weighs_what_it_uses() {
        assert_eq!(weight(None, true, 0), 1.0, "unknown yet, so be careful");
        assert_eq!(weight(Some(6.0), true, 0), 1.0);
        assert_eq!(weight(Some(1.0), true, 0), 0.5, "one core leaves room");
        assert_eq!(weight(Some(1.0), false, 0), 1.0, "not on a full Mac");
        assert_eq!((weight(Some(0.0), true, 3), weight(Some(0.0), false, 5)), (0.5, 0.0));
    }
    #[test]
    fn a_calm_mac_takes_more_jobs() {
        assert_eq!(limit(Health::Calm, 1, 8), 2);
        assert_eq!(limit(Health::Strained, 1, 8), 1);
        assert_eq!(limit(Health::Calm, 4, 8), 4);
    }
    #[test]
    fn a_command_let_through_counts_before_it_is_running() {
        let run = |agent, start| Running {
            agent,
            name: String::new(),
            shell: mac::Id { pid: 9, start },
            cpu_ns: 0,
            stopped: false,
            coming: 0,
        };
        assert_eq!(starting(&[(100, 1), (110, 1), (100, 2)], &[]), 3);
        assert_eq!(starting(&[(100, 1), (110, 1), (100, 2)], &[run(1, 120), run(2, 50)]), 2);
        assert_eq!(starting(&[(100, 1)], &[run(1, 120)]), 0);
    }
}
