#[cfg(not(target_os = "macos"))]
compile_error!("ahenobarbus only supports macOS for now.");

mod agents;
mod alert;
mod balance;
mod bars;
mod check;
mod connect;
mod guard;
mod jobs;
mod keeper;
mod login;
mod mac;
mod mode;
mod policy;
mod queue;
mod setup;
mod ui;

use std::{
    collections::HashSet,
    env,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const HELP: &str = "
  ahenobarbus keeps your Mac responsive while many AI agents run.

  LOOK
    aheno                    how your Mac is doing, live. q closes it
    aheno status             the same, printed once
    aheno demo               the live view with made-up data
    aheno log                what the guard did, and why
    aheno leftovers          forgotten processes, and services your agents installed

  PROTECT
    aheno install            turn protection on, now and after every login
    aheno setup              the same step by step, and connect your agents
    aheno uninstall          turn it off, and undo the setup
    aheno guard              run the guard in this window, only watching
    aheno mode [safe|strict] safe eases jobs before the Mac struggles, strict long before
    aheno apps               which apps may be paused as a last resort

  FOR AGENTS AND SCRIPTS
    aheno check [--json]     is there room for heavy work? go, careful or wait
    aheno run <command>      run a heavy command when it is its turn
    aheno hook               used by Claude Code and Codex, added by setup
    aheno help agents        how an agent should use this

  FIX
    aheno resume             emergency: undo everything the guard did
    aheno notify             send a test notification

  `aheno help options` lists every setting.

";

const OPTIONS: &str = "
  aheno install
    --watch                  only watch and write a log, never act
    --cpu-cap <percent>      note in the log when CPU stays above this (default: 75)
    --max-agents <n>         more working at once is too many (default: 1 per 2 GB of memory)
    --agents-only            never hold back your own builds and scripts
    --no-notify              no notifications, not even before a crash

  aheno guard
    --enforce                really slow or pause heavy agent jobs, then undo it
    --cpu-cap, --max-agents, --agents-only, --no-notify   as above
    --pause-below <percent>  pause when less memory than this is free (default: 15)
    --min-mb <n>             a job this big counts as heavy (default: 200)
    --min-cpu <percent>      so does one using this much of a core (default: 50)
    --max-pause <seconds>    longest a job is held back at once (default: 90)
    --only <pid>             watch only what this process started

  aheno run
    --slots <n>              heavy jobs allowed at once (default: 1 per 8 GB of memory)
    --max-wait <seconds>     longest wait for memory to recover (default: 60)

";

pub fn home() -> PathBuf {
    env::var_os("AHENO_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(".aheno"))
}

pub fn is_queued(p: &mac::Proc) -> bool {
    p.name == "aheno" && mac::args(p.id.pid).get(1).is_some_and(|a| a == "run")
}

pub fn agent_services() -> HashSet<i32> {
    mac::services().into_iter().filter(|(_, label)| jobs::is_agent_service(label)).map(|(pid, _)| pid).collect()
}

fn fail(msg: &str) -> ! {
    eprintln!("aheno: {msg}");
    std::process::exit(2)
}

/// Takes `--name <number>` options from the front; returns what is left.
fn options<'a>(mut a: &'a [String], known: &[&str], set: &mut dyn FnMut(&str, u64)) -> &'a [String] {
    while let Some(flag) = a.first().filter(|f| f.starts_with("--") && *f != "--") {
        if ["--enforce", "--watch", "--no-notify", "--json", "--agents-only"].contains(&flag.as_str())
            && known.contains(&flag.as_str())
        {
            set(flag, 1);
            a = &a[1..];
            continue;
        }
        if !known.contains(&flag.as_str()) {
            fail(&format!("unknown option {flag}"));
        }
        let Some(n) = a.get(1).and_then(|v| v.parse().ok()) else { fail(&format!("{flag} needs a number")) };
        set(flag, n);
        a = &a[2..];
    }
    a.strip_prefix(&["--".to_string()][..]).unwrap_or(a)
}

