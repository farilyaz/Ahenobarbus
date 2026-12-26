//! Which agents are at work right now. An agent that waits for its model uses almost no CPU,
//! so CPU use alone would make it look idle again and again. Codex and Claude Code write down
//! when they start and when they are done, on this Mac. We look for those marks only, and
//! never keep or show anything else from these files.
use crate::mac::{self, Id};
use std::{
    cell::RefCell,
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

/// Text inside of messages has `\"` instead of `"`, so it never looks like this.
const EVENT: &[u8] = b"\"payload\":{\"type\":\"";
const STARTS: [&str; 2] = ["task_started", "turn_started"];
const ENDS: [&str; 3] = ["task_complete", "turn_complete", "turn_aborted"];
/// Has a turn started, or ended, and when.
type Mark = (bool, String);
/// Longer than an event with its time.
const OVERLAP: u64 = 256;
const PART: u64 = 1 << 20;

/// The last mark in a part of the file.
fn last(bytes: &[u8]) -> Option<Mark> {
    let mut end = bytes.len();
    while let Some(at) = bytes[..end].windows(EVENT.len()).rposition(|w| w == EVENT) {
        let name = bytes[at + EVENT.len()..].split(|b| *b == b'"').next().unwrap_or_default();
        let is = |names: &[&str]| names.iter().any(|n| n.as_bytes() == name);
        if is(&STARTS) || is(&ENDS) {
            let line = bytes[..at].iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1);
            let line = String::from_utf8_lossy(&bytes[line..at]);
            let time = line.split("\"timestamp\":\"").nth(1).and_then(|t| t.get(..19)).unwrap_or_default();
            return Some((is(&STARTS), time.into()));
        }
        end = at;
    }
    None
}

/// Reads `from..to` from its end, only as far as needed.
fn search(f: &mut File, from: u64, to: u64) -> io::Result<Option<Mark>> {
    let mut end = to;
    let mut part = vec![];
    while end > from {
        let start = end.saturating_sub(PART).max(from);
        part.clear();
        f.seek(SeekFrom::Start(start))?;
        f.take((end - start + OVERLAP).min(to - start)).read_to_end(&mut part)?;
        if let Some(found) = last(&part) {
            // Its time may be in the part before.
            if !found.1.is_empty() || start == from {
                return Ok(Some(found));
            }
            part.clear();
            let early = start.saturating_sub(OVERLAP);
            f.seek(SeekFrom::Start(early))?;
            f.take((end - early + OVERLAP).min(to - early)).read_to_end(&mut part)?;
            return Ok(last(&part));
        }
        end = start;
    }
    Ok(None)
}

thread_local! {
    /// How far each file was read, and what the last mark said. They only ever grow.
    static SEEN: RefCell<HashMap<String, (u64, Option<Mark>)>> = RefCell::default();
}

/// Is this Codex conversation in the middle of a turn? None if the file does not say.
/// `since`: when Codex started. A turn from before that has ended with the Codex of that time.
pub fn codex(path: &str, since: u64) -> Option<bool> {
    let mut f = File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let mark = SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        let (read, mark) = seen.get(path).cloned().filter(|(read, _)| *read <= size).unwrap_or((0, None));
        let new = if size > read { search(&mut f, read.saturating_sub(OVERLAP), size).ok()? } else { None };
        let mark = new.or(mark);
        seen.insert(path.into(), (size, mark.clone()));
        mark
    });
    mark.map(|(started, time)| started && time >= mac::utc(since))
}

/// Is this Claude Code at work? None if it does not say.
pub fn claude(id: Id) -> Option<bool> {
    let file = Path::new(&std::env::var_os("HOME")?).join(format!(".claude/sessions/{}.json", id.pid));
    claude_file(&file, id.start)
}

