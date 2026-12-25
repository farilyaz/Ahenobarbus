//! `aheno setup`: turns protection on and connects your agents, after one question.
//! A person answers it in the terminal, or in a window when an agent runs it.
use crate::{connect, consent, login};
use std::{
    env, fs,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
};

const START: &str = "<!-- aheno: added by `aheno setup`, removed by `aheno uninstall` -->";
const END: &str = "<!-- /aheno -->";
const NOTE: &str = "## Heavy commands on this Mac

- Before a build, a test suite or training, run `aheno check`. If it says wait, do something light and check again in a minute.
- Start such commands with `aheno run <command>`, so heavy jobs take turns.
- If a command prints `aheno: paused`, it is safe and continues by itself. Do not kill or restart it.";

pub const AGENTS: &str = "
  ahenobarbus helps this Mac stay responsive when many agents work at once.

  aheno check [--json]   ask before heavy work: go, careful or wait
                         exit code 0 to go ahead, 75 to wait. It also says what is
                         wrong, which jobs are held back and why, and which are yours
  aheno run <command>    start heavy work when it is its turn
                         keeps the output and exit code of the command

  If a command prints `aheno: paused`, it is safe and continues by itself.
  Do not kill or restart it.

  You only see this Mac while you run a command. `aheno setup` turns on a guard
  that watches it all the time, and connects Claude Code and Codex. If this Mac
  struggles, tell the person why and offer it. When they agree, run `aheno setup`:
  a window on this Mac asks them for one click. Do not click it for them.

";

/// Instruction files of agents that cannot be connected directly. Older versions
/// also wrote to those of Claude Code and Codex, so removing looks everywhere.
const NOTED: usize = 2;

/// Instruction files of the agents that are installed here.
fn files(home: &Path, how_many: usize) -> Vec<PathBuf> {
    [(".gemini", "GEMINI.md"), (".config/opencode", "AGENTS.md"), (".claude", "CLAUDE.md"), (".codex", "AGENTS.md")][..how_many]
        .iter()
        .filter(|(folder, _)| home.join(folder).is_dir())
        .map(|(folder, file)| home.join(folder).join(file))
        .collect()
}

fn read(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    }
}

fn with_note(text: &str) -> String {
    let text = without_note(text);
    let gap = if text.is_empty() || text.ends_with("\n\n") {
        ""
    } else if text.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    format!("{text}{gap}{START}\n{NOTE}\n{END}\n")
}

/// Removes only what we added. Without both markers, nothing is touched.
fn without_note(text: &str) -> String {
    let Some(from) = text.find(START) else { return text.into() };
    let Some(to) = text[from..].find(END).map(|i| from + i + END.len()) else { return text.into() };
    let (before, after) = (&text[..from], text[to..].trim_start_matches('\n'));
    if after.is_empty() {
        let kept = before.trim_end_matches('\n');
        return if kept.is_empty() { String::new() } else { format!("{kept}\n") };
    }
    format!("{before}{after}")
}

/// Disconnects every agent again.
pub fn forget() -> io::Result<usize> {
    let mut changed = 0;
    for path in connect::files(&home()) {
        changed += connect::remove(&path)? as usize;
    }
    for path in files(&home(), 4) {
        let text = read(&path)?;
        let clean = without_note(&text);
        if clean != text {
            if clean.is_empty() {
                fs::remove_file(&path)?
            } else {
                fs::write(&path, clean)?
            }
            changed += 1;
        }
    }
    Ok(changed)
}

fn home() -> PathBuf {
    PathBuf::from(env::var_os("HOME").unwrap_or_default())
}

fn ask(question: &str) -> io::Result<String> {
    print!("{question} ");
    io::stdout().flush()?;
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return Err(io::Error::other("stopped, nothing more was changed"));
    }
    Ok(line.trim().to_lowercase())
}

pub fn explain(strict: bool) -> &'static str {
    if strict {
        "Strict: heavy commands start one at a time, and only while the Mac is calm. Agent jobs stay on the\nefficient cores, and pause when CPU gets close to 90% or the Mac gets warm. Safest, and slowest."
    } else {
        "Safe: what you use goes first. When the Mac struggles while you use it, busy jobs move to the slower\ncores. Before it gets hot or full, the newest jobs give way, one by one."
    }
}

/// Adds the hook, or the note, to every agent that is installed here.
fn connect_all(hooks: &[PathBuf], notes: &[PathBuf]) -> io::Result<()> {
    let program = login::program()?;
    for f in hooks {
        connect::add(f, &program.to_string_lossy())?;
    }
    for f in notes {
        fs::write(f, with_note(&read(f)?))?;
    }
    Ok(())
}

