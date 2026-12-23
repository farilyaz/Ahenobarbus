//! A person decides what is turned on. In a terminal that is whoever types. An
//! agent has none, so there a window on this Mac asks, and only a click says yes.
use crate::{agents, jobs, mac};
use std::{
    env, fs,
    io::{self, IsTerminal},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, SystemTime},
};

/// Shorter than agents usually wait for a command.
#[cfg_attr(debug_assertions, allow(dead_code))]
const PATIENCE: u32 = 90;
/// After a no, agents cannot ask again for this long.
const REST: Duration = Duration::from_secs(600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Yes,
    No,
    /// Nobody clicked.
    Silence,
    /// There is no screen to ask on, for example over ssh.
    NoScreen,
}

/// Fine if a person typed the command, or says yes in the window. `what` says
/// what will happen, and `button` is the word for yes.
pub fn need(command: &str, what: &str, button: &str) -> io::Result<()> {
    if io::stdin().is_terminal() && io::stdout().is_terminal() {
        return Ok(());
    }
    let said_no = fs::metadata(file()).and_then(|m| m.modified()).ok();
    if said_no.and_then(|at| SystemTime::now().duration_since(at).ok()).is_some_and(|ago| ago < REST) {
        return Err(io::Error::other(format!(
            "the person at this Mac said not now, so nothing was changed. Do not ask again. They can run this themselves: aheno {command}"
        )));
    }
    let who = asker().unwrap_or("An agent".into());
    let why = match window(&format!("{who} asks: {what}"), button) {
        Answer::Yes => return Ok(()),
        Answer::No => {
            fs::create_dir_all(crate::home())?;
            fs::write(file(), "")?;
            "the person at this Mac said not now, so nothing was changed. Do not ask again. They can run this themselves"
        }
        Answer::Silence => "nobody answered the window on this Mac, so nothing was changed. Tell the person, and try again when they are there, or ask them to run this in a terminal",
        Answer::NoScreen => "a person has to decide this. Ask them to run this in a terminal",
    };
    Err(io::Error::other(format!("{why}: aheno {command}")))
}

fn file() -> PathBuf {
    crate::home().join("not-now")
}

/// The agent that runs this command.
fn asker() -> Option<String> {
    let table = mac::processes();
    let mut at = table.get(&(std::process::id() as i32));
    for _ in 0..64 {
        let p = at?;
        if jobs::is_agent(p) {
            return Some(agents::nice_name(&p.name).into());
        }
        at = table.get(&p.ppid);
    }
    None
}

/// Tests never open windows. They answer for the person, which only a debug build allows.
#[cfg(debug_assertions)]
fn window(_: &str, _: &str) -> Answer {
    match env::var("AHENO_TEST_ANSWER").as_deref() {
        Ok("yes") => Answer::Yes,
        Ok("no") => Answer::No,
        Ok("silence") => Answer::Silence,
        _ => Answer::NoScreen,
    }
}

#[cfg(not(debug_assertions))]
fn window(text: &str, button: &str) -> Answer {
    ask(text, button, PATIENCE)
}

/// "Not now" is what the Return key does, so typing cannot say yes by accident.
/// Texts are passed as arguments, never as script.
#[cfg_attr(debug_assertions, allow(dead_code))]
fn ask(text: &str, button: &str, patience: u32) -> Answer {
    let script = [
        "on run argv",
        "set agree to item 2 of argv",
        "activate",
        "set r to display dialog (item 1 of argv) with title \"ahenobarbus\" buttons {\"Not now\", agree} default button \"Not now\" giving up after ((item 3 of argv) as integer)",
        "if gave up of r then return \"silence\"",
        "if button returned of r is agree then return \"yes\"",
        "return \"no\"",
        "end run",
    ];
    let mut c = Command::new("/usr/bin/osascript");
    script.iter().for_each(|l| {
        c.args(["-e", l]);
    });
    let out = c.args([text, button, &patience.to_string()]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    match out.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).as_deref() {
        Ok("yes") => Answer::Yes,
        Ok("no") => Answer::No,
        Ok("silence") => Answer::Silence,
        _ => Answer::NoScreen,
    }
}
