//! Finds the heavy work agents start, and never the agents themselves.
use crate::{
    lists::{self, List},
    mac::{Id, Proc},
};
use std::collections::{HashMap, HashSet};

pub type Table = HashMap<i32, Proc>;

const AGENTS: &[&str] = &["claude", "codex", "cursor-agent", "gemini", "opencode", "aider", "goose", "amp"];
pub const SHELLS: &[&str] = &["sh", "bash", "zsh", "fish", "dash"];
/// Programs that only start the real work, so we look through them.
const LAUNCHERS: &[&str] =
    &["env", "timeout", "gtimeout", "nice", "time", "xargs", "npm", "npx", "pnpm", "yarn", "uv", "uvx", "poetry", "disclaimer"];
/// Never pause these: other things depend on them answering.
const SERVICES: &[&str] = &[
    "postgres",
    "redis-server",
    "mysqld",
    "mongod",
    "ollama",
    "docker",
    "colima",
    "limactl",
    "com.docker.backend",
    "nginx",
    "ssh",
    "sshd",
    "tmux",
    "screen",
    "git",
    "gh",
    "caffeinate",
    "cloudflared",
    "ngrok",
];
const DEV: &[&str] = &["cargo", "rustc", "make", "ninja", "go", "java", "pytest"];
const JS: &[&str] = &["node", "bun", "deno"];
const JS_HEAVY: &[&str] = &[
    "jest",
    "vitest",
    "tsc",
    "webpack",
    "playwright",
    "cypress",
    "eslint",
    "mocha",
    "rollup",
    "turbo",
    "next build",
    "vite build",
];

fn is(list: &[&str], name: &str) -> bool {
    list.contains(&name)
}

pub fn is_agent(p: &Proc) -> bool {
    // Case matters: "claude" is the agent, "Claude" is the desktop app.
    is(AGENTS, &p.name) || lists::has(List::Agents, &p.name)
}

/// Agents sometimes install permanent background services, labelled like
/// `local.codex.my-search`. Vendor apps (`com.…`, `application.…`) do not count.
pub fn is_agent_service(label: &str) -> bool {
    !label.starts_with("com.") && !label.starts_with("application.") && label.split(['.', '-', '_']).any(|part| is(AGENTS, part))
}

/// May this command be slowed or paused? The guard then acts only on those
/// that really use a lot of CPU or memory.
fn is_work(p: &Proc, args: &dyn Fn(i32) -> Vec<String>) -> bool {
    let name = p.name.to_lowercase();
    if is(SERVICES, &name) || name.contains("mcp") || name == "aheno" {
        return false;
    }
    if name.starts_with("python") || is(JS, &name) {
        let line = args(p.id.pid).join(" ");
        // A JS process may be a dev server you are looking at, so be choosy.
        return !line.contains("mcp") && (!is(JS, &name) || JS_HEAVY.iter().any(|w| line.contains(w)));
    }
    true
}

/// Is this clearly a developer tool? Used to spot leftovers.
pub fn is_dev_tool(p: &Proc) -> bool {
    let name = p.name.to_lowercase();
    name.starts_with("python") || is(JS, &name) || is(DEV, &name)
}

/// "Python" says little, so use the script it runs.
fn describe(p: &Proc, args: &dyn Fn(i32) -> Vec<String>) -> String {
    let name = p.name.to_lowercase();
    if name.starts_with("python") || is(JS, &name) {
        let line = args(p.id.pid);
        let script = line.iter().skip(1).find(|a| !a.starts_with('-')).filter(|_| !line.iter().any(|a| a == "-c" || a == "-e"));
        if let Some(file) = script.and_then(|s| s.rsplit('/').next()).filter(|s| !s.is_empty()) {
            return file.chars().take(40).collect();
        }
    }
    // What macOS calls `make`.
    if name == "gnumake" {
        return "make".into();
    }
    p.name.clone()
}

pub fn children(t: &Table) -> HashMap<i32, Vec<i32>> {
    let mut c: HashMap<i32, Vec<i32>> = HashMap::new();
    for p in t.values() {
        c.entry(p.ppid).or_default().push(p.id.pid);
    }
    c
}

pub fn tree(root: i32, kids: &HashMap<i32, Vec<i32>>) -> Vec<i32> {
    let (mut out, mut seen) = (vec![root], HashSet::from([root]));
    let mut i = 0;
    while i < out.len() {
        for k in kids.get(&out[i]).into_iter().flatten() {
            if seen.insert(*k) {
                out.push(*k);
            }
        }
        i += 1;
    }
    out
}