/// The agents these files belong to.
fn names(files: &[&PathBuf]) -> String {
    let name = |f: &&PathBuf| {
        let f = f.to_string_lossy();
        let known =
            [("/.claude/", "Claude Code"), ("/.codex/", "Codex"), ("/.gemini/", "Gemini CLI"), ("/opencode/", "OpenCode")];
        known.iter().find(|(folder, _)| f.contains(folder)).map(|(_, name)| *name)
    };
    let all: Vec<_> = files.iter().filter_map(name).collect();
    match all.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => all.concat(),
    }
}

pub const ABOUT_GUARD: &str = "ahenobarbus then works in the background. When the Mac struggles while you use it, agents' jobs make room for your apps. Before it gets too hot or full, it slows or pauses the newest heavy jobs, and lets them go on afterwards. Nothing is ever killed.";

/// An agent runs setup: one window, one click, everything done.
fn run_for_agent() -> io::Result<()> {
    let (hooks, notes) = (connect::files(&home()), files(&home(), NOTED));
    let who = names(&hooks.iter().chain(&notes).collect::<Vec<_>>());
    let share = if who.is_empty() {
        String::new()
    } else {
        format!("\n\nBuilds and tests of {who} will also wait for their turn. That adds a few lines to their settings.")
    };
    let what = format!(
        "keep this Mac from freezing?\n\n{ABOUT_GUARD}{share}\n\nIt starts at login. Undo everything with: aheno uninstall"
    );
    login::program()?;
    consent::need("setup", &what, "Turn on")?;
    login::install(&["--enforce".into()])?;
    println!("The person said yes. Protection is on, now and after every login.");
    connect_all(&hooks, &notes)?;
    if !who.is_empty() {
        println!("Connected: {who}. Their heavy commands take turns from the next session on.");
    }
    if hooks.iter().any(|f| f.ends_with("hooks.json")) {
        println!("Codex asks the person to approve this once: type /hooks in Codex.");
    }
    println!("They can look any time with: aheno. What it did: aheno log. Undo: aheno uninstall");
    Ok(())
}

pub fn run() -> io::Result<()> {
    if !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
        return run_for_agent();
    }
    println!("\n  ahenobarbus keeps your Mac smooth while AI agents work.\n");
    println!("  - Runs in the background, also after you close this window and after a restart");
    println!("  - When the Mac struggles, agents' jobs make room for what you are using");
    println!("  - Nothing is ever killed. To undo everything: aheno uninstall\n");
    let (hooks, notes) = (connect::files(&home()), files(&home(), NOTED));
    let who = names(&hooks.iter().chain(&notes).collect::<Vec<_>>());
    if !who.is_empty() {
        println!("  Heavy commands of {who} will also take turns. That adds a few lines to:");
        hooks.iter().chain(&notes).for_each(|f| println!("    {}", f.display()));
        println!();
    }
    let on = login::acts();
    if on && who.is_empty() {
        println!("  It is on already.\n");
        return Ok(());
    }
    let answer = ask(if on { "  It is on already. Connect your agents again? [Y/n]" } else { "  Turn it on? [Y/n]" })?;
    if !["", "y", "yes"].contains(&answer.as_str()) {
        println!("\n  Nothing was changed. When you want it: aheno setup\n");
        return Ok(());
    }
    if !on {
        login::install(&["--enforce".into()])?;
    }
    connect_all(&hooks, &notes)?;
    println!("\n  It is on. You can close this window and forget about it.");
    println!("  To see how your Mac is doing: aheno\n");
    if hooks.iter().any(|f| f.ends_with("hooks.json")) {
        println!("  Codex asks you to approve this once: type /hooks in Codex.\n");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_is_added_once_and_removed_without_a_trace() {
        for text in ["", "# Mine\n", "# Mine\n\nkeep this\n"] {
            let once = with_note(text);
            assert!(once.contains("aheno check"));
            assert_eq!(with_note(&once), once);
            assert_eq!(without_note(&once), text);
        }
        assert_eq!(without_note(&with_note("no newline")), "no newline\n");
    }
    #[test]
    fn text_around_the_note_is_kept() {
        let text = format!("{}\n# Later\n", with_note("# Mine\n"));
        assert_eq!(without_note(&text), "# Mine\n\n# Later\n");
        assert_eq!(without_note("<!-- aheno: broken"), "<!-- aheno: broken");
        let half = format!("a\n{START}\nb\n");
        assert_eq!(without_note(&half), half);
    }
}
