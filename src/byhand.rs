//! Jobs that a person paused in the dashboard. The guard does the pausing, so that its
//! safety net covers these too, and they stay paused until the person says otherwise.
use crate::{
    keeper,
    mac::{self, Id},
};
use std::{fs, io, path::PathBuf};

fn file() -> PathBuf {
    crate::home().join("by-hand")
}

pub fn read() -> Vec<Id> {
    fs::read_to_string(file()).unwrap_or_default().lines().filter_map(keeper::parse).collect()
}

/// Pauses them all, or lets them all go on.
pub fn set(ids: &[Id], pause: bool) -> io::Result<()> {
    // Whatever has ended meanwhile is forgotten.
    let mut all: Vec<Id> = read().into_iter().filter(|i| !ids.contains(i) && mac::id_of(i.pid) == Some(*i)).collect();
    if pause {
        all.extend(ids);
    }
    fs::write(file(), all.iter().map(|i| format!("{} {}\n", i.pid, i.start)).collect::<String>())
}

pub fn clear() {
    let _ = fs::remove_file(file());
}
