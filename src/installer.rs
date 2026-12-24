//! `wingate-setup`: what the install scripts cannot do well in PowerShell.

use std::env;
use std::error::Error;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::shared::show;
use crate::shared::state::{Settings, read_text};

const USAGE: &str = "\
Changes settings files for the install scripts.

wingate-setup add-settings <file>
wingate-setup add-hook <claude|codex|gemini> <file> <wingate-hook.exe>
wingate-setup remove-hook <file>
";
const HOOK_PROGRAM: &str = "wingate-hook.exe";
const HOOK_EVENTS: [&str; 5] = [
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "BeforeTool",
    "AfterTool",
];
/// Claude asks about each part of a command. This part runs nothing.
const CLAUDE_RULES: [&str; 2] = ["Bash(wingate hold:*)", "PowerShell(wingate hold:*)"];
const OLD_KILL_COMMIT_MB: u64 = 512;
const TIMEOUT_S: u32 = 10;
const TIMEOUT_MS: u32 = 10_000;

type SetupResult<T> = Result<T, Box<dyn Error>>;

/// Run the program and return its exit code.
pub fn main() -> i32 {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let (path, result) = match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["add-settings", path] => (path, add_settings(Path::new(path))),
        [
            "add-hook",
            agent @ ("claude" | "codex" | "gemini"),
            path,
            program,
        ] => (path, add_hook(Path::new(path), agent, program)),
        ["remove-hook", path] => (path, remove_hook(Path::new(path))),
        _ => {
            show(USAGE);
            return 2;
        }
    };
    match result {
        Ok(is_changed) => {
            let outcome = if is_changed {
                "updated"
            } else {
                "already right"
            };
            show(&format!("{outcome}: {path}\n"));
            0
        }
        Err(error) => {
            show(&format!("{path} was not changed: {error}\n"));
            1
        }
    }
}

/// Write the default settings. If the user already has some, keep them.
fn add_settings(path: &Path) -> SetupResult<bool> {
    let default = Settings::default().to_json();
    if !path.exists() {
        write(path, &default)?;
        return Ok(true);
    }
    let before = read(path)?;
    let mut settings = before.clone();
    // Up to version 0.3, the installer wrote this default to the file.
    if settings["kill_commit_mb"] == OLD_KILL_COMMIT_MB {
        settings["kill_commit_mb"] = default["kill_commit_mb"].clone();
    }
    write_change(path, &before, &settings)
}

/// Add our hook, replacing an older one. Return whether the file changed.
fn add_hook(path: &Path, agent: &str, program: &str) -> SetupResult<bool> {
    let before = read(path)?;
    let mut settings = before.clone();
    let hooks = read_hooks(&mut settings)?;
    for (event_name, group) in build_events(agent, program) {
        let groups = hooks.entry(event_name).or_insert_with(|| json!([]));
        let groups = groups.as_array_mut().ok_or("its hooks are not a list")?;
        let is_ours = |item: &&Value| without_ours(item).as_ref() != Some(*item);
        if groups.iter().filter(is_ours).eq([&group]) {
            continue;
        }
        *groups = groups.iter().filter_map(without_ours).collect();
        groups.push(group);
    }
    if agent == "claude" {
        let permissions = settings.as_object_mut().ok_or("it is not a JSON object")?;
        let permissions = permissions
            .entry("permissions")
            .or_insert_with(|| json!({}));
        let permissions = permissions.as_object_mut();
        let permissions = permissions.ok_or("its permissions are not a JSON object")?;
        let allowed = permissions.entry("allow").or_insert_with(|| json!([]));
        let allowed = allowed
            .as_array_mut()
            .ok_or("its allowed rules are not a list")?;
        for rule in CLAUDE_RULES {
            if !allowed.iter().any(|allowed| allowed == rule) {
                allowed.push(rule.into());
            }
        }
    }
    write_change(path, &before, &settings)
}

/// Remove our hook and nothing else. Return whether the file changed.
fn remove_hook(path: &Path) -> SetupResult<bool> {
    let before = read(path)?;
    let mut settings = before.clone();
    let hooks = read_hooks(&mut settings)?;
    for event_name in HOOK_EVENTS {
        let Some(groups) = hooks.get(event_name).and_then(Value::as_array) else {
            continue;
        };
        let kept: Vec<Value> = groups.iter().filter_map(without_ours).collect();
        if kept.is_empty() && !groups.is_empty() {
            hooks.shift_remove(event_name);
        } else {
            hooks[event_name] = kept.into();
        }
    }
    if hooks.is_empty() && before["hooks"] != json!({}) {
        settings
            .as_object_mut()
            .ok_or("it is not a JSON object")?
            .shift_remove("hooks");
    }
    remove_claude_rules(&mut settings);
    write_change(path, &before, &settings)
}