/// `aheno apps`, `aheno apps allow Firefox`, `aheno apps forbid Firefox`
fn apps(rest: &[String]) {
    let mut allowed = guard::allowed_apps();
    let sizes = guard::app_sizes(&mac::processes());
    match rest {
        [] => {
            println!("\n  Apps by memory. None is ever paused unless you allow it.\n");
            for (app, mem) in sizes.iter().filter(|(app, mem)| *mem >> 20 >= 100 || allowed.contains(app)).take(12) {
                let note = if allowed.contains(app) { "may be paused" } else { "" };
                println!("  {:>6} MB  {app:<28} {note}", mem >> 20);
            }
            return println!("\n  aheno apps allow <name>     let it be paused when memory runs out\n  aheno apps forbid <name>    take that back\n");
        }
        [verb, name @ ..] if !name.is_empty() && (verb == "allow" || verb == "forbid") => {
            let name = name.join(" ");
            // Pausing these would hide the desktop, or the agents and their windows.
            const NEVER: &[&str] =
                &["Finder", "Dock", "loginwindow", "SystemUIServer", "Terminal", "iTerm", "Claude", "ChatGPT", "Codex"];
            if verb == "forbid" {
                allowed.retain(|a| !a.eq_ignore_ascii_case(&name));
            } else if let Err(e) = setup::need_person("apps allow") {
                fail(&e.to_string());
            } else if NEVER.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
                fail(&format!("{name} is never paused, because you need it to fix things"));
            } else {
                let Some((app, _)) = sizes.iter().find(|(a, _)| a.eq_ignore_ascii_case(&name)) else {
                    fail(&format!("{name} is not running. Open it first, then try again"))
                };
                if !allowed.contains(app) {
                    allowed.push(app.clone());
                }
            }
            let text: String = allowed.iter().map(|a| format!("{a}\n")).collect();
            if let Err(e) = std::fs::create_dir_all(home()).and_then(|_| std::fs::write(home().join("apps"), text)) {
                fail(&e.to_string());
            }
        }
        _ => fail("try: aheno apps, aheno apps allow <name>, or aheno apps forbid <name>"),
    }
    println!(
        "{}",
        if allowed.is_empty() { "No app may be paused.".into() } else { format!("May be paused: {}", allowed.join(", ")) }
    );
}

