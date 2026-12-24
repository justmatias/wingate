mod common;

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::Stdio;

use common::commands::{
    HEAVY_IN_BASH, HEAVY_IN_BOTH, HEAVY_IN_POWERSHELL, JOINED_IN_BOTH, LIGHT_IN_BASH,
    LIGHT_IN_BOTH, LIGHT_IN_POWERSHELL, UNSURE,
};
use common::{Finished, HOOK, Place, finish, make_path_with_wingate};
use serde_json::{Value, json};
use wingate::hook::classify::is_heavy;
use wingate::hook::safety::has_only_known_parts;
use wingate::shared::Shell::{Bash, PowerShell};
use wingate::shared::encoding::decode_command;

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
        check(JOINED_IN_BOTH, shell, true);
    }
    check(HEAVY_IN_BASH, Bash, true);
    check(LIGHT_IN_BASH, Bash, false);
    check(HEAVY_IN_POWERSHELL, PowerShell, true);
    check(LIGHT_IN_POWERSHELL, PowerShell, false);
}

#[test]
fn command_is_known_only_when_every_part_is() {
    for command in JOINED_IN_BOTH {
        assert!(has_only_known_parts(command), "{command:?}");
    }
    for command in UNSURE {
        assert!(!has_only_known_parts(command), "{command:?}");
    }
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
        for folder in [
            "claude",
            r"codex\rules",
            r"gemini\.gemini\policies",
            "project",
        ] {
            fs::create_dir_all(place.path(folder)).unwrap();
        }
        let path = make_path_with_wingate(&place);
        Self {
            place,
            path,
            variables: Vec::new(),
        }
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.place.path(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn send_text(&self, agent: &str, text: &str) -> Finished {
        let place = &self.place;
        let mut command = place.command(HOOK);
        command
            .arg(agent)
            .env("PATH", &self.path)
            .env("CLAUDE_CONFIG_DIR", place.path("claude"))
            .env("CODEX_HOME", place.path("codex"))
            .env("GEMINI_CLI_HOME", place.path("gemini"))
            .env("PROGRAMDATA", place.path("system"))
            // Windows sets PROGRAMFILES to this in every new process.
            .env("ProgramW6432", place.path("system"))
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

fn decode(output: &Value) -> String {
    let mut words = read_command(output)
        .split(' ')
        .skip_while(|word| *word != "--encoded");
    decode_command(words.nth(1).unwrap().trim_end_matches(';')).unwrap()
}

#[test]
fn command_is_rewritten_when_heavy() {
    let agent = Agent::new();
    let claude = agent.ask("claude", "npx jest");
    assert_eq!(
        read_command(&claude),
        "wingate --shell bash --encoded bnB4IGplc3Q= # npx jest [queued]"
    );
    // Claude's own approvals must still apply.
    assert_eq!(claude.get("permissionDecision"), None);

    let codex = agent.ask("codex", "npx jest");
    let expected = "wingate --shell auto --encoded bnB4IGplc3Q=; exit $LASTEXITCODE \
                    # npx jest [queued]";
    assert_eq!(read_command(&codex), expected);
    assert_eq!(codex["permissionDecision"], "allow");

    let gemini = agent.ask("gemini", "npx jest");
    assert_eq!(
        read_command(&gemini),
        expected.replace("auto", "powershell")
    );
    assert_eq!(gemini["hookEventName"], "BeforeTool");
}

#[test]
fn powershell_is_used_when_claude_uses_it() {
    let output = Agent::new().ask_with("claude", "PowerShell", &json!({"command": "npx jest"}));
    assert!(read_command(&output).starts_with("wingate --shell powershell "));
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
fn command_survives_when_encoded() {
    let command = "cd '/c/a b'\r\nnpx jest \"é 'x'\" 'say ✓ 🎉 %PATH% $HOME\\'";
    let output = Agent::new().ask("claude", command);
    assert_eq!(decode(&output), command);
    assert!(!read_command(&output).contains('\n'));
}

#[test]
fn command_is_unchanged_when_it_should_not_wait() {
    let mut agent = Agent::new();
    for command in [
        "grep jest package.json",
        "WINGATE_BYPASS=1 npx jest",
        "$env:WINGATE_BYPASS='1'; npx jest",
        "$env:WINGATE_BYPASS = \"1\"; npx jest",
        // The rewritten command would be too long for Windows.
        &format!("npx jest {}", "x".repeat(20_000)),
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
    // Without `wingate`, the rewritten command would fail.
    agent.variables = vec![("PATH", "")];
    assert!(!agent.is_queued("claude", "npx jest"));
}

#[test]
fn agent_is_advised_when_command_has_other_parts() {
    let agent = Agent::new();
    let command = "rm -rf dist && npm run build";
    for name in ["claude", "codex"] {
        let output = agent.ask(name, command);
        assert!(
            output["additionalContext"]
                .as_str()
                .unwrap()
                .contains("Next time")
        );
        assert_eq!(read_command(&output), "");
    }
    // Gemini takes advice only after the command.
    assert_eq!(agent.ask("gemini", command), Value::Null);
    let output = ask_gemini_after(&agent, command);
    assert!(
        output["additionalContext"]
            .as_str()
            .unwrap()
            .contains("Next time")
    );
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
            .contains("exit code 75")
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

#[test]
fn claude_command_is_unchanged_when_a_rule_may_match() {
    let agent = Agent::new();
    for permissions in [
        json!({"deny": ["Bash(npx jest:*)"]}),
        json!({"deny": ["Bash(npx jest)"]}),
        json!({"ask": ["Bash(*jest*)"]}),
        json!({"ask": ["Bash(npx * src)"]}),
        json!({"deny": ["Bash"]}),
        json!({"deny": ["Read(./secrets/**)"]}),
        json!({"deny": ["Edit(**)"]}),
        json!({"deny": 1}),
        json!({"deny": [1]}),
        json!({"deny": ["*"]}),
        json!({"deny": ["Read(.en[v])"]}),
    ] {
        agent.write(
            r"claude\settings.json",
            &json!({"permissions": permissions}).to_string(),
        );
        assert!(
            !agent.is_queued("claude", "npx 'jest' ./secrets/a src"),
            "{permissions}"
        );
    }
    let log = agent.place.read_log("log.jsonl");
    assert!(
        log.iter()
            .all(|line| line["event"] == "left_to_agent_rules")
    );
    for text in ["{", "[]", r#"{"permissions": 1}"#] {
        agent.write(r"claude\settings.json", text);
        assert!(!agent.is_queued("claude", "npx jest"), "{text}");
    }
}

#[test]
fn claude_command_is_queued_when_no_rule_matches() {
    let agent = Agent::new();
    let permissions = json!({
        "allow": ["Bash(npx jest:*)"],
        "deny": ["Bash(rm:*)", "Bash(git push *)", "mcp__x__y", "Read(./.env)", "WebFetch",
                 "PowerShell(npx jest)"],
        "ask": null,
    });
    agent.write(
        r"claude\settings.json",
        &json!({"permissions": permissions}).to_string(),
    );
    // `form` ends with `rm`, but it is not the program `rm`.
    assert!(agent.is_queued("claude", "npx jest form.test.ts"));
    let output = agent.ask_with("claude", "PowerShell", &json!({"command": "npx jest"}));
    assert_eq!(read_command(&output), "");
}

#[test]
fn claude_rule_is_found_when_it_is_in_another_place() {
    let rule = json!({"permissions": {"deny": ["Bash(npx jest)"]}}).to_string();
    for file in [
        r"claude\remote-settings.json",
        r"system\ClaudeCode\managed-settings.json",
        r"system\ClaudeCode\managed-settings.d\a.json",
        r"project\.claude\settings.json",
        r"project\.claude\settings.local.json",
        r".claude\settings.json",
    ] {
        let agent = Agent::new();
        assert!(agent.is_queued("claude", "npx jest"));
        agent.write(file, &rule);
        assert!(!agent.is_queued("claude", "npx jest"), "{file}");
    }
}

#[test]
fn codex_command_is_unchanged_when_a_rule_may_match() {
    let agent = Agent::new();
    for rule in [
        r#"prefix_rule(pattern=["npx", "jest"], decision="forbidden")"#,
        r#"prefix_rule(pattern=["npx", ["tsc", "jest"]], decision="prompt")"#,
        r#"prefix_rule(["npx", "jest"], "forbidden")"#,
        r#"prefix_rule(pattern=words, decision="prompt")"#,
        r#"prefix_rule(pattern=["npx", word], decision=choice)"#,
        "not a rule (",
    ] {
        agent.write(r"codex\rules\default.rules", rule);
        assert!(!agent.is_queued("codex", "npx jest"), "{rule}");
    }
}

#[test]
fn codex_command_is_queued_when_no_rule_matches() {
    let agent = Agent::new();
    agent.write(
        r"codex\rules\default.rules",
        r#"
prefix_rule(pattern=["npx", "jest"], decision="allow")
prefix_rule(pattern=["npx", "jest"])
prefix_rule(pattern=["rm"], decision="forbidden")
"#,
    );
    assert!(agent.is_queued("codex", "npx jest form.test.ts"));
}

#[test]
fn codex_rule_is_found_when_it_is_in_another_place() {
    let rule = r#"prefix_rule(pattern=["npx"], decision="prompt")"#;
    for (file, text) in [
        (r"project\.codex\rules\a.rules", rule),
        (r".codex\rules\a.rules", rule),
        (r"system\OpenAI\Codex\rules\a.rules", rule),
        (
            r"system\OpenAI\Codex\requirements.toml",
            "[rules]\nprefix_rules = []",
        ),
    ] {
        let agent = Agent::new();
        assert!(agent.is_queued("codex", "npx jest"));
        agent.write(file, text);
        assert!(!agent.is_queued("codex", "npx jest"), "{file}");
    }
}

#[test]
fn gemini_command_is_unchanged_when_a_policy_may_match() {
    let agent = Agent::new();
    let shell = "toolName = \"run_shell_command\"";
    for rule in [
        format!("{shell}\ncommandPrefix = \"npx jest\"\ndecision = \"deny\""),
        format!("{shell}\ncommandPrefix = [\"git push\", \"npx jest\"]\ndecision = \"ask_user\""),
        format!("{shell}\ncommandRegex = 'npx\\s+jest'\ndecision = \"deny\""),
        format!("{shell}\nargsPattern = \"jest\"\ndecision = \"ask_user\""),
        format!("{shell}\nargsPattern = '\"command\":\"npx'\ndecision = \"ask_user\""),
        format!("{shell}\ncommandRegex = \"[\"\ndecision = \"deny\""),
        "toolName = \"*\"\ndecision = \"deny\"".into(),
        "toolName = \"run_[a-z]*\"\ndecision = \"deny\"".into(),
        "decision = \"ask_user\"".into(),
        "toolName = [\"read_file\", \"run_shell_command\"]\ndecision = \"deny\"".into(),
        "broken".into(),
    ] {
        agent.write(
            r"gemini\.gemini\policies\a.toml",
            &format!("[[rule]]\n{rule}\n"),
        );
        assert!(!agent.is_queued("gemini", "npx jest"), "{rule}");
    }
}

#[test]
fn gemini_command_is_queued_when_no_policy_matches() {
    let agent = Agent::new();
    agent.write(
        r"gemini\.gemini\policies\a.toml",
        r#"
[[rule]]
toolName = "run_shell_command"
commandPrefix = "npx jest"
decision = "allow"

[[rule]]
toolName = "read_*"
decision = "deny"

[[rule]]
toolName = "run_shell_command"
commandPrefix = "rm"
decision = "deny"
"#,
    );
    let settings = json!({
        "tools": {"core": ["run_shell_command"], "exclude": ["run_shell_command(git push)"]},
    });
    agent.write(r"gemini\.gemini\settings.json", &settings.to_string());
    assert!(agent.is_queued("gemini", "npx jest form.test.ts"));
}

#[test]
fn gemini_command_is_unchanged_when_settings_forbid_it() {
    let agent = Agent::new();
    for settings in [
        json!({"tools": {"exclude": ["run_shell_command(npx jest)"]}}),
        json!({"tools": {"exclude": ["run_shell_command"]}}),
        json!({"excludeTools": ["ShellTool(npx jest)"]}),
        json!({"tools": {"core": ["run_shell_command(git)"]}}),
        json!({"tools": {"core": ["read_file"]}}),
        json!({"tools": {"exclude": [1]}}),
        json!({"tools": 1}),
    ] {
        agent.write(r"gemini\.gemini\settings.json", &settings.to_string());
        assert!(!agent.is_queued("gemini", "npx jest"), "{settings}");
    }
}

#[test]
fn gemini_rule_is_found_when_command_runs_in_another_folder() {
    let agent = Agent::new();
    let settings = json!({"excludeTools": ["run_shell_command"]});
    agent.write(r"other\.gemini\settings.json", &settings.to_string());
    let ask = |folder: &str| {
        let input = json!({"command": "npx jest", "dir_path": folder});
        read_command(&agent.ask_with("gemini", "run_shell_command", &input)).to_owned()
    };
    assert_ne!(ask("app"), "");
    assert_eq!(ask(r"..\other\app"), "");
}
