mod common;

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;

use common::commands::{
    ENDLESS, HEAVY_IN_BASH, HEAVY_IN_BOTH, HEAVY_IN_POWERSHELL, LIGHT_IN_BASH, LIGHT_IN_BOTH,
    LIGHT_IN_POWERSHELL,
};
use common::{Finished, HOOK, Place, finish, make_path_with_wingate};
use serde_json::{Value, json};
use wingate::hook::classify::{is_endless, is_heavy};
use wingate::shared::Shell::{Bash, PowerShell};

const AGENTS: [&str; 3] = ["claude", "codex", "gemini"];

#[test]
fn heavy_commands_are_told_from_light_ones() {
    let check = |commands: &[&str], shell, expected| {
        for command in commands {
            assert_eq!(
                is_heavy(command, shell),
                expected,
                "{command:?} in {shell:?}"
            );
        }
    };
    for shell in [Bash, PowerShell] {
        check(HEAVY_IN_BOTH, shell, true);
        check(LIGHT_IN_BOTH, shell, false);
        check(ENDLESS, shell, true);
        assert!(ENDLESS.iter().all(|command| is_endless(command, shell)));
        assert!(
            !HEAVY_IN_BOTH
                .iter()
                .any(|command| is_endless(command, shell))
        );
    }
    check(HEAVY_IN_BASH, Bash, true);
    check(LIGHT_IN_BASH, Bash, false);
    check(HEAVY_IN_POWERSHELL, PowerShell, true);
    check(LIGHT_IN_POWERSHELL, PowerShell, false);
}

/// An agent whose settings are all in one folder.
struct Agent {
    place: Place,
    path: PathBuf,
    variables: Vec<(&'static str, &'static str)>,
}

impl Agent {
    fn new() -> Self {
        let place = Place::new();
        fs::create_dir(place.path("project")).unwrap();
        let path = make_path_with_wingate(&place);
        Self {
            place,
            path,
            variables: Vec::new(),
        }
    }

