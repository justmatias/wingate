// Based on bin/heavy-guard in https://github.com/LautaroAcosta/heavy-gate
// Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::json;

use crate::shared::kills::{CUT_SHORT_EXIT_CODE, name_job};
use crate::shared::state::append_log;
use crate::shared::win32::{self, Memory, OpenedProcess, ProcessEntry};

fn compile(pattern: &str) -> Regex {
    Regex::new(pattern).expect("the pattern is valid")
}

// Only the script that Node runs counts. A later `jest`, as in `node agent.js "fix jest"`,
// belongs to another program.
static NODE_TOOL: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"(?ix)
        [\\/]node_modules[\\/](\.bin[\\/])?
            (jest|jest-cli|jest-worker|vitest|typescript|tsc|eslint|mocha|stryker
            |@stryker-mutator|lerna|nx|pyright)([\\/.]|$)
        |(^|[\\/])(jest|vitest|tsc)(\.js)?$",
    )
});
const NODE_OPTIONS_WITH_VALUE: [&str; 9] = [
    "-r",
    "--require",
    "--import",
    "--loader",
    "--experimental-loader",
    "-C",
    "--conditions",
    "--env-file",
    "--title",
];
// Python's first argument after its flags: `-m tool`, or the tool's own script. A later
// `pytest`, as in `wingate python -m pytest`, belongs to another program.
static PYTHON_TOOL: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r#"(?ix)
        ^\s*("[^"]*"|\S+)(\s+-[bBdEiIOqsSuvR]+)*\s+
        (-m\s+(pytest|mypy|pylint)
        |"[^"]*[\\/](pytest|mypy|pylint)(\.exe)?"
        |(\S*[\\/])?(pytest|mypy|pylint)(\.exe)?)(\s|$)"#,
    )
});
static PROTECTED: LazyLock<Regex> = LazyLock::new(|| {
    compile(
        r"(?ix)
        tsserver|typingsInstaller|eslintServer|language-?server|langserver|mcp-server
        |@anthropic-ai[\\/]|@openai[\\/]codex|@google[\\/]gemini-cli
        |[\\/]\.vscode[\\/]|Microsoft\ VS\ Code|[\\/]\.cursor[\\/]|JetBrains",
    )
});

#[derive(Clone, Debug)]
pub struct Candidate {
    pub process_id: u32,
    pub creation_time: u64,
    /// What the process uses, together with all the processes it started.
    pub commit_mb: u64,
    pub command_line: String,
}

/// Programs that run tests and builds. This alone protects browsers, editors, Docker,
/// agents and `wingate`, except for parts of them that run on Node or Python.
#[derive(Clone, Copy)]
enum Runtime {
    Node,
    Python,
}

fn recognize_runtime(program: &str) -> Option<Runtime> {
    let program = program.to_ascii_lowercase();
    let name = program.strip_suffix(".exe")?;
    if matches!(name, "node" | "bun" | "deno") {
        return Some(Runtime::Node);
    }
    let version = name.strip_prefix("python")?;
    let is_version = version
        .chars()
        .all(|next| next.is_ascii_digit() || next == '.');
    is_version.then_some(Runtime::Python)
}

pub fn is_stoppable(program: &str, command_line: &str) -> bool {
    let is_tool = match recognize_runtime(program) {
        Some(Runtime::Node) => {
            find_node_script(command_line).is_some_and(|script| NODE_TOOL.is_match(&script))
        }
        Some(Runtime::Python) => PYTHON_TOOL.is_match(command_line),
        None => false,
    };
    is_tool && !PROTECTED.is_match(command_line)
}

/// Find the script in `node [options] script [arguments]`.
fn find_node_script(command_line: &str) -> Option<String> {
    let mut words = split_words(command_line).into_iter().skip(1);
    while let Some(word) = words.next() {
        if NODE_OPTIONS_WITH_VALUE.contains(&word.as_str()) {
            words.next();
        } else if !word.starts_with('-') {
            return Some(word);
        }
    }
    None
}

