// Based on bin/heavy-guard in https://github.com/LautaroAcosta/heavy-gate
// Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::processes::{Candidate, list_candidates, stop_candidate};
use crate::shared::state::{Settings, append_log};
use crate::shared::win32::{self, Memory};

const RECOVERY: Duration = Duration::from_secs(5);
/// How long commit must stay low. Windows makes a page file larger only when commit is
/// almost gone, and that takes a few seconds.
const COMMIT_PATIENCE: Duration = Duration::from_secs(10);
const WARN_INTERVAL: Duration = Duration::from_secs(300);
const NO_CANDIDATE_INTERVAL: Duration = Duration::from_secs(60);
const FAILURE_INTERVAL: Duration = Duration::from_secs(60);

pub struct Guard {
    home: PathBuf,
    log: PathBuf,
    commit_low_since: Option<Instant>,
    logged: HashMap<&'static str, Instant>,
}

impl Guard {
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            log: home.join("guard.jsonl"),
            commit_low_since: None,
            logged: HashMap::new(),
        }
    }

    /// Act if memory is too low. Return how long to wait before the next check.
    pub fn check(&mut self) -> Duration {
        let settings = Settings::read(&self.home);
        let result = win32::read_memory()
            .and_then(|memory| self.act(&settings, memory, Instant::now(), list_candidates));
        result.unwrap_or_else(|error| {
            // Windows may refuse requests when memory is low, which is no time to quit.
            let details = json!({"error": error.to_string()});
            self.log_sometimes("check_failed", FAILURE_INTERVAL, details);
            Duration::from_secs_f64(settings.guard_poll_s)
        })
    }

    pub fn act(
        &mut self,
        settings: &Settings,
        memory: Memory,
        now: Instant,
        find_candidates: impl Fn() -> io::Result<Vec<Candidate>>,
    ) -> io::Result<Duration> {
        let details = json!({
            "free_percent": memory.free_percent,
            "free_commit_mb": memory.free_commit_mb,
        });
        if memory.free_percent < settings.warn_below {
            self.log_sometimes("warn", WARN_INTERVAL, details.clone());
        }
        let is_commit_low = memory.free_commit_mb < settings.kill_commit_mb;
        self.commit_low_since = is_commit_low.then(|| self.commit_low_since.unwrap_or(now));
        let has_stayed_low = |since| now.duration_since(since) >= COMMIT_PATIENCE;
        if memory.free_percent < settings.kill_below
            || self.commit_low_since.is_some_and(has_stayed_low)
        {
            // Stopping a small process breaks its run without freeing enough memory.
            let has_stopped_one = find_candidates()?
                .iter()
                .filter(|candidate| candidate.commit_mb >= settings.kill_min_mb)
                .any(|candidate| {
                    stop_candidate(candidate, memory, &self.home, settings.guard_dry_run)
                });
            if has_stopped_one {
                return Ok(RECOVERY);
            }
            self.log_sometimes("no_candidate", NO_CANDIDATE_INTERVAL, details);
        }
        Ok(Duration::from_secs_f64(settings.guard_poll_s))
    }

    fn log_sometimes(&mut self, event: &'static str, interval: Duration, details: Value) {
        if self
            .logged
            .get(event)
            .is_some_and(|last| last.elapsed() < interval)
        {
            return;
        }
        self.logged.insert(event, Instant::now());
        append_log(&self.log, event, details);
    }
}
