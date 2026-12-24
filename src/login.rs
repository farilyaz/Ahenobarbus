//! Start at login, using a standard macOS LaunchAgent.
use std::{env, fs, io, path::PathBuf, process::Command};

pub const LABEL: &str = "io.github.farilyaz.ahenobarbus";

fn file() -> PathBuf {
    PathBuf::from(env::var_os("HOME").unwrap_or_default()).join(format!("Library/LaunchAgents/{LABEL}.plist"))
}

fn plist(program: &str, flags: &[String]) -> String {
    let program = program.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let extra: String = flags.iter().map(|f| format!("<string>{f}</string>")).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key><array><string>{program}</string><string>guard</string>{extra}</array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>ThrottleInterval</key><integer>30</integer>
  <key>ProcessType</key><string>Interactive</string>
</dict></plist>
"#
    )
}

/// Is it installed, and does it do more than watch?
pub fn acts() -> bool {
    fs::read_to_string(file()).is_ok_and(|text| text.contains("<string>--enforce</string>"))
}

/// Tests must never turn on a real guard. Only a debug build lets them pretend.
fn launchctl(args: &[&str]) -> bool {
    let program = env::var("AHENO_TEST_LAUNCHCTL").ok().filter(|_| cfg!(debug_assertions));
    Command::new(program.as_deref().unwrap_or("/bin/launchctl")).args(args).output().is_ok_and(|o| o.status.success())
}

fn domain() -> String {
    format!("gui/{}", unsafe { libc::getuid() })
}

/// Where we are installed. A copy in a build folder may disappear at any time.
pub fn program() -> io::Result<PathBuf> {
    let program = env::current_exe()?;
    if program.components().any(|c| c.as_os_str() == "target") {
        return Err(io::Error::other("install the program first: cargo install --path ."));
    }
    Ok(program)
}

pub fn install(flags: &[String]) -> io::Result<()> {
    let program = program()?;
    let path = file();
    fs::create_dir_all(path.parent().expect("has a folder"))?;
    launchctl(&["bootout", &format!("{}/{LABEL}", domain())]);
    fs::write(&path, plist(&program.to_string_lossy(), flags))?;
    if !launchctl(&["bootstrap", &domain(), &path.to_string_lossy()]) {
        fs::remove_file(&path)?;
        return Err(io::Error::other("macOS refused to start it. Is another guard already running?"));
    }
    Ok(())
}

pub fn uninstall() -> io::Result<bool> {
    launchctl(&["bootout", &format!("{}/{LABEL}", domain())]);
    match fs::remove_file(file()) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn macos_accepts_the_login_file() {
        let path = std::env::temp_dir().join(format!("aheno-{}.plist", std::process::id()));
        std::fs::write(&path, super::plist("/a & b/<aheno>", &["--enforce".into(), "--cpu-cap".into(), "80".into()])).unwrap();
        let ok = std::process::Command::new("plutil").arg("-lint").arg(&path).output().unwrap().status.success();
        std::fs::remove_file(path).unwrap();
        assert!(ok);
    }
}
