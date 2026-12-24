// Based on bin/heavy-hook in https://github.com/LautaroAcosta/heavy-gate
// Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

use std::env;
use std::path::{self, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use super::classify::is_heavy;
use super::rules::{may_match_claude_rule, may_match_codex_rule, may_match_gemini_rule};
use super::safety::has_only_known_parts;
use crate::shared::Shell;
use crate::shared::encoding::{AUTOMATIC_SHELL, LONGEST_COMMAND_LINE, encode_command, measure};
use crate::shared::programs::find_program;
use crate::shared::state::{append_log, find_home};

static BYPASS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\bWINGATE_BYPASS\s*=\s*(?:1|'1'|"1")"#).expect("the pattern is valid")
});
const CONTEXT: &str = "\
    This heavy command runs through the `wingate` queue. If it takes a while to start, it is \
    waiting for its turn or for free memory: do not cancel or retry it (`wingate status` shows \
    the line). If the output says that wingate-guard killed a process, the run was cut short: \
    with exit code 75, retry it later instead of treating it as a test failure; with exit code \
    0, check that the output is complete.";
const ADVICE: &str = "\
    This command has a heavy part, but did not wait in the `wingate` queue, because it also \
    does other things, or uses shell syntax such as variables or file redirection. Next time, \
    run the heavy part as a simple command of its own, so that it waits its turn.";
// PowerShell turns exit code 7 into 1 unless told to exit with it. In Bash, the variable
// is empty, and a bare `exit` keeps the last exit code.
const KEEP_EXIT_CODE: &str = "; exit $LASTEXITCODE";

pub fn answer_claude(event: &Value) -> Option<Value> {
    let shell = match event["tool_name"].as_str()? {
        "Bash" => Shell::Bash,
        "PowerShell" => Shell::PowerShell,
        _ => return None,
    };
    let (input, command) = read_input(event)?;
    if !should_queue(command, &[shell]) {
        return None;
    }
    if !has_only_known_parts(command) {
        return Some(advise(command));
    }
    if may_match_claude_rule(command, shell, &read_folder(event)) {
        log_command("left_to_agent_rules", command);
        return None;
    }
    let input = rewrite(input, command, shell.name(), "")?;
    Some(json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "updatedInput": input,
            "additionalContext": CONTEXT,
        }
    }))
}

pub fn answer_codex(event: &Value) -> Option<Value> {
    // Codex reports every shell as "Bash", so `wingate` finds out which one called it.
    if event["tool_name"] != "Bash" {
        return None;
    }
    let (input, command) = read_input(event)?;
    if !should_queue(command, &Shell::ALL) {
        return None;
    }
    if !has_only_known_parts(command) {
        return Some(advise(command));
    }
    if may_match_codex_rule(command, &read_folder(event)) {
        log_command("left_to_agent_rules", command);
        return None;
    }
    let input = rewrite(input, command, AUTOMATIC_SHELL, KEEP_EXIT_CODE)?;
    Some(json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            // Codex rejects a rewrite without it. It does not skip Codex's approvals.
            "permissionDecision": "allow",
            "updatedInput": input,
            "additionalContext": CONTEXT,
        }
    }))
}

pub fn answer_gemini(event: &Value) -> Option<Value> {
    if event["tool_name"] != "run_shell_command" {
        return None;
    }
    let (input, command) = read_input(event)?;
    if event["hook_event_name"] == "AfterTool" {
        return answer_gemini_after(command);
    }
    if !should_queue(command, &[Shell::PowerShell]) {
        return None;
    }
    if !has_only_known_parts(command) {
        log_command("left_to_agent", command);
        return None;
    }
    let mut folder = read_folder(event);
    if let Some(inner) = input.get("dir_path").and_then(Value::as_str) {
        folder = path::absolute(folder.join(inner)).unwrap_or(folder);
    }
    if may_match_gemini_rule(command, &folder) {
        log_command("left_to_agent_rules", command);
        return None;
    }
    let input = rewrite(input, command, Shell::PowerShell.name(), KEEP_EXIT_CODE)?;
    Some(json!({
        "hookSpecificOutput": {"hookEventName": "BeforeTool", "tool_input": input}
    }))
}

/// Gemini takes advice only after the command has run.
fn answer_gemini_after(command: &str) -> Option<Value> {
    let context = if command.starts_with("wingate --shell ") && command.ends_with(" [queued]") {
        CONTEXT
    } else if should_queue(command, &[Shell::PowerShell]) && !has_only_known_parts(command) {
        ADVICE
    } else {
        return None;
    };
    Some(json!({
        "hookSpecificOutput": {"hookEventName": "AfterTool", "additionalContext": context}
    }))
}

fn read_input(event: &Value) -> Option<(&Map<String, Value>, &str)> {
    let input = event["tool_input"].as_object()?;
    Some((input, input.get("command")?.as_str()?))
}

fn read_folder(event: &Value) -> PathBuf {
    match event["cwd"].as_str() {
        Some(folder) if !folder.is_empty() => PathBuf::from(folder),
        _ => env::current_dir().unwrap_or_default(),
    }
}

fn should_queue(command: &str, shells: &[Shell]) -> bool {
    !env::var("WINGATE_DISABLE").is_ok_and(|value| value == "1")
        && shells.iter().any(|shell| is_heavy(command, *shell))
        && !BYPASS.is_match(command)
        // Without `wingate` on PATH, the rewritten command would fail.
        && find_program("wingate").is_some()
}

/// Encode the command, and repeat it in a comment that people can read. Returns `None`
/// when the result is too long.
///
/// The comment has its own ending, so that a rule such as `Bash(* --version)` does not
/// match it.
fn rewrite(
    input: &Map<String, Value>,
    command: &str,
    shell_name: &str,
    ending: &str,
) -> Option<Map<String, Value>> {
    let readable = command.trim().replace('\r', "").replace('\n', "\\n");
    let encoded = encode_command(command);
    let rewritten =
        format!("wingate --shell {shell_name} --encoded {encoded}{ending} # {readable} [queued]");
    if measure(&rewritten) > LONGEST_COMMAND_LINE {
        return None;
    }
    let mut input = input.clone();
    input.insert("command".into(), rewritten.into());
    Some(input)
}

fn advise(command: &str) -> Value {
    log_command("left_to_agent", command);
    json!({
        "hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": ADVICE}
    })
}

fn log_command(event: &str, command: &str) {
    append_log(
        &find_home().join("log.jsonl"),
        event,
        json!({"command": command}),
    );
}
