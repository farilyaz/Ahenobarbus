//! Which agents are open, in which app, and which of them are working.
use crate::{
    jobs::{self, Table},
    mac::{self, Id, Proc},
    turns,
};
use std::{
    collections::HashMap,
    env,
    time::{Duration, SystemTime},
};

/// An agent program. Codex can run several agents inside one.
#[derive(Clone, Debug)]
pub struct Agent {
    pub id: Id,
    pub app: String,
    pub count: usize,
    /// How many are at work, if the agent says so itself. Others are judged by their CPU use.
    pub working: Option<usize>,
    /// Memory and CPU time of the agent and everything it started.
    pub mem: u64,
    pub cpu_ns: u64,
}

/// All agents of one app together.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub name: String,
    pub agents: usize,
    pub busy: usize,
    pub mem: u64,
    /// Percent of one core.
    pub cpu: f32,
}

/// Below this share of a core, an agent is only waiting for you.
const BUSY: f32 = 4.0;

/// More agents than this working at once is a lot for this Mac.
pub fn default_max() -> usize {
    ((mac::ram() >> 30) / 2).max(3) as usize
}

/// Tests only look at their own pretend agents, never at yours.
pub fn in_scope(p: &Proc) -> bool {
    env::var("AHENO_TEST_AGENTS").map_or(true, |dir| mac::path(p.id.pid).starts_with(&dir))
}

/// Everything, or in tests only what belongs to them.
pub fn processes() -> Table {
    let all = mac::processes();
    if env::var_os("AHENO_TEST_AGENTS").is_none() {
        return all;
    }
    let kids = jobs::children(&all);
    let keep: std::collections::HashSet<i32> =
        all.values().filter(|p| in_scope(p)).flat_map(|p| jobs::tree(p.id.pid, &kids)).collect();
    all.into_iter().filter(|(pid, _)| keep.contains(pid)).collect()
}

/// `/Applications/Claude.app/Contents/…` is "Claude". The Python language ships as
/// an app too, but nobody would look for it there.
pub fn app_name(path: &str) -> Option<&str> {
    path.split('/').find_map(|part| part.strip_suffix(".app")).filter(|a| *a != "Python")
}

pub fn nice_name(agent: &str) -> &str {
    match agent {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "cursor-agent" => "Cursor agent",
        "gemini" => "Gemini",
        "opencode" => "OpenCode",
        "aider" => "Aider",
        "goose" => "Goose",
        other => other,
    }
}

/// Names where an agent runs, from the app that started it.
fn label(agent: &str, host: Option<&str>) -> String {
    match (agent, host) {
        // The Codex app is part of ChatGPT.
        ("codex", Some("ChatGPT" | "Codex")) => "Codex app".into(),
        ("claude", Some("Claude")) => "Claude app".into(),
        (_, Some("iTerm" | "iTerm2" | "Terminal" | "Ghostty" | "Warp" | "kitty" | "WezTerm" | "Alacritty") | None) => {
            nice_name(agent).into()
        }
        (_, Some(app)) => format!("{} in {app}", nice_name(agent)),
    }
}

fn host(p: &Proc, t: &Table) -> Option<String> {
    let mut at = t.get(&p.ppid);
    let mut found = None;
    // The outermost app wins: helpers are often small apps of their own.
    for _ in 0..64 {
        let Some(q) = at.filter(|q| q.id.pid > 1) else { break };
        found = app_name(&mac::path(q.id.pid)).map(String::from).or(found);
        at = t.get(&q.ppid);
    }
    found
}

/// Codex keeps the file of every open conversation open: how many there are, and how many of
/// them are at work.
fn conversations(id: Id) -> (usize, usize) {
    let files: Vec<String> =
        mac::open_files(id.pid).into_iter().filter(|f| f.contains("/sessions/") && f.contains("rollout-")).collect();
    // One that does not say: did it change lately?
    let fresh = |f: &String| {
        let changed = std::fs::metadata(f).and_then(|m| m.modified()).ok();
        changed.is_some_and(|at| SystemTime::now().duration_since(at).unwrap_or_default() < Duration::from_secs(20))
    };
    (files.len(), files.iter().filter(|f| turns::codex(f, id.start).unwrap_or_else(|| fresh(f))).count())
}

