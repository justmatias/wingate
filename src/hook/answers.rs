// Based on bin/heavy-hook in https://github.com/LautaroAcosta/heavy-gate
// Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

use std::env;
use std::process;
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Value, json};

use super::classify::{is_endless, is_heavy};
use crate::shared::Shell;
use crate::shared::kills::find_kill_in_hold;
use crate::shared::programs::find_program;
use crate::shared::state::{append_log, find_home};

/// What goes before a heavy command. Agents check each part of a command against their
/// rules, so they still see all of it, and this part does nothing but wait.
const PREFIX: &str = "wingate hold ";
static BYPASS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\bWINGATE_BYPASS\s*=\s*(?:1|'1'|"1")"#).expect("the pattern is valid")
});
// PowerShell accepts these only at the start of a command.
static MUST_COME_FIRST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*(param\s*\(|using\s)").expect("the pattern is valid"));
const CONTEXT: &str = "\
    This heavy command runs through the `wingate` queue. If it takes a while to start, it is \
    waiting for its turn or for free memory: do not cancel or retry it (`wingate status` shows \
    the line). If memory runs out, wingate-guard may stop it, and you will be told.";
const ADVICE: &str = "\
    This command has a heavy part, but did not wait in the `wingate` queue, because it also \
    runs something that may not end by itself, such as a server, a watcher or `cargo run`, which \
    would keep its place forever. Next time, run the heavy part as a command of its own, so that \
    it waits its turn.";

/// What to do with a command.
enum Decision {
    Ignore,
    Queue(String),
    Advise,
}

fn decide(command: &str, shells: &[Shell]) -> Decision {
    if env::var("WINGATE_DISABLE").is_ok_and(|value| value == "1")
        || !shells.iter().any(|shell| is_heavy(command, *shell))
        || BYPASS.is_match(command)
        // Without `wingate` on PATH, the prefix would fail.
        || find_program("wingate").is_none()
    {
        return Decision::Ignore;
    }
    let must_come_first = shells.contains(&Shell::PowerShell) && MUST_COME_FIRST.is_match(command);
    if must_come_first || shells.iter().any(|shell| is_endless(command, *shell)) {
        return Decision::Advise;
    }
    Decision::Queue(format!("{PREFIX}{}; {command}", make_id()))
}

/// Make an ID that tells this command from others that run at the same time.
fn make_id() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |now| now.subsec_nanos());
    format!("{:08x}", now ^ process::id().rotate_left(16))
}

/// After a command that waited in line, say whether the guard cut it short.
fn describe_kill(command: &str) -> Option<String> {
    let (id, _) = command.strip_prefix(PREFIX)?.split_once(';')?;
    let kill = find_kill_in_hold(&find_home().join("guard.jsonl"), id)?;
    Some(format!(
        "wingate-guard killed process {} ({} MB) in this command, because the PC was almost out of \
         memory. If the command failed, that is not a test failure. If it did not, some output may \
         be missing. Retry it later, before changing any code or tests (see: wingate status). \
         Using fewer workers also helps.",
        kill.process_id, kill.commit_mb
    ))
}

/// Answer the event that Claude and Codex send after a command.
fn answer_after(event_name: &str, command: &str) -> Option<Value> {
    let context = describe_kill(command)?;
    Some(json!({
        "hookSpecificOutput": {"hookEventName": event_name, "additionalContext": context}
    }))
}

pub fn answer_claude(event: &Value) -> Option<Value> {
    let shell = match event["tool_name"].as_str()? {
        "Bash" => Shell::Bash,
        "PowerShell" => Shell::PowerShell,
        _ => return None,
    };
    let (input, command) = read_input(event)?;
    if let Some(name @ ("PostToolUse" | "PostToolUseFailure")) = event["hook_event_name"].as_str() {
        return answer_after(name, command);
    }
    match decide(command, &[shell]) {
        Decision::Ignore => None,
        Decision::Advise => Some(advise(command)),
        Decision::Queue(queued) => Some(json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "updatedInput": replace_command(input, &queued),
                "additionalContext": CONTEXT,
            }
        })),
    }
}

pub fn answer_codex(event: &Value) -> Option<Value> {
    // Codex reports every shell as "Bash".
    if event["tool_name"] != "Bash" {
        return None;
    }
    let (input, command) = read_input(event)?;
    if event["hook_event_name"] == "PostToolUse" {
        return answer_after("PostToolUse", command);
    }
    match decide(command, &Shell::ALL) {
        Decision::Ignore => None,
        Decision::Advise => Some(advise(command)),
        Decision::Queue(queued) => Some(json!({
            "hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                // Codex rejects a rewrite without it. It does not skip Codex's approvals.
                "permissionDecision": "allow",
                "updatedInput": replace_command(input, &queued),
                "additionalContext": CONTEXT,
            }
        })),
    }
}

pub fn answer_gemini(event: &Value) -> Option<Value> {
    if event["tool_name"] != "run_shell_command" {
        return None;
    }
    let (input, command) = read_input(event)?;
    // Gemini takes advice only after the command has run.
    if event["hook_event_name"] == "AfterTool" {
        let context = if let Some(kill) = describe_kill(command) {
            kill
        } else if command.starts_with(PREFIX) {
            CONTEXT.to_owned()
        } else if matches!(decide(command, &[Shell::PowerShell]), Decision::Advise) {
            ADVICE.to_owned()
        } else {
            return None;
        };
        return Some(json!({
            "hookSpecificOutput": {"hookEventName": "AfterTool", "additionalContext": context}
        }));
    }
    match decide(command, &[Shell::PowerShell]) {
        Decision::Ignore => None,
        Decision::Advise => {
            log_advice(command);
            None
        }
        Decision::Queue(queued) => Some(json!({
            "hookSpecificOutput": {
                "hookEventName": "BeforeTool",
                "tool_input": replace_command(input, &queued),
            }
        })),
    }
}

fn read_input(event: &Value) -> Option<(&Map<String, Value>, &str)> {
    let input = event["tool_input"].as_object()?;
    Some((input, input.get("command")?.as_str()?))
}

fn replace_command(input: &Map<String, Value>, command: &str) -> Map<String, Value> {
    let mut input = input.clone();
    input.insert("command".into(), command.into());
    input
}

fn advise(command: &str) -> Value {
    log_advice(command);
    json!({
        "hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": ADVICE}
    })
}

fn log_advice(command: &str) {
    let log = find_home().join("log.jsonl");
    append_log(&log, "left_to_agent", json!({"command": command}));
}
