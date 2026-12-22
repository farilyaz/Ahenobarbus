//! Adds `aheno hook` to the settings of Claude Code and Codex, and takes it out again.
use serde_json::{json, Map, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

/// Settings files of the agents that are installed here.
pub fn files(home: &Path) -> Vec<PathBuf> {
    [(".claude", "settings.json"), (".codex", "hooks.json")]
        .iter()
        .filter(|(folder, _)| home.join(folder).is_dir())
        .map(|(folder, file)| home.join(folder).join(file))
        .collect()
}

fn ours(hook: &Value) -> bool {
    hook["command"].as_str().is_some_and(|c| c.contains("aheno") && c.ends_with(" hook"))
}

fn without(mut settings: Value) -> Value {
    let Some(events) = settings.get_mut("hooks").and_then(Value::as_object_mut) else { return settings };
    let Some(groups) = events.get_mut("PreToolUse").and_then(Value::as_array_mut) else { return settings };
    let before = groups.len();
    groups.retain_mut(|g| {
        let Some(hooks) = g.get_mut("hooks").and_then(Value::as_array_mut) else { return true };
        let had = hooks.len();
        hooks.retain(|h| !ours(h));
        hooks.len() == had || !hooks.is_empty()
    });
    // Clean up only what we emptied ourselves.
    if groups.is_empty() && before > 0 {
        events.shift_remove("PreToolUse");
        if events.is_empty() {
            settings.as_object_mut().map(|s| s.shift_remove("hooks"));
        }
    }
    settings
}

fn with(settings: Value, program: &str) -> Option<Value> {
    let mut settings = without(settings);
    let events = settings.as_object_mut()?.entry("hooks").or_insert_with(|| json!({})).as_object_mut()?;
    let groups = events.entry("PreToolUse").or_insert_with(|| json!([])).as_array_mut()?;
    let command = format!("'{}' hook", program.replace('\'', r"'\''"));
    let hook = json!({ "type": "command", "command": command, "timeout": 330, "statusMessage": "Checking for room on this Mac" });
    groups.push(json!({ "matcher": "Bash|Agent|Task|spawn_agent", "hooks": [hook] }));
    Some(settings)
}

fn read(path: &Path) -> io::Result<Value> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Value::Object(Map::new())),
        Err(e) => Err(e),
        Ok(text) if text.trim().is_empty() => Ok(Value::Object(Map::new())),
        Ok(text) => serde_json::from_str(&text).map_err(|e| odd(path, &e.to_string())),
    }
}

fn odd(path: &Path, why: &str) -> io::Error {
    io::Error::other(format!("left {} alone, it has an unexpected format: {why}", path.display()))
}

/// Replaces the file in one step, so a crash cannot leave half of it.
fn write(path: &Path, settings: &Value) -> io::Result<()> {
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.into());
    let new = real.with_extension("aheno-new");
    fs::write(&new, serde_json::to_string_pretty(settings)? + "\n")?;
    if let Ok(old) = fs::metadata(&real) {
        fs::set_permissions(&new, old.permissions())?;
    }
    fs::rename(new, real)
}

pub fn add(path: &Path, program: &str) -> io::Result<()> {
    let new = with(read(path)?, program).ok_or_else(|| odd(path, "hooks are not a list"))?;
    write(path, &new)
}

/// Returns whether there was something to take out.
pub fn remove(path: &Path) -> io::Result<bool> {
    let old = read(path)?;
    let new = without(old.clone());
    if new == old {
        return Ok(false);
    }
    if new.as_object().is_some_and(Map::is_empty) {
        fs::remove_file(path)?;
    } else {
        write(path, &new)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_settings_survive_and_ours_leave_no_trace() {
        let theirs = json!({ "matcher": "Bash", "hooks": [{ "type": "command", "command": "their-check hook" }] });
        for old in [
            json!({}),
            json!({ "model": "opus", "hooks": { "Stop": [] } }),
            json!({ "z": 1, "hooks": { "PreToolUse": [theirs] }, "a": 2 }),
            json!({ "hooks": { "PreToolUse": [] } }),
        ] {
            let new = with(old.clone(), "/a b/aheno").unwrap();
            assert_eq!(new["hooks"]["PreToolUse"].as_array().unwrap().iter().filter(|g| ours(&g["hooks"][0])).count(), 1);
            assert_eq!(with(new.clone(), "/a b/aheno").unwrap(), new, "adding twice changes nothing");
            let back = without(new);
            if old["hooks"]["PreToolUse"] != json!([]) {
                assert_eq!(back.to_string(), old.to_string());
            }
        }
        assert!(with(json!({ "hooks": "?" }), "x").is_none() && with(json!([]), "x").is_none());
    }
}
