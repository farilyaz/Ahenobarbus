//! After an update the new guard takes over what the old one had paused, so that not all of
//! it comes back at once. If no new guard takes it within a few seconds, the old safety net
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
}

fn file() -> PathBuf {
    crate::home().join("handover")
}

fn text(id: &Id) -> String {
    format!("{} {}", id.pid, id.start)
}

pub fn give(all: &[Paused]) -> io::Result<()> {
    let one = |p: &Paused| {
        json!({ "root": text(&p.root), "name": p.name, "members": p.members.iter().map(text).collect::<Vec<_>>(),
            "seconds": p.since.as_secs(), "local": p.local, "unattended": p.unattended, "by_hand": p.by_hand })
    };
    let new = file().with_extension("new");
    fs::write(&new, Value::Array(all.iter().map(one).collect()).to_string())?;
    fs::rename(new, file())
}

fn read(v: &Value) -> Option<Paused> {
    let yes = |key: &str| v[key].as_bool().unwrap_or(false);
    Some(Paused {
        root: keeper::parse(v["root"].as_str()?)?,
        name: v["name"].as_str()?.into(),
        members: v["members"].as_array()?.iter().filter_map(|m| keeper::parse(m.as_str()?)).collect(),
        since: Duration::from_secs(v["seconds"].as_u64()?),
        local: yes("local"),
        unattended: yes("unattended"),
        by_hand: yes("by_hand"),
    })
}

/// What the guard before us left. Our own safety net knows about it first.
pub fn take(keeper: &mut Keeper) -> io::Result<Vec<Paused>> {
    let Ok(text) = fs::read_to_string(file()) else { return Ok(vec![]) };
    let all: Value = serde_json::from_str(&text).unwrap_or_default();
    let mut all: Vec<Paused> = all.as_array().into_iter().flatten().filter_map(read).collect();
    for p in &mut all {
        p.members.retain(|id| mac::id_of(id.pid) == Some(*id));
        p.members.iter().try_for_each(|id| keeper.hold(*id))?;
    }
    all.retain(|p| !p.members.is_empty());
    if cancel() {
        return Ok(all);
    }
    // Too late: everything goes on already.
    all.iter().flat_map(|p| &p.members).try_for_each(|id| keeper.free(*id))?;
    Ok(vec![])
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
