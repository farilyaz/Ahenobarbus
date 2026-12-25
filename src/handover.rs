//! After an update the new guard takes over what the old one had paused or slowed, so that
//! not all of it comes back at once. If no new guard takes it within a few seconds, the old safety net
//! lets everything go on. Whoever removes the file has it, so never both.
use crate::{
    keeper::{self, Keeper},
    mac::{self, Id},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

const PATIENCE: Duration = Duration::from_secs(5);

/// A paused job.
pub struct Held {
    pub name: String,
    pub local: bool,
    pub unattended: bool,
    pub members: Vec<Id>,
    pub since: Instant,
    /// A person paused it in the dashboard, so only a person lets it go on.
    pub by_hand: bool,
    /// A big one that stopped because memory was short.
    pub made_room: bool,
}

/// A job on the slower cores.
pub struct Slowed {
    pub name: String,
    pub since: Instant,
    pub members: HashSet<Id>,
    /// Only to stay cool, which happens too often to report each time.
    pub quiet: bool,
    /// When we last looked how far it got, and its CPU time then.
    pub mark: (Instant, u64),
}

/// Everything that is held back right now.
#[derive(Default)]
pub struct Touched {
    pub held: HashMap<Id, Held>,
    pub slowed: HashMap<Id, Slowed>,
}

fn file() -> PathBuf {
    crate::home().join("handover")
}

fn text(id: &Id) -> String {
    format!("{} {}", id.pid, id.start)
}

pub fn give(t: &Touched) -> io::Result<()> {
    let texts = |members: &mut dyn Iterator<Item = &Id>| members.map(text).collect::<Vec<_>>();
    let held = t.held.iter().map(|(id, h)| {
        json!({ "root": text(id), "name": h.name, "members": texts(&mut h.members.iter()),
            "seconds": h.since.elapsed().as_secs(), "local": h.local, "unattended": h.unattended,
            "by_hand": h.by_hand, "made_room": h.made_room })
    });
    let slowed = t.slowed.iter().map(|(id, s)| {
        json!({ "slowed": text(id), "name": s.name, "members": texts(&mut s.members.iter()),
            "seconds": s.since.elapsed().as_secs(), "quiet": s.quiet })
    });
    let new = file().with_extension("new");
    fs::write(&new, Value::Array(held.chain(slowed).collect()).to_string())?;
    fs::rename(new, file())
}

fn read(v: &Value, t: &mut Touched) -> Option<()> {
    let yes = |key: &str| v[key].as_bool().unwrap_or(false);
    let (name, now) = (v["name"].as_str()?.to_string(), Instant::now());
    let since = now.checked_sub(Duration::from_secs(v["seconds"].as_u64()?)).unwrap_or(now);
    // Those that still run.
    let members = v["members"].as_array()?.iter().filter_map(|m| keeper::parse(m.as_str()?));
    let members: Vec<Id> = members.filter(|id| mac::id_of(id.pid) == Some(*id)).collect();
    if members.is_empty() {
        return None;
    }
    if let Some(root) = v["slowed"].as_str() {
        let members = members.into_iter().collect();
        t.slowed.insert(keeper::parse(root)?, Slowed { name, since, members, quiet: yes("quiet"), mark: (now, 0) });
    } else {
        let (local, unattended, by_hand, made_room) = (yes("local"), yes("unattended"), yes("by_hand"), yes("made_room"));
        let held = Held { name, local, unattended, members, since, by_hand, made_room };
        t.held.insert(keeper::parse(v["root"].as_str()?)?, held);
    }
    Some(())
}

/// What the guard before us left. Our own safety net knows about it first.
pub fn take(keeper: &mut Keeper) -> io::Result<Touched> {
    let mut t = Touched::default();
    let Ok(text) = fs::read_to_string(file()) else { return Ok(t) };
    let all: Value = serde_json::from_str(&text).unwrap_or_default();
    all.as_array().into_iter().flatten().for_each(|v| _ = read(v, &mut t));
    let held = || t.held.values().flat_map(|h| &h.members);
    let slowed = || t.slowed.values().flat_map(|s| &s.members);
    held().try_for_each(|id| keeper.hold(*id))?;
    slowed().try_for_each(|id| keeper.slow(*id))?;
    if cancel() {
        return Ok(t);
    }
    // Too late: everything goes on already.
    held().try_for_each(|id| keeper.free(*id))?;
    slowed().try_for_each(|id| keeper.unslow(*id))?;
    Ok(Touched::default())
}

/// True if it was still there.
pub fn cancel() -> bool {
    fs::remove_file(file()).is_ok()
}

/// For the old safety net: did a new guard take over in time?
pub fn taken() -> bool {
    let since = Instant::now();
    while since.elapsed() < PATIENCE {
        if !file().exists() {
            return true;
        }
        thread::sleep(Duration::from_millis(50));
    }
    !cancel()
}