fn claude_file(file: &Path, since: u64) -> Option<bool> {
    let text = std::fs::read_to_string(file).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    // Milliseconds. An older one belongs to another program that had this number.
    (v["updatedAt"].as_u64()? >= since / 1000).then_some(())?;
    match v["status"].as_str()? {
        "busy" => Some(true),
        "idle" | "waiting" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn event(time: &str, name: &str) -> String {
        format!("{{\"timestamp\":\"{time}.123Z\",\"type\":\"event_msg\",\"payload\":{{\"type\":\"{name}\",\"x\":1}}}}\n")
    }
    fn file(name: &str) -> (std::path::PathBuf, File) {
        let path = std::env::temp_dir().join(format!("aheno-turns-{}-{name}", std::process::id()));
        let f = File::create(&path).unwrap();
        (path, f)
    }
    /// 2026-12-26 04:00:00 UTC.
    const SINCE: u64 = 1_798_257_600_000_000;

    #[test]
    fn a_codex_turn_lasts_until_it_says_so() {
        let (path, mut f) = file("codex");
        let see = || codex(path.to_str().unwrap(), SINCE);
        assert_eq!(see(), None, "it says nothing yet");
        f.write_all(event("2026-12-26T04:05:00", "task_started").as_bytes()).unwrap();
        assert_eq!(see(), Some(true));
        // A long answer, and somebody who writes about this very mark.
        let talk = format!("{{\"text\":\"\\\"payload\\\":{{\\\"type\\\":\\\"task_complete\\\"\"}}\n{}\n", "x".repeat(3 << 20));
        f.write_all(talk.as_bytes()).unwrap();
        assert_eq!(see(), Some(true), "however long it thinks");
        SEEN.with(|s| s.borrow_mut().clear());
        assert_eq!(see(), Some(true), "also when read from the end");
        f.write_all(event("2026-12-26T04:06:00", "token_count").as_bytes()).unwrap();
        let done = event("2026-12-26T04:07:00", "task_complete");
        f.write_all(&done.as_bytes()[..60]).unwrap();
        assert_eq!(see(), Some(true));
        f.write_all(&done.as_bytes()[60..]).unwrap();
        assert_eq!(see(), Some(false), "also if we saw only half of it at first");
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn a_turn_ends_with_its_codex() {
        let (path, mut f) = file("old");
        f.write_all(event("2026-12-26T03:59:00", "task_started").as_bytes()).unwrap();
        assert_eq!(codex(path.to_str().unwrap(), SINCE), Some(false), "it was closed in the middle of it");
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn marks_at_the_edge_of_a_part_are_found() {
        for before in (PART - 300)..(PART + 10) {
            if before % 7 != 0 {
                continue;
            }
            let text =
                format!("{}\n{}{}", "y".repeat(500), event("2026-12-26T04:05:00", "task_started"), "z".repeat(before as usize));
            let (path, mut f) = file("edge");
            f.write_all(text.as_bytes()).unwrap();
            assert_eq!(codex(path.to_str().unwrap(), SINCE), Some(true), "{before}");
            SEEN.with(|s| s.borrow_mut().clear());
            std::fs::remove_file(path).unwrap();
        }
    }
    #[test]
    fn claude_says_what_it_does() {
        let (path, _) = file("claude");
        let see = |text: &str| {
            std::fs::write(&path, text).unwrap();
            claude_file(&path, SINCE)
        };
        let now = SINCE / 1000 + 5;
        assert_eq!(see(&format!("{{\"status\":\"busy\",\"updatedAt\":{now}}}")), Some(true));
        assert_eq!(see(&format!("{{\"status\":\"idle\",\"updatedAt\":{now}}}")), Some(false));
        assert_eq!(see(&format!("{{\"status\":\"new\",\"updatedAt\":{now}}}")), None);
        assert_eq!(see("{\"status\":\"busy\",\"updatedAt\":5}"), None, "from another program");
        assert_eq!(see("half a fi"), None);
        std::fs::remove_file(path).unwrap();
    }
}
