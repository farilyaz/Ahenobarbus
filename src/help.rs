//! All help texts, and what to say about a mistyped command.
pub const HELP: &str = "
  ahenobarbus keeps your Mac smooth while many AI agents run.

    aheno setup        turn it on. One question, then you can forget about it
    aheno              how your Mac is doing, live. q closes it
    aheno log          what it did. --today sums it up
    aheno update       get the newest version. It never updates by itself
    aheno uninstall    turn it off, and undo everything

  Agents: aheno help agents. Everything else: aheno help all

";

pub const ALL: &str = "
  ahenobarbus keeps your Mac responsive while many AI agents run.

  LOOK
    aheno                    how your Mac is doing, live. Arrow keys and p pause a job
    aheno status [--json]    the same, printed once
    aheno log [--today]      what it did and why, or a summary of today
    aheno log --share        how it went, to send to us. Without any names
    aheno leftovers          forgotten processes, and services your agents installed
    aheno demo               the live view with made-up data

  PROTECT
    aheno setup              turn it on, and connect your agents. Asks once
    aheno install            only turn it on, now and after every login
    aheno update             get the newest version. It never updates by itself
    aheno uninstall          turn it off, and undo the setup
    aheno mode [safe|strict] safe eases jobs before the Mac struggles, strict long before
    aheno apps [allow|forbid <name>]   which apps may be paused as a last resort

  FOR AGENTS AND SCRIPTS
    aheno check [--json]     is there room for heavy work? go, careful or wait
    aheno run <command>      run a heavy command when it is its turn
    aheno help agents        how an agent should use this

  FIX
    aheno resume             emergency: undo everything the guard did
    aheno notify             send a test notification

  More: aheno help <command>, or aheno help options for every setting

";

pub const OPTIONS: &str = "
  aheno install
    --watch                  only watch and write a log, never act
    --cpu-cap <percent>      note in the log when CPU stays above this (default: 75)
    --max-agents <n>         more working at once is too many (default: 1 per 2 GB of memory)
    --agents-only            never hold back your own builds and scripts
    --no-notify              no notifications, not even before a crash

  aheno guard                the guard itself, in this window. Only watches, unless:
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

  aheno completions zsh|bash|fish   lets the Tab key complete commands. Homebrew does this for you.
    Otherwise add this to ~/.zshrc, after compinit:   eval \"$(aheno completions zsh)\"
    or this to ~/.bashrc:                             eval \"$(aheno completions bash)\"
    or for fish:   aheno completions fish > ~/.config/fish/completions/aheno.fish

  Your own lists, one name per line
    ~/.aheno/protect         never slow or pause these, such as server.py
    ~/.aheno/heavy           more commands that wait for their turn
    ~/.aheno/agents          more programs that are agents

";

pub const COMMANDS: &[&str] = &[
    "status",
    "top",
    "demo",
    "log",
    "leftovers",
    "install",
    "setup",
    "uninstall",
    "update",
    "guard",
    "mode",
    "apps",
    "check",
    "run",
    "hook",
    "help",
    "resume",
    "notify",
    "completions",
    "version",
];

/// The part about one command.
pub fn about(command: &str) -> Option<String> {
    let start = format!("aheno {command}");
    let is_it = |l: &&str| l.trim().strip_prefix(&start).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '));
    let mut lines: Vec<&str> = ALL.lines().filter(is_it).collect();
    let more: Vec<&str> = OPTIONS.lines().skip_while(|l| !is_it(l)).take_while(|l| !l.is_empty()).collect();
    lines.extend(more.iter().skip(!lines.is_empty() as usize));
    (!lines.is_empty()).then(|| format!("\n{}\n\n", lines.join("\n")))
}

/// How many letters must change to turn one word into the other. Two swapped
/// letters count as one change.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut d = vec![vec![0; b.len() + 1]; a.len() + 1];
    for i in 0..=a.len() {
        for j in 0..=b.len() {
            d[i][j] = if i == 0 || j == 0 {
                i + j
            } else {
                let change = d[i - 1][j - 1] + (a[i - 1] != b[j - 1]) as usize;
                let swap =
                    if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] { d[i - 2][j - 2] + 1 } else { change };
                change.min(swap).min(d[i - 1][j] + 1).min(d[i][j - 1] + 1)
            };
        }
    }
    d[a.len()][b.len()]
}

pub fn unknown(word: &str) -> String {
    let lower = word.trim_start_matches('-').to_lowercase();
    let best = COMMANDS.iter().map(|c| (distance(&lower, c), *c)).min().filter(|(d, c)| *d <= 2 && *d * 2 < c.len());
    match best {
        Some((_, c)) => format!("unknown command {word}. Did you mean: aheno {c}"),
        None => format!("unknown command {word}. Try: aheno help"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typos_get_a_suggestion_and_nonsense_does_not() {
        for (typo, want) in
            [("stauts", "status"), ("Status", "status"), ("unistall", "uninstall"), ("chekc", "check"), ("lgo", "log")]
        {
            assert!(unknown(typo).ends_with(&format!("aheno {want}")), "{}", unknown(typo));
        }
        assert!(unknown("banana").ends_with("aheno help"));
    }
    #[test]
    fn every_command_is_explained() {
        for c in COMMANDS.iter().filter(|c| !["help", "top", "hook", "version"].contains(c)) {
            assert!(about(c).is_some_and(|t| t.contains(&format!("aheno {c}"))), "{c}");
        }
        assert!(about("install").unwrap().contains("--watch") && !about("install").unwrap().contains("--slots"));
    }
}