    fn send_text(&self, agent: &str, text: &str) -> Finished {
        let place = &self.place;
        let mut command = place.command(HOOK);
        command
            .arg(agent)
            .env("PATH", &self.path)
            .envs(self.variables.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut hook = command.spawn().unwrap();
        hook.stdin
            .take()
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
        finish(hook)
    }

    /// Send an event. Returns the hook's output, or null when it has nothing to say.
    fn send(&self, agent: &str, event: &Value) -> Value {
        let result = self.send_text(agent, &event.to_string());
        assert_eq!((result.code, result.errors.as_str()), (0, ""));
        if result.output.is_empty() {
            return Value::Null;
        }
        let mut answer: Value = serde_json::from_str(&result.output).unwrap();
        answer["hookSpecificOutput"].take()
    }

    fn ask(&self, agent: &str, command: &str) -> Value {
        let tool = if agent == "gemini" {
            "run_shell_command"
        } else {
            "Bash"
        };
        self.ask_with(agent, tool, &json!({"command": command}))
    }

    fn ask_with(&self, agent: &str, tool: &str, input: &Value) -> Value {
        let event = if agent == "gemini" {
            "BeforeTool"
        } else {
            "PreToolUse"
        };
        self.send(
            agent,
            &json!({
                "hook_event_name": event,
                "tool_name": tool,
                "cwd": self.place.path("project"),
                "tool_input": input,
            }),
        )
    }

    fn is_queued(&self, agent: &str, command: &str) -> bool {
        !read_command(&self.ask(agent, command)).is_empty()
    }
}

fn read_command(output: &Value) -> &str {
    let input = output
        .get("updatedInput")
        .or_else(|| output.get("tool_input"));
    input.map_or("", |input| input["command"].as_str().unwrap())
}

/// Check that a command is `wingate hold <id>; ` and then the original, as it was.
fn assert_waits(output: &Value, original: &str) {
    let (prefix, rest) = read_command(output).split_once("; ").unwrap();
    let id = prefix.strip_prefix("wingate hold ").unwrap();
    assert!(id.len() == 8 && id.chars().all(|digit| digit.is_ascii_hexdigit()));
    assert_eq!(rest, original);
}

#[test]
fn command_waits_when_a_part_is_heavy() {
    let agent = Agent::new();
    for command in [
        "npx jest",
        "rm -rf dist && npm run build",
        "FOO=\"é 'x' ✓ 🎉\"\r\nnpx jest $FOO \"$(cat x)\" > 'a b.txt' 2>&1; echo $?",
        "cat > a.md <<'EOF'\nnpm test\nEOF\nnpx jest",
        "npx jest\t| tail -5 # npx jest \\",
    ] {
        for name in AGENTS {
            assert_waits(&agent.ask(name, command), command);
        }
    }
    let input = json!({"command": "npx jest"});
    assert_waits(&agent.ask_with("claude", "PowerShell", &input), "npx jest");
}

#[test]
fn approvals_are_left_to_the_agent() {
    let agent = Agent::new();
    assert_eq!(
        agent.ask("claude", "npx jest").get("permissionDecision"),
        None
    );
    // Codex rejects a rewrite without it, and still applies its rules.
    assert_eq!(
        agent.ask("codex", "npx jest")["permissionDecision"],
        "allow"
    );
}

#[test]
fn ids_differ_when_commands_run_at_the_same_time() {
    let agent = Agent::new();
    let ask = || read_command(&agent.ask("claude", "npx jest")).to_owned();
    assert_ne!(ask(), ask());
}

#[test]
fn agent_is_advised_when_command_does_not_end() {
    let agent = Agent::new();
    for command in ["npm run build && npm start", "param($x); npx jest $x"] {
        let powershell = json!({"command": command});
        let claude = agent.ask_with("claude", "PowerShell", &powershell);
        for output in [claude, agent.ask("codex", command)] {
            assert_eq!(read_command(&output), "");
            let context = output["additionalContext"].as_str().unwrap();
            assert!(context.contains("Next time"));
        }
        // Gemini takes advice only after the command.
        assert_eq!(agent.ask("gemini", command), Value::Null);
        let output = ask_gemini_after(&agent, command);
        let context = output["additionalContext"].as_str().unwrap();
        assert!(context.contains("Next time"));
    }
}

#[test]
fn other_input_is_kept_when_command_is_rewritten() {
    let agent = Agent::new();
    let input = json!({"command": "npx jest", "timeout": 5, "dir_path": "app", "é": null});
    for (name, tool, key) in [
        ("claude", "Bash", "updatedInput"),
        ("gemini", "run_shell_command", "tool_input"),
    ] {
        let mut output = agent.ask_with(name, tool, &input)[key].take();
        output["command"] = "npx jest".into();
        assert_eq!(output, input);
    }
}

#[test]
fn command_is_unchanged_when_it_should_not_wait() {
    let mut agent = Agent::new();
    for command in [
        "grep jest package.json",
        "WINGATE_BYPASS=1 npx jest",
        "$env:WINGATE_BYPASS='1'; npx jest",
        "$env:WINGATE_BYPASS = \"1\"; npx jest",
    ] {
        for name in AGENTS {
            assert_eq!(agent.ask(name, command), Value::Null, "{name}");
        }
    }
    let input = json!({"command": "npx jest"});
    for name in AGENTS {
        assert_eq!(agent.ask_with(name, "Read", &input), Value::Null);
    }
    agent.variables = vec![("WINGATE_DISABLE", "1")];
    assert!(!agent.is_queued("claude", "npx jest"));
    // Without `wingate`, the prefix would fail.
    agent.variables = vec![("PATH", "")];
    assert!(!agent.is_queued("claude", "npx jest"));
}

#[test]
fn gemini_learns_about_the_queue_after_a_command_waited() {
    let agent = Agent::new();
    let output = agent.ask("gemini", "npx jest");
    let after = ask_gemini_after(&agent, read_command(&output));
    assert!(
        after["additionalContext"]
            .as_str()
            .unwrap()
            .contains("do not cancel")
    );
    assert_eq!(
        ask_gemini_after(&agent, "grep jest package.json"),
        Value::Null
    );
}

fn ask_gemini_after(agent: &Agent, command: &str) -> Value {
    agent.send(
        "gemini",
        &json!({
            "hook_event_name": "AfterTool",
            "tool_name": "run_shell_command",
            "cwd": agent.place.path("project"),
            "tool_input": {"command": command},
        }),
    )
}

#[test]
fn nothing_is_printed_when_event_is_broken() {
    let agent = Agent::new();
    for name in AGENTS {
        let result = agent.send_text(name, "[");
        assert_eq!((result.code, result.output.as_str()), (0, ""));
    }
    assert_eq!(agent.place.read_log("log.jsonl")[0]["event"], "hook_failed");
    for event in [
        "[]",
        "null",
        "{\"tool_name\": 1}",
        "{\"tool_name\": \"Bash\"}",
    ] {
        assert_eq!(agent.send_text("claude", event).output, "");
    }
}