fn split_words(command_line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = None;
    let mut is_quoted = false;
    for character in command_line.chars() {
        if character == '"' {
            is_quoted = !is_quoted;
            word.get_or_insert_with(String::new);
        } else if character.is_whitespace() && !is_quoted {
            words.extend(word.take());
        } else {
            word.get_or_insert_with(String::new).push(character);
        }
    }
    words.extend(word);
    words
}

/// This user's test and build processes, biggest first.
pub fn list_candidates() -> io::Result<Vec<Candidate>> {
    let processes = win32::list_processes()?;
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for entry in &processes {
        let siblings = children.entry(entry.parent_process_id).or_default();
        siblings.push(entry.process_id);
    }
    let mut candidates: Vec<Candidate> = processes
        .iter()
        .filter(|entry| recognize_runtime(&entry.name).is_some())
        // One that cannot be read has ended, or belongs to another user.
        .filter_map(|entry| read_candidate(entry, &children).ok().flatten())
        .collect();
    candidates.sort_by_key(|candidate| Reverse(candidate.commit_mb));
    Ok(candidates)
}

fn read_candidate(
    entry: &ProcessEntry,
    children: &HashMap<u32, Vec<u32>>,
) -> io::Result<Option<Candidate>> {
    let process = OpenedProcess::open(entry.process_id)?;
    let command_line = process.read_command_line()?;
    if !is_stoppable(&entry.name, &command_line) || !process.has_current_user()? {
        return Ok(None);
    }
    Ok(Some(Candidate {
        process_id: entry.process_id,
        creation_time: process.read_creation_time()?,
        commit_mb: read_tree_commit(&process, entry.process_id, children)? >> 20,
        command_line,
    }))
}

/// Add up what a process and all the processes it started use, in bytes.
fn read_tree_commit(
    root: &OpenedProcess,
    root_id: u32,
    children: &HashMap<u32, Vec<u32>>,
) -> io::Result<u64> {
    let mut total = root.read_commit_bytes()?;
    let mut seen = HashSet::from([root_id]);
    let mut parents = vec![(root_id, root.read_creation_time()?)];
    while let Some((parent_id, parent_time)) = parents.pop() {
        for child_id in children.get(&parent_id).into_iter().flatten() {
            let Ok(child) = OpenedProcess::open(*child_id) else {
                continue;
            };
            let (Ok(time), Ok(commit)) = (child.read_creation_time(), child.read_commit_bytes())
            else {
                continue;
            };
            // An older child belongs to another process, which had the same ID before.
            if time >= parent_time && seen.insert(*child_id) {
                total += commit;
                parents.push((*child_id, time));
            }
        }
    }
    Ok(total)
}

/// Stop the candidate, unless Windows gave its ID to another process.
pub fn stop_candidate(candidate: &Candidate, memory: Memory, log: &Path, dry_run: bool) -> bool {
    let stop = || {
        let process = OpenedProcess::open_for_stopping(candidate.process_id)?;
        if process.read_creation_time()? != candidate.creation_time {
            return Ok(false);
        }
        let command: String = candidate.command_line.chars().take(300).collect();
        append_log(
            log,
            if dry_run { "dry_run" } else { "kill" },
            json!({
                "process_id": candidate.process_id,
                "job": find_job(&process),
                "commit_mb": candidate.commit_mb,
                "command": command,
                "free_percent": memory.free_percent,
                "free_commit_mb": memory.free_commit_mb,
            }),
        );
        if !dry_run {
            process.stop(CUT_SHORT_EXIT_CODE)?;
        }
        Ok(true)
    };
    stop().unwrap_or_else(|error: io::Error| {
        let details = json!({"process_id": candidate.process_id, "error": error.to_string()});
        append_log(log, "kill_failed", details);
        false
    })
}

/// Find the queued command that a process belongs to. The process must be stopped even
/// if this fails.
fn find_job(process: &OpenedProcess) -> Option<String> {
    // A job is named after its `wingate` process, so try every running process.
    win32::list_processes()
        .ok()?
        .iter()
        .map(|entry| name_job(entry.process_id))
        .find(|job| process.is_in_job(job).unwrap_or(false))
}
