//! Your own additions, one name per line, in files next to the settings:
//! `agents` (more programs that are agents), `protect` (never slowed or paused)
//! and `heavy` (more commands that wait for their turn).
use std::{fs, sync::RwLock};

#[derive(Clone, Copy)]
pub enum List {
    Agents,
    Protect,
    Heavy,
}

type Lists = [Vec<String>; 3];
static READ: RwLock<Option<Lists>> = RwLock::new(None);

fn parse(text: &str) -> Vec<String> {
    text.lines().map(|l| l.split('#').next().unwrap_or("").trim().to_lowercase()).filter(|l| !l.is_empty()).collect()
}

fn read() -> Lists {
    // Unit tests must not depend on whoever runs them.
    ["agents", "protect", "heavy"].map(|name| match cfg!(test) {
        true => vec![],
        false => parse(&fs::read_to_string(crate::home().join(name)).unwrap_or_default()),
    })
}

/// Reads the files again, for programs that run for long.
pub fn refresh() {
    if let Ok(mut lists) = READ.write() {
        *lists = Some(read());
    }
}

fn look(list: List, at: impl Fn(&[String]) -> bool) -> bool {
    if let Some(lists) = READ.read().ok().as_ref().and_then(|l| l.as_ref()) {
        return at(&lists[list as usize]);
    }
    refresh();
    READ.read().ok().and_then(|l| l.as_ref().map(|l| at(&l[list as usize]))).unwrap_or(false)
}

pub fn has(list: List, name: &str) -> bool {
    look(list, |l| !l.is_empty() && l.contains(&name.to_lowercase()))
}

pub fn is_empty(list: List) -> bool {
    look(list, |l| l.is_empty())
}

#[cfg(test)]
mod tests {
    #[test]
    fn comments_and_empty_lines_are_skipped() {
        assert_eq!(super::parse("# mine\nMyServer.py  # the API\n\n  redis-stack \n"), ["myserver.py", "redis-stack"]);
    }
}
