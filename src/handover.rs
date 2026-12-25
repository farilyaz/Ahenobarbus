//! After an update the new guard takes over what the old one had paused or slowed, so that
//! not all of it comes back at once. If no new guard takes it within a few seconds, the old safety net
//! lets everything go on. Whoever removes the file has it, so never both.
use crate::{
    keeper::{self, Keeper},
    mac::{self, Id},
};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

const PATIENCE: Duration = Duration::from_secs(5);

/// A paused job, as the next guard needs to know it.
pub struct Paused {
    pub root: Id,
    pub name: String,
    pub members: Vec<Id>,
    pub since: Duration,
    pub local: bool,
    pub unattended: bool,
    pub by_hand: bool,
    pub made_room: bool,
}

/// A job on the slower cores.
pub struct Slow {
    pub root: Id,
    pub name: String,
    pub members: Vec<Id>,
    pub since: Duration,
    pub quiet: bool,
}

fn file() -> PathBuf {
    crate::home().join("handover")
}

fn text(id: &Id) -> String {
    format!("{} {}", id.pid, id.start)
}

pub fn give(all: &[Paused], slowed: &[Slow]) -> io::Result<()> {
    let one = |p: &Paused| {
        json!({ "root": text(&p.root), "name": p.name, "members": p.members.iter().map(text).collect::<Vec<_>>(),
            "seconds": p.since.as_secs(), "local": p.local, "unattended": p.unattended, "by_hand": p.by_hand,
            "made_room": p.made_room })
    };
    let slow = |s: &Slow| {
        json!({ "slowed": text(&s.root), "name": s.name, "members": s.members.iter().map(text).collect::<Vec<_>>(),
            "seconds": s.since.as_secs(), "quiet": s.quiet })
    };
    let new = file().with_extension("new");
    fs::write(&new, Value::Array(all.iter().map(one).chain(slowed.iter().map(slow)).collect()).to_string())?;
    fs::rename(new, file())
}

/// Those that still run.
fn members(v: &Value) -> Option<Vec<Id>> {
    let all = v["members"].as_array()?.iter().filter_map(|m| keeper::parse(m.as_str()?));
    Some(all.filter(|id| mac::id_of(id.pid) == Some(*id)).collect()).filter(|all: &Vec<Id>| !all.is_empty())
}

fn read_slow(v: &Value) -> Option<Slow> {
    Some(Slow {
        root: keeper::parse(v["slowed"].as_str()?)?,
        name: v["name"].as_str()?.into(),
        members: members(v)?,
        since: Duration::from_secs(v["seconds"].as_u64()?),
        quiet: v["quiet"].as_bool().unwrap_or(false),
    })
}

fn read(v: &Value) -> Option<Paused> {
    let yes = |key: &str| v[key].as_bool().unwrap_or(false);
    Some(Paused {
        root: keeper::parse(v["root"].as_str()?)?,
        name: v["name"].as_str()?.into(),
        members: members(v)?,
        since: Duration::from_secs(v["seconds"].as_u64()?),
        local: yes("local"),
        unattended: yes("unattended"),
        by_hand: yes("by_hand"),
        made_room: yes("made_room"),
    })
}

/// What the guard before us left. Our own safety net knows about it first.
pub fn take(keeper: &mut Keeper) -> io::Result<(Vec<Paused>, Vec<Slow>)> {
    let Ok(text) = fs::read_to_string(file()) else { return Ok(Default::default()) };
    let all: Value = serde_json::from_str(&text).unwrap_or_default();
    let all = all.as_array().map(Vec::as_slice).unwrap_or_default();
    let paused: Vec<Paused> = all.iter().filter_map(read).collect();
    let slowed: Vec<Slow> = all.iter().filter_map(read_slow).collect();
    paused.iter().flat_map(|p| &p.members).try_for_each(|id| keeper.hold(*id))?;
    slowed.iter().flat_map(|s| &s.members).try_for_each(|id| keeper.slow(*id))?;
    if cancel() {
        return Ok((paused, slowed));
    }
    // Too late: everything goes on already.
    paused.iter().flat_map(|p| &p.members).try_for_each(|id| keeper.free(*id))?;
    slowed.iter().flat_map(|s| &s.members).try_for_each(|id| keeper.unslow(*id))?;
    Ok(Default::default())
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
