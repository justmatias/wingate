use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process;

use serde_json::{Map, Value, json};

use super::programs::{find_user_folder, read_variable};
use super::win32;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub slots: u64,
    pub min_free: u64,
    pub min_commit_mb: u64,
    pub warn_below: u64,
    pub kill_below: u64,
    pub kill_commit_mb: u64,
    pub kill_min_mb: u64,
    pub poll_s: f64,
    pub guard_poll_s: f64,
    pub guard_dry_run: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            slots: 2,
            min_free: 20,
            min_commit_mb: 1500,
            warn_below: 18,
            kill_below: 10,
            kill_commit_mb: 128,
            kill_min_mb: 200,
            poll_s: 1.0,
            guard_poll_s: 2.0,
            guard_dry_run: false,
        }
    }
}

impl Settings {
    /// Read the settings. A value that makes no sense falls back to its default.
    pub fn read(home: &Path) -> Self {
        let data = read_json(&home.join("config.json"));
        let default = Self::default();
        let count = |name: &str, lowest: u64, default: u64| {
            let value = data.get(name).and_then(Value::as_u64);
            value.filter(|value| *value >= lowest).unwrap_or(default)
        };
        let seconds = |name: &str, default: f64| {
            let value = data.get(name).and_then(Value::as_f64);
            value
                .filter(|value| *value > 0.0 && *value <= 3600.0)
                .unwrap_or(default)
        };
        Self {
            slots: count("slots", 1, default.slots),
            min_free: count("min_free", 0, default.min_free),
            min_commit_mb: count("min_commit_mb", 0, default.min_commit_mb),
            warn_below: count("warn_below", 0, default.warn_below),
            kill_below: count("kill_below", 0, default.kill_below),
            kill_commit_mb: count("kill_commit_mb", 0, default.kill_commit_mb),
            kill_min_mb: count("kill_min_mb", 0, default.kill_min_mb),
            poll_s: seconds("poll_s", default.poll_s),
            guard_poll_s: seconds("guard_poll_s", default.guard_poll_s),
            guard_dry_run: data
                .get("guard_dry_run")
                .and_then(Value::as_bool)
                .unwrap_or(default.guard_dry_run),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "slots": self.slots,
            "min_free": self.min_free,
            "min_commit_mb": self.min_commit_mb,
            "warn_below": self.warn_below,
            "kill_below": self.kill_below,
            "kill_commit_mb": self.kill_commit_mb,
            "kill_min_mb": self.kill_min_mb,
            "poll_s": self.poll_s,
            "guard_poll_s": self.guard_poll_s,
            "guard_dry_run": self.guard_dry_run,
        })
    }
}

pub fn find_home() -> PathBuf {
    read_variable("WINGATE_HOME").map_or_else(|| find_user_folder().join(".wingate"), PathBuf::from)
}

/// Read a text file, without the mark that some Windows programs put at its start.
pub fn read_text(path: &Path) -> io::Result<String> {
    let text = fs::read_to_string(path)?;
    Ok(match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_owned(),
        None => text,
    })
}

/// Read a JSON object. A missing or broken file reads as an empty one.
pub fn read_json(path: &Path) -> Map<String, Value> {
    let value = read_text(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    match value {
        Some(Value::Object(data)) => data,
        _ => Map::new(),
    }
}

/// Write JSON that stays readable whatever the console's encoding.
pub fn to_ascii_json(value: &Value) -> String {
    let mut text = String::new();
    for character in value.to_string().chars() {
        if character.is_ascii() {
            text.push(character);
            continue;
        }
        for unit in character.encode_utf16(&mut [0; 2]) {
            let _ = write!(text, "\\u{unit:04x}");
        }
    }
    text
}

/// Add one line to a log. A sandbox may forbid that, which is not an error.
pub fn append_log(path: &Path, event: &str, details: Value) {
    let mut entry = Map::new();
    entry.insert("ts".into(), win32::format_local_time().into());
    entry.insert("event".into(), event.into());
    entry.insert("pid".into(), process::id().into());
    if let Value::Object(details) = details {
        entry.extend(details);
    }
    let line = to_ascii_json(&Value::Object(entry)) + "\n";
    // One write to a file that is open only for appending: programs that log at the
    // same time cannot overwrite each other.
    let _ = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .and_then(|mut file| file.write_all(line.as_bytes()));
}