pub fn find(t: &Table) -> Vec<Agent> {
    let kids = jobs::children(t);
    let mut out: Vec<Agent> = t
        .values()
        .filter(|p| jobs::is_agent(p) && in_scope(p))
        // An agent started by the same program is a helper of that one.
        .filter(|p| t.get(&p.ppid).is_none_or(|up| up.name != p.name))
        .filter_map(|p| {
            let (mut count, mut working) = (1, None);
            if p.name == "codex" {
                let (open, busy) = conversations(p.id);
                // Without a window it may be a helper of the app that has no agent in it.
                count = if p.tty { open.max(1) } else { open };
                working = Some(busy);
            } else if p.name == "claude" {
                working = turns::claude(p.id).map(usize::from);
            }
            let all: Vec<&Proc> = jobs::tree(p.id.pid, &kids).iter().filter_map(|k| t.get(k)).collect();
            (count > 0).then(|| Agent {
                id: p.id,
                app: label(&p.name, host(p, t).as_deref()),
                count,
                working,
                mem: all.iter().map(|k| k.mem).sum(),
                cpu_ns: all.iter().map(|k| k.cpu_ns).sum(),
            })
        })
        .collect();
    out.sort_by_key(|a| a.id.start);
    out
}

/// Sums agents per app. CPU use only exists between two looks, so this needs both.
pub fn apps(before: &HashMap<Id, u64>, now: &[Agent], nanos: u64) -> Vec<App> {
    let mut out: Vec<App> = vec![];
    for a in now {
        let old = before.get(&a.id).copied().unwrap_or(a.cpu_ns);
        let cpu = a.cpu_ns.saturating_sub(old) as f32 * 100.0 / nanos.max(1) as f32;
        let busy = a.working.unwrap_or(if cpu >= BUSY { a.count } else { 0 }).min(a.count);
        if !out.iter().any(|x| x.name == a.app) {
            out.push(App { name: a.app.clone(), ..App::default() });
        }
        let app = out.iter_mut().find(|x| x.name == a.app).expect("just added");
        app.agents += a.count;
        app.busy += busy;
        app.mem += a.mem;
        app.cpu += cpu;
    }
    out
}

/// "3 in Claude app, 2 in Codex app"
pub fn summary(apps: &[App]) -> String {
    let part = |a: &App| format!("{} in {}", a.busy, a.name);
    apps.iter().filter(|a| a.busy > 0).map(part).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_are_named_like_people_know_them() {
        assert_eq!(app_name("/Applications/Claude.app/Contents/Frameworks/Claude Helper.app/x"), Some("Claude"));
        assert_eq!(app_name("/usr/bin/make"), None);
        assert_eq!(app_name("/x/Python.framework/Resources/Python.app/Contents/MacOS/Python"), None);
        assert_eq!(label("codex", Some("ChatGPT")), "Codex app");
        assert_eq!(label("claude", Some("Claude")), "Claude app");
        assert_eq!(label("claude", Some("iTerm")), "Claude Code");
        assert_eq!(label("claude", Some("Cursor")), "Claude Code in Cursor");
        assert_eq!(label("codex", None), "Codex");
    }
    #[test]
    fn busy_agents_are_counted_per_app() {
        let agent = |pid, app: &str, count, working, cpu_ns| Agent {
            id: Id { pid, start: 1 },
            app: app.into(),
            count,
            working,
            mem: 100,
            cpu_ns,
        };
        let now =
            [agent(1, "Claude app", 1, None, 500), agent(2, "Claude app", 1, None, 10), agent(3, "Codex app", 3, Some(2), 0)];
        let before = now.iter().map(|a| (a.id, 0)).collect();
        let apps = apps(&before, &now, 1000);
        assert_eq!((apps[0].agents, apps[0].busy, apps[0].mem), (2, 1, 200));
        assert_eq!((apps[1].agents, apps[1].busy), (3, 2));
        assert_eq!(summary(&apps), "1 in Claude app, 2 in Codex app");
    }
}