pub struct Work {
    pub id: Id,
    pub name: String,
    /// Already paused, by us or by someone else.
    pub stopped: bool,
    pub mem: u64,
    pub cpu_ns: u64,
    /// Yours, not an agent's. Only touched as a last resort.
    pub local: bool,
}

/// `only`: watch just this process as if it were an agent.
/// `services`: background services that agents installed.
/// `queued`: is this process one of our own `aheno run` wrappers?
pub fn find(
    t: &Table,
    only: Option<i32>,
    services: &HashSet<i32>,
    me: i32,
    uid: u32,
    args: &dyn Fn(i32) -> Vec<String>,
    queued: &dyn Fn(&Proc) -> bool,
) -> Vec<Work> {
    let kids = children(t);
    let mut roots = HashSet::new();
    let mut visit: Vec<(i32, bool, bool)> = vec![]; // pid, below a shell, below `aheno run`
    for p in t.values() {
        let watched = match only {
            Some(pid) => p.id.pid == pid,
            None => is_agent(p) || queued(p),
        };
        if watched {
            for k in kids.get(&p.id.pid).into_iter().flatten() {
                visit.push((*k, false, queued(p)));
            }
        }
    }
    if only.is_none() {
        // Treated as if below a shell: still skipped if it is a server.
        visit.extend(services.iter().map(|pid| (*pid, true, false)));
    }
    let mut seen = HashSet::new();
    while let Some((pid, shell, under_run)) = visit.pop() {
        let Some(p) = t.get(&pid) else { continue };
        if is_agent(p) || !seen.insert((pid, shell, under_run)) {
            continue;
        }
        // Requiring a shell in between leaves MCP servers alone: agents start
        // those directly, but start your commands through a shell.
        let through = is(SHELLS, &p.name) || is(LAUNCHERS, &p.name.to_lowercase());
        if under_run || (shell && !through && is_work(p, args)) {
            roots.insert(pid);
            continue;
        }
        let shell = shell || is(SHELLS, &p.name);
        for k in kids.get(&pid).into_iter().flatten() {
            visit.push((*k, shell, queued(p)));
        }
    }
    collect(t, &roots, false, me, uid, args, queued)
}

fn collect(
    t: &Table,
    roots: &HashSet<i32>,
    local: bool,
    me: i32,
    uid: u32,
    args: &dyn Fn(i32) -> Vec<String>,
    queued: &dyn Fn(&Proc) -> bool,
) -> Vec<Work> {
    let kids = children(t);
    let mut out: Vec<Work> = roots
        .iter()
        .filter_map(|r| {
            let all: Vec<&Proc> = tree(*r, &kids).iter().filter_map(|p| t.get(p)).collect();
            // Never touch other users, ourselves, or a job with an agent inside it.
            if all.iter().any(|p| p.uid != uid || p.id.pid == me || is_agent(p) || queued(p)) {
                return None;
            }
            let name = describe(&t[r], args);
            // With everything it started.
            if lists::has(List::Protect, &t[r].name) || lists::has(List::Protect, &name) {
                return None;
            }
            Some(Work {
                id: t[r].id,
                stopped: t[r].stopped,
                name,
                mem: all.iter().map(|p| p.mem).sum(),
                cpu_ns: all.iter().map(|p| p.cpu_ns).sum(),
                local,
            })
        })
        .collect();
    out.sort_by_key(|w| w.id.start);
    out
}

