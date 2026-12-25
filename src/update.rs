//! `aheno update`: gets a newer version, only when you ask for it. Nothing else here
//! ever goes online.
use std::{
    env, io,
    path::Path,
    process::{Command, Stdio},
};

const RELEASES: &str = "https://github.com/farilyaz/ahenobarbus/releases";
const LATEST: &str = "https://github.com/farilyaz/ahenobarbus/releases/latest";
/// Our own copy, so that no script from the internet runs. It checks what it downloads.
const INSTALLER: &str = include_str!("../install.sh");

fn parse(version: &str) -> Option<Vec<u32>> {
    let parts: Option<Vec<u32>> = version.trim().trim_start_matches('v').split('.').map(|n| n.parse().ok()).collect();
    parts.filter(|p| p.len() == 3)
}

/// GitHub answers with the address of the newest release, which ends in its version.
fn latest() -> io::Result<String> {
    if let Some(v) = env::var("AHENO_TEST_LATEST").ok().filter(|_| cfg!(debug_assertions)) {
        return Ok(v);
    }
    let out = Command::new("/usr/bin/curl")
        .args(["-fsSI", "--max-time", "20", "-o", "/dev/null", "-w", "%{redirect_url}", LATEST])
        .stderr(Stdio::null())
        .output()?;
    let address = String::from_utf8_lossy(&out.stdout).into_owned();
    match address.rsplit_once("/tag/v") {
        Some((_, version)) if out.status.success() => Ok(version.trim().into()),
        _ => Err(io::Error::other("could not reach GitHub. Nothing was changed, try again later")),
    }
}

/// Homebrew keeps its own books, so it has to do it: `<prefix>/Cellar/aheno/0.3.0/bin/aheno`.
fn homebrew(program: &Path) -> Option<std::path::PathBuf> {
    program.ancestors().find(|p| p.ends_with("Cellar")).and_then(Path::parent).map(|prefix| prefix.join("bin/brew"))
}

pub fn run() -> io::Result<()> {
    let program = crate::login::program()?.canonicalize()?;
    let mine = env!("CARGO_PKG_VERSION");
    let newest = latest()?;
    let strange = || io::Error::other(format!("GitHub answered with a strange version: {newest}"));
    if parse(&newest).ok_or_else(strange)? <= parse(mine).expect("ours is valid") {
        println!("aheno {mine} is the newest version.");
        return Ok(());
    }
    println!("Updating aheno {mine} to {newest}...");
    let done = match homebrew(&program) {
        Some(brew) => Command::new(brew).args(["upgrade", "farilyaz/tap/aheno"]).status()?.success(),
        // Without a terminal it asks nothing. What was on stays on, and what was off stays off.
        None => Command::new("/bin/sh")
            .args(["-c", INSTALLER])
            .env("AHENO_FROM", env::var("AHENO_FROM").unwrap_or(format!("{RELEASES}/download/v{newest}")))
            .env("AHENO_DIR", program.parent().expect("is in a folder"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .status()?
            .success(),
    };
    // GitHub's link to the newest files can lag behind for a while, so look at what is there now.
    let is_new =
        || Command::new(&program).arg("--version").output().is_ok_and(|o| o.stdout.ends_with(format!(" {newest}\n").as_bytes()));
    if !done || (homebrew(&program).is_none() && !is_new()) {
        return Err(io::Error::other("the update did not work. You still have the version you had"));
    }
    println!("Done. Your settings are the same. What is new: {LATEST}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_numbers_and_not_text() {
        assert!(parse("0.10.0") > parse("0.9.9") && parse("v1.0.0") > parse("0.99.0"));
        assert!(["", "1.2", "latest", "1.2.x"].iter().all(|v| parse(v).is_none()));
    }
    #[test]
    fn finds_the_homebrew_that_installed_us() {
        let brew = homebrew(Path::new("/opt/homebrew/Cellar/aheno/0.3.0/bin/aheno")).unwrap();
        assert_eq!(brew, Path::new("/opt/homebrew/bin/brew"));
        assert!(homebrew(Path::new("/Users/me/.local/bin/aheno")).is_none());
    }
}
