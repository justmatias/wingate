// Based on bin/heavy in https://github.com/LautaroAcosta/heavy-gate
// Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

use std::fs;
use std::path::Path;

use serde_json::Value;

/// `EX_TEMPFAIL` in Unix: try again later.
pub const CUT_SHORT_EXIT_CODE: u32 = 75;

#[derive(Debug, PartialEq, Eq)]
pub struct Kill {
    pub process_id: u64,
    pub commit_mb: u64,
}

pub fn name_job(wingate_process_id: u32) -> String {
    format!("wingate-job-{wingate_process_id}")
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
        .map(|entry| Kill {
            process_id: entry["process_id"].as_u64().unwrap_or_default(),
            commit_mb: entry["commit_mb"].as_u64().unwrap_or_default(),
        })
}