/// Heavy programs that are yours: builds and scripts you started in a terminal,
/// and apps you said may be paused.
pub fn locals(
    t: &Table,
    allowed: &dyn Fn(&Proc) -> bool,
    me: i32,
    uid: u32,
    args: &dyn Fn(i32) -> Vec<String>,
    queued: &dyn Fn(&Proc) -> bool,
) -> Vec<Work> {
    let candidate = |p: &Proc| p.uid == uid && (is_dev_tool(p) && is_work(p, args));
    let mine = |p: &&Proc| {
        if p.uid != uid {
            return false;
        }
        if p.ppid == 1 {
            return allowed(p);
        }
        if !candidate(p) {
            return false;
        }
        let (mut shell, mut at) = (false, t.get(&p.ppid));
        for _ in 0..64 {
            let Some(up) = at.filter(|q| q.id.pid > 1) else { break };
            // Belongs to an agent, or to a bigger job that is listed itself.
            if is_agent(up) || queued(up) || candidate(up) {
                return false;
            }
            shell |= is(SHELLS, &up.name);
            at = t.get(&up.ppid);
        }
        shell
    };
    let roots = t.values().filter(mine).map(|p| p.id.pid).collect();
    collect(t, &roots, true, me, uid, args, queued)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(rows: &[(i32, i32, &str)]) -> Table {
        rows.iter()
            .map(|(pid, ppid, name)| {
                let id = Id { pid: *pid, start: *pid as u64 };
                (
                    *pid,
                    Proc { id, ppid: *ppid, uid: 1, name: name.to_string(), stopped: false, slowed: false, mem: 10, cpu_ns: 1 },
                )
            })
            .collect()
    }
    fn found(rows: &[(i32, i32, &str)], line: &'static str) -> Vec<i32> {
        let args = move |_| line.split(' ').map(String::from).collect();
        find(&table(rows), None, &HashSet::from([50]), 999, 1, &args, &|p| p.name == "aheno").iter().map(|w| w.id.pid).collect()
    }

    #[test]
    fn finds_a_build_but_not_its_agent_or_shell() {
        assert_eq!(found(&[(2, 1, "claude"), (3, 2, "zsh"), (4, 3, "cargo"), (5, 4, "rustc")], ""), [4]);
    }
    #[test]
    fn ignores_your_own_work() {
        assert!(found(&[(2, 1, "zsh"), (3, 2, "cargo"), (4, 1, "Claude"), (5, 4, "zsh"), (6, 5, "cargo")], "").is_empty());
    }
    #[test]
    fn finds_home_made_programs_but_not_databases() {
        assert_eq!(found(&[(2, 1, "claude"), (3, 2, "zsh"), (4, 3, "base"), (5, 4, "margins")], ""), [4]);
        assert!(found(&[(2, 1, "claude"), (3, 2, "zsh"), (4, 3, "postgres"), (5, 3, "git")], "").is_empty());
        assert_eq!(found(&[(2, 1, "claude"), (3, 2, "zsh"), (4, 3, "timeout"), (5, 4, "mybench")], ""), [5]);
    }
    #[test]
    fn make_has_the_name_you_typed() {
        let t = table(&[(4, 1, "gnumake")]);
        assert_eq!(describe(&t[&4], &|_| vec![]), "make");
    }
    #[test]
    fn names_a_script_instead_of_its_language() {
        let t = table(&[(4, 3, "Python")]);
        let name = |line: &'static str| describe(&t[&4], &move |_| line.split(' ').map(String::from).collect());
        assert_eq!(name("python -B /a/b/search.py --fast"), "search.py");
        assert_eq!(name("python -m pytest"), "pytest");
        assert_eq!(name("python -c print(1)"), "Python");
    }
    #[test]
    fn ignores_mcp_servers_and_dev_servers() {
        assert!(found(&[(2, 1, "claude"), (3, 2, "Python")], "python server.py").is_empty());
        assert!(found(&[(2, 1, "claude"), (3, 2, "sh"), (4, 3, "node")], "node my-mcp-server").is_empty());
        assert!(found(&[(2, 1, "claude"), (3, 2, "sh"), (4, 3, "node")], "node vite").is_empty());
        assert_eq!(found(&[(2, 1, "claude"), (3, 2, "sh"), (4, 3, "node")], "node vitest"), [4]);
    }
    #[test]
    fn leaves_a_job_alone_if_an_agent_lives_inside_it() {
        assert_eq!(
            found(&[(2, 1, "claude"), (3, 2, "sh"), (4, 3, "make"), (5, 4, "codex"), (6, 5, "sh"), (7, 6, "go")], ""),
            [7]
        );
    }
    #[test]
    fn finds_services_that_agents_installed() {
        assert_eq!(found(&[(50, 1, "Python"), (51, 50, "count"), (60, 1, "Python")], "python search.py"), [50]);
        assert!(is_agent_service("local.codex.nightly-search"));
        for label in ["com.openai.codex", "application.com.openai.codex.12", "local.backup", "local.codexes"] {
            assert!(!is_agent_service(label), "{label}");
        }
    }
    #[test]
    fn anything_under_aheno_run_counts() {
        assert_eq!(found(&[(2, 1, "zsh"), (3, 2, "aheno"), (4, 3, "mytool")], ""), [4]);
        assert!(found(&[(2, 1, "zsh"), (3, 2, "aheno"), (4, 3, "claude")], "").is_empty());
    }
}
