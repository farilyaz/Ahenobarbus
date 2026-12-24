//! How much memory a heavy command usually needs, so that it starts when that much is
//! free. The guard measures it, per folder, and only this Mac ever sees it.
use std::{fs, io, path::Path};

/// Commands to remember. The oldest are forgotten first.
const MOST: usize = 200;

fn file() -> std::path::PathBuf {
    crate::home().join("sizes")
}

/// One line each: megabytes, folder, command. Tabs cannot be in the way in a name.
fn key(name: &str, folder: &Path) -> String {
    format!("{}\t{name}", folder.display()).replace('\n', " ")
}

fn find(text: &str, key: &str) -> Option<u64> {
    text.lines().rev().find_map(|l| l.split_once('\t').filter(|(_, k)| *k == key)?.0.parse().ok())
}

/// Remembers the most it needed. One small run after a big one only lowers it halfway.
fn learned(text: &str, key: &str, mb: u64) -> String {
    let mb = find(text, key).map_or(mb, |old| mb.max((old + mb) / 2));
    let mut lines: Vec<&str> = text.lines().filter(|l| l.split_once('\t').is_some_and(|(_, k)| k != key)).collect();
    lines.drain(..(lines.len() + 1).saturating_sub(MOST));
    lines.iter().map(|l| format!("{l}\n")).collect::<String>() + &format!("{mb}\t{key}\n")
}

pub fn learn(name: &str, folder: &Path, bytes: u64) -> io::Result<()> {
    let text = fs::read_to_string(file()).unwrap_or_default();
    fs::write(file(), learned(&text, &key(name, folder), bytes >> 20))
}

/// In bytes, if this command ran here before.
pub fn expect(name: &str, folder: &Path) -> Option<u64> {
    find(&fs::read_to_string(file()).ok()?, &key(name, folder)).map(|mb| mb << 20)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_the_most_and_forgets_slowly() {
        let (a, b) = (key("cargo test", Path::new("/a")), key("cargo test", Path::new("/b")));
        let mut text = learned("", &a, 1000);
        text = learned(&text, &b, 50);
        assert_eq!((find(&text, &a), find(&text, &b), find(&text, "x")), (Some(1000), Some(50), None));
        assert_eq!(find(&learned(&text, &a, 3000), &a), Some(3000));
        assert_eq!(find(&learned(&text, &a, 200), &a), Some(600));
        for n in 0..300 {
            text = learned(&text, &format!("/x\tmake{n}"), n);
        }
        assert_eq!((text.lines().count(), find(&text, "/x\tmake299"), find(&text, &a)), (MOST, Some(299), None));
        assert_eq!(find("broken\n\t\n12", &a), None);
    }
}