fn leftovers() {
    let table = mac::processes();
    let uid = unsafe { libc::getuid() };
    let services = mac::services();
    let user_home = env::var("HOME").unwrap_or_default();
    // Something you or an agent built or ran, rather than an installed app.
    let homemade = |pid: i32| {
        let mut path = mac::path(pid);
        if path.is_empty() {
            // The program was rebuilt or deleted while this old copy kept running.
            path = mac::args(pid).into_iter().next().unwrap_or_default();
            if path.contains('/') && !path.starts_with('/') {
                return true;
            }
        }
        path.starts_with(&user_home) && !path.starts_with(&format!("{user_home}/Library/")) && !path.contains(".app/")
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_micros() as u64;
    let kids = jobs::children(&table);
    let row = |p: &mac::Proc, name: &str| {
        let mem: u64 = jobs::tree(p.id.pid, &kids).iter().filter_map(|k| table.get(k)).map(|k| k.mem).sum();
        let hours = now.saturating_sub(p.id.start) / 3_600_000_000;
        let age = if hours >= 48 { format!("{} days", hours / 24) } else { format!("{hours} h") };
        println!("  {:>8}  {:>5} MB  {name} (pid {})", age, mem >> 20, p.id.pid);
    };
    let mut mine: Vec<_> = table.values().filter(|p| p.ppid == 1 && p.uid == uid).collect();
    mine.sort_by_key(|p| p.id.start);

    let installed: Vec<_> =
        mine.iter().filter_map(|p| services.get(&p.id.pid).filter(|l| jobs::is_agent_service(l)).map(|l| (p, l))).collect();
    let lost: Vec<_> = mine
        .iter()
        .filter(|p| !services.contains_key(&p.id.pid) && now.saturating_sub(p.id.start) >= 3_600_000_000)
        .filter(|p| jobs::is_agent(p) || jobs::is_dev_tool(p) || homemade(p.id.pid))
        .collect();
    if installed.is_empty() && lost.is_empty() {
        return println!("Nothing left over.");
    }
    if !lost.is_empty() {
        println!("Lost the program that started them. Check before closing any.\n");
        lost.iter().for_each(|p| row(p, &p.name));
    }
    if !installed.is_empty() {
        println!(
            "{}Background services an agent installed. They can restart by themselves.\n",
            if lost.is_empty() { "" } else { "\n" }
        );
        installed.iter().for_each(|(p, label)| row(p, label));
    }
}

fn main() {
    let a: Vec<String> = env::args().skip(1).collect();
    let rest = a.get(1..).unwrap_or(&[]);
    match a.first().map(String::as_str) {
        // Scripts and agents get one answer, not a screen that never ends.
        None if !ui::can_be_live() => ui::status(),
        Some("status") => ui::status(),
        view @ (None | Some("top" | "demo")) => {
            if let Err(e) = ui::top(view == Some("demo")) {
                fail(&e.to_string());
            }
        }
        Some("notify") => alert::test(),
        Some("leftovers") => leftovers(),
        Some("apps") => apps(rest),
        Some("mode") => {
            let strict = match rest {
                [] => mode::strict(),
                [m] if m == "safe" || m == "strict" => {
                    if let Err(e) = setup::need_person(&format!("mode {m}")).and_then(|_| mode::set(m == "strict")) {
                        fail(&e.to_string());
                    }
                    m == "strict"
                }
                _ => fail("try: aheno mode safe, or aheno mode strict"),
            };
            println!("{}", setup::explain(strict));
            if ui::guard_mode() != "on" {
                println!("Protection itself is off. Turn it on with: aheno setup");
            }
        }
        Some("log") => {
            let text = std::fs::read_to_string(home().join("history.log")).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            if lines.is_empty() {
                println!("Nothing has happened yet.");
            }
            lines[lines.len().saturating_sub(30)..].iter().for_each(|l| println!("{l}"));
        }
        Some("check") => {
            let mut json = false;
            options(rest, &["--json"], &mut |_, _| json = true);
            std::process::exit(check::run(json));
        }
        Some("setup") => {
            if let Err(e) = setup::run() {
                fail(&e.to_string());
            }
        }
        Some("install") => {
            if let Err(e) = setup::need_person("install") {
                fail(&e.to_string());
            }
            let (mut enforce, mut flags) = (true, vec![]);
            options(rest, &["--watch", "--no-notify", "--cpu-cap", "--max-agents", "--agents-only"], &mut |k, n| match k {
                "--watch" => enforce = false,
                "--no-notify" | "--agents-only" => flags.push(k.to_string()),
                "--max-agents" => flags.extend([k.to_string(), n.max(1).to_string()]),
                _ => flags.extend(["--cpu-cap".to_string(), n.clamp(1, 100).to_string()]),
            });
            if enforce {
                flags.push("--enforce".into());
            }
            match login::install(&flags) {
                Ok(()) if enforce => println!("ahenobarbus is on, and will start at login."),
                Ok(()) => println!("ahenobarbus is watching, and will start at login. It writes a log, but does not act."),
                Err(e) => fail(&e.to_string()),
            }
        }
        Some("uninstall") => match setup::forget().and_then(|notes| login::uninstall().map(|on| on || notes > 0)) {
            Ok(true) => println!("ahenobarbus is off, and will no longer start at login."),
            Ok(false) => println!("It was not installed."),
            Err(e) => fail(&e.to_string()),
        },
        Some("resume") => println!("resumed {} process(es)", keeper::resume_all()),
        Some("run") => {
            let (mut slots, mut wait) = (queue::default_slots(), 60);
            let cmd = options(rest, &["--slots", "--max-wait"], &mut |k, n| match k {
                "--slots" => slots = n.max(1) as usize,
                _ => wait = n,
            });
            if cmd.is_empty() {
                fail("run needs a command, for example: aheno run cargo test");
            }
            match queue::run(slots, Duration::from_secs(wait), cmd) {
                Ok(code) => std::process::exit(code),
                Err(e) => fail(&e.to_string()),
            }
        }
        Some("hook") => {
            let (mut slots, mut wait) = (queue::default_slots(), 240);
            options(rest, &["--slots", "--max-wait"], &mut |k, n| match k {
                "--slots" => slots = n.max(1) as usize,
                _ => wait = n,
            });
            balance::hook(slots, Duration::from_secs(wait));
        }
        Some("guard") => {
            let mut o = guard::Options {
                enforce: false,
                notify: true,
                cpu_cap: ui::CPU_CAP,
                only: None,
                pause_below: policy::PAUSE_BELOW,
                min_mb: 200,
                min_cpu: 50,
                max_pause: Duration::from_secs(90),
                max_agents: agents::default_max(),
                locals: true,
            };
            let known = [
                "--enforce",
                "--no-notify",
                "--cpu-cap",
                "--only",
                "--pause-below",
                "--min-mb",
                "--min-cpu",
                "--max-pause",
                "--max-agents",
                "--agents-only",
            ];
            let extra = options(rest, &known, &mut |k, n| match k {
                "--enforce" => o.enforce = true,
                "--no-notify" => o.notify = false,
                "--cpu-cap" => o.cpu_cap = n.clamp(1, 100) as u32,
                "--only" => o.only = Some(n as i32),
                "--pause-below" => o.pause_below = n.min(60) as i32,
                "--max-agents" => o.max_agents = n.max(1) as usize,
                "--agents-only" => o.locals = false,
                "--min-mb" => o.min_mb = n,
                "--min-cpu" => o.min_cpu = n,
                _ => o.max_pause = Duration::from_secs(n),
            });
            if !extra.is_empty() {
                fail(&format!("unexpected {}", extra[0]));
            }
            if let Err(e) = guard::run(o) {
                fail(&e.to_string());
            }
        }
        Some("__keeper") => keeper::main(),
        Some("--version" | "-V") => println!("aheno {}", env!("CARGO_PKG_VERSION")),
        Some("help") if rest.first().is_some_and(|a| a == "agents") => print!("{}", setup::AGENTS),
        Some("help") if rest.first().is_some_and(|a| a == "options") => print!("{OPTIONS}"),
        Some("help" | "--help" | "-h") => print!("{HELP}"),
        Some(other) => fail(&format!("unknown command {other}. Try: aheno help")),
    }
}