/// Remove our rules, and the lists that held nothing else.
fn remove_claude_rules(settings: &mut Value) {
    let Some(permissions) = settings
        .get_mut("permissions")
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    let Some(allowed) = permissions.get_mut("allow").and_then(Value::as_array_mut) else {
        return;
    };
    let count = allowed.len();
    allowed.retain(|rule| !CLAUDE_RULES.iter().any(|ours| rule == ours));
    if allowed.is_empty() && count > 0 {
        permissions.shift_remove("allow");
        if permissions.is_empty() {
            settings
                .as_object_mut()
                .map(|settings| settings.shift_remove("permissions"));
        }
    }
}

fn build_events(agent: &str, program: &str) -> Vec<(&'static str, Value)> {
    match agent {
        "claude" => {
            let hook = json!({
                "type": "command", "command": program, "args": ["claude"], "timeout": TIMEOUT_S,
            });
            let group = json!({"matcher": "Bash|PowerShell", "hooks": [hook]});
            ["PreToolUse", "PostToolUse", "PostToolUseFailure"]
                .map(|event_name| (event_name, group.clone()))
                .to_vec()
        }
        "gemini" => {
            let command = build_powershell_command(program, agent);
            let hook = json!({"type": "command", "command": command, "timeout": TIMEOUT_MS});
            let group = json!({"matcher": "run_shell_command", "hooks": [hook]});
            vec![("BeforeTool", group.clone()), ("AfterTool", group)]
        }
        _ => {
            let command = build_powershell_command(program, agent);
            let hook = json!({"type": "command", "command": command, "timeout": TIMEOUT_S});
            let group = json!({"matcher": "Bash", "hooks": [hook]});
            vec![("PreToolUse", group.clone()), ("PostToolUse", group)]
        }
    }
}

fn build_powershell_command(program: &str, agent: &str) -> String {
    // Codex and Gemini run hooks in PowerShell, where a quoted program needs `&`.
    let is_plain = |next: char| next.is_alphanumeric() || r"_:\/.~-".contains(next);
    if program.chars().all(is_plain) {
        return format!("{program} {agent}");
    }
    format!("& '{}' {agent}", program.replace('\'', "''"))
}

/// Drop our hook from a group. Returns `None` when nothing else is in it.
fn without_ours(group: &Value) -> Option<Value> {
    let Some(hooks) = group["hooks"].as_array() else {
        return Some(group.clone());
    };
    let is_ours = |hook: &Value| {
        let command = hook["command"].as_str();
        command.is_some_and(|command| command.contains(HOOK_PROGRAM))
    };
    let others: Vec<Value> = hooks
        .iter()
        .filter(|hook| !is_ours(hook))
        .cloned()
        .collect();
    if others.is_empty() && !hooks.is_empty() {
        return None;
    }
    let mut group = group.clone();
    group["hooks"] = others.into();
    Some(group)
}

fn read_hooks(settings: &mut Value) -> SetupResult<&mut Map<String, Value>> {
    let settings = settings.as_object_mut().ok_or("it is not a JSON object")?;
    let hooks = settings.entry("hooks").or_insert_with(|| json!({}));
    Ok(hooks
        .as_object_mut()
        .ok_or("its hooks are not a JSON object")?)
}

/// Read a settings file. A missing one reads as an empty object.
fn read(path: &Path) -> SetupResult<Value> {
    match read_text(path) {
        Ok(text) => Ok(serde_json::from_str(&text)?),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(json!({})),
        Err(error) => Err(error.into()),
    }
}

fn write_change(path: &Path, before: &Value, after: &Value) -> SetupResult<bool> {
    if before == after {
        return Ok(false);
    }
    if path.exists() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_micros();
        fs::copy(path, add_ending(path, &format!(".bak-wingate-{stamp}")))?;
    }
    write(path, after)?;
    Ok(true)
}

/// Replace a file in one step, so that nobody reads half of it.
fn write(path: &Path, settings: &Value) -> SetupResult<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let temporary = add_ending(path, &format!(".wingate-{}.tmp", process::id()));
    fs::write(&temporary, serde_json::to_string_pretty(settings)? + "\n")?;
    fs::rename(&temporary, path)?;
    Ok(())
}

fn add_ending(path: &Path, ending: &str) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(ending);
    name.into()
}
