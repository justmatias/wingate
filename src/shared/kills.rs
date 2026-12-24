// Based on bin/heavy in https://github.com/LautaroAcosta/heavy-gate
// Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{self, Path};

use serde_json::Value;

use super::win32::{OpenedProcess, list_processes};

/// `EX_TEMPFAIL` in Unix: try again later.
pub const CUT_SHORT_EXIT_CODE: u32 = 75;

#[derive(Debug, PartialEq, Eq)]
pub struct Kill {
    pub process_id: u64,
    pub commit_mb: u64,
}

/// Name the job of a queued command after its queue and its `wingate` process.
///
/// Without the queue, a command inside the queue of another folder would look like it
/// has a slot in this one. The tests of Wingate run like that.
pub fn name_job(home: &Path, wingate_process_id: u32) -> String {
    let home = path::absolute(home).unwrap_or_else(|_| home.to_path_buf());
    let mut hasher = DefaultHasher::new();
    home.to_string_lossy().to_lowercase().hash(&mut hasher);
    format!("wingate-job-{:016x}-{wingate_process_id}", hasher.finish())
}

/// The option of the `wingate` that keeps a slot for `wingate hold <id>`.
pub const KEEP_OPTION: &str = "--keep-slot-for";

/// Find the `wingate` that queued the command of a process, in the queue of `home`.
pub fn find_queue_process(process: &OpenedProcess, home: &Path) -> Option<u32> {
    // A job is named after its `wingate` process, so try every running process.
    list_processes()
        .ok()?
        .iter()
        .map(|entry| entry.process_id)
        .find(|id| process.is_in_job(&name_job(home, *id)).unwrap_or(false))
}

/// Read the ID that a `wingate` keeps a slot for.
pub fn read_hold_id(wingate_process_id: u32) -> Option<String> {
    let process = OpenedProcess::open(wingate_process_id).ok()?;
    let command_line = process.read_command_line().ok()?;
    let (_, rest) = command_line.split_once(KEEP_OPTION)?;
    Some(rest.split_whitespace().next()?.to_owned())
}

/// Find what the guard stopped in the command that started with `wingate hold <id>`.
pub fn find_kill_in_hold(guard_log: &Path, id: &str) -> Option<Kill> {
    let log = fs::read_to_string(guard_log).ok()?;
    log.lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|entry| entry["event"] == "kill" && entry["hold"] == id)
        .map(|entry| read_kill(&entry))
}

fn read_kill(entry: &Value) -> Kill {
    Kill {
        process_id: entry["process_id"].as_u64().unwrap_or_default(),
        commit_mb: entry["commit_mb"].as_u64().unwrap_or_default(),
    }
}

/// Find the first kill in `job` logged after `offset`.
pub fn find_kill(log: &Path, offset: u64, job: &str) -> Option<Kill> {
    let data = fs::read(log).ok()?;
    // A log that shrank was replaced, so all of it is new.
    let new_data = usize::try_from(offset)
        .ok()
        .and_then(|offset| data.get(offset..))
        .unwrap_or(&data);
    new_data
        .split(|byte| *byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .find(|entry| entry["event"] == "kill" && entry["job"] == job)
        .map(|entry| read_kill(&entry))
}
