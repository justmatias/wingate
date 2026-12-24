mod common;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::{
    Finished, HOOK, JEST, Place, WINGATE, copy_fake_node, current_path, finish, helper, is_running,
    wait_until,
};
use serde_json::{Value, json};
use wingate::guard::processes::{list_candidates, stop_candidate};
use wingate::shared::win32::{Memory, OpenedProcess};

const BASH: &[&str] = &[r"C:\Program Files\Git\bin\bash.exe", "-c"];
const POWERSHELL: &[&str] = &["powershell", "-NoProfile", "-Command"];

fn start(place: &Place, shell: &[&str], command: &str) -> Child {
    let programs = Path::new(WINGATE).parent().unwrap().display();
    place
        .command(shell[0])
        .args(&shell[1..])
        .arg(command)
        .env("PATH", format!("{programs};{}", current_path()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn run(place: &Place, shell: &[&str], command: &str) -> Finished {
    finish(start(place, shell, command))
}

/// Allow one command at a time, whatever the free memory.
fn use_one_slot() -> Place {
    let place = Place::new();
    place.write_settings(&json!({"slots": 1, "poll_s": 0.05, "min_free": 0, "min_commit_mb": 0}));
    place
}

fn wait_for_status(place: &Place, expected: &str) {
    wait_until(|| place.run(&["status"]).output.contains(expected));
}

#[test]
fn slot_is_held_until_the_shell_ends() {
    for shell in [BASH, POWERSHELL] {
        let place = use_one_slot();
        let result = run(&place, shell, "wingate hold 1a; wingate status; exit 7");
        assert_eq!(result.code, 7, "{result:?}");
        assert!(result.output.contains("[0] busy"), "{result:?}");
        assert!(
            result.output.contains("$ wingate status; exit 7"),
            "{result:?}"
        );
        wait_for_status(&place, "[0] free");
        wait_until(|| place.read_log("log.jsonl").len() == 2);
    }
}

/// Whoever captures the output waits until nobody can write to it any more.
#[test]
fn shell_does_not_hang_when_its_output_is_captured() {
    let place = use_one_slot();
    let started = Instant::now();
    for (shell, command) in [
        (BASH, "x=$(wingate hold 1a 2>&1; echo hi); echo $x"),
        (POWERSHELL, "$x = wingate hold 1a 2>&1; echo hi"),
        (
            POWERSHELL,
            "& { wingate hold 1a; echo hi } 2>&1 | Out-String",
        ),
        (
            POWERSHELL,
            "Invoke-Expression 'wingate hold 1a; echo hi' *>&1",
        ),
    ] {
        assert_eq!(run(&place, shell, command).output.trim(), "hi", "{command}");
    }
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn next_command_waits_until_the_shell_ends() {
    let place = use_one_slot();
    let first = start(
        &place,
        BASH,
        "wingate hold 1a; sleep 1; echo first >> order",
    );
    wait_for_status(&place, "[0] busy");
    let second = run(&place, BASH, "wingate hold 2b; echo second >> order");
    assert_eq!(finish(first).code, 0);
    assert!(
        second.errors.contains("other commands are first"),
        "{second:?}"
    );
    assert_eq!(
        fs::read_to_string(place.path("order")).unwrap(),
        "first\nsecond\n"
    );
}

#[test]
fn line_moves_on_when_a_shell_is_force_stopped() {
    let place = use_one_slot();
    let mut holder = start(&place, POWERSHELL, "wingate hold 1a; Start-Sleep 60");
    wait_for_status(&place, "[0] busy");
    let mut waiter = start(&place, POWERSHELL, "wingate hold 2b; echo hi");
    wait_for_status(&place, "waiting: 1");
    waiter.kill().unwrap();
    waiter.wait().unwrap();
    wait_for_status(&place, "waiting: 0");
    holder.kill().unwrap();
    holder.wait().unwrap();
    wait_for_status(&place, "[0] free");
}

#[test]
fn inner_wingate_runs_at_once_when_the_shell_holds_a_slot() {
    let place = use_one_slot();
    let command = format!(
        "wingate hold 1a; wingate hold 2b; wingate '{}' exit 7",
        helper()
    );
    assert_eq!(run(&place, BASH, &command).code, 7);
}

/// The tests of Wingate run inside the queue of whoever runs them.
#[test]
fn slot_of_another_queue_does_not_count() {
    let (outer, inner) = (use_one_slot(), use_one_slot());
    let command = format!(
        "wingate hold 1a; export WINGATE_HOME='{}'; wingate hold 2b; wingate status",
        inner.home().display()
    );
    let result = run(&outer, BASH, &command);
    assert!(result.output.contains("[0] busy"), "{result:?}");
}

/// `npm run build; start-my-server` may leave the server running on purpose.
#[test]
fn process_stays_when_the_shell_leaves_it_running() {
    let place = use_one_slot();
    let command = format!(
        "wingate hold 1a; '{}' leave '{}' > /dev/null 2>&1",
        helper(),
        place.text("started")
    );
    assert_eq!(run(&place, BASH, &command).code, 0);
    let child = place.wait_for_process("started");
    wait_for_status(&place, "[0] free");
    assert!(is_running(child));
    let child = OpenedProcess::open_for_stopping(child).unwrap();
    child.stop(1).unwrap();
}

#[test]
fn rest_of_the_command_runs_when_nothing_can_be_held() {
    let place = Place::new();
    // No shell calls this one.
    let result = place.run(&["hold", "1a"]);
    assert_eq!(result.code, 0);
    assert!(result.errors.contains("only inside a shell"), "{result:?}");

    let blocked = place.path("file");
    fs::write(&blocked, "").unwrap();
    let command = format!(
        "WINGATE_HOME='{}' wingate hold 1a; echo hi",
        blocked.display()
    );
    let result = run(&place, BASH, &command);
    assert_eq!(result.output, "hi\n");
    assert!(
        result.errors.contains("running without waiting"),
        "{result:?}"
    );
}

/// Codex's sandbox forbids writing in the folder of the queue.
#[test]
fn slot_is_held_when_the_queue_folder_is_read_only() {
    let place = use_one_slot();
    place.run(&["status"]);
    let user = std::env::var("USERNAME").unwrap();
    let change = |options: &[&str]| {
        let mut command = Command::new("icacls");
        let result = command.arg(place.home()).args(options).output().unwrap();
        assert!(result.status.success());
    };
    change(&["/deny", &format!("{user}:(OI)(CI)(WD,AD)")]);
    let result = run(&place, BASH, "wingate hold 1a; wingate status");
    change(&["/remove:d", &user, "/t"]);
    assert!(result.output.contains("[0] busy"), "{result:?}");
    assert_eq!(result.errors, "");
}

/// Send the event that an agent sends after a command.
fn ask_after(place: &Place, agent: &str, event: &str, command: &str) -> Value {
    let tool = if agent == "gemini" {
        "run_shell_command"
    } else {
        "Bash"
    };
    let mut hook = place
        .command(HOOK)
        .arg(agent)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let event = json!({
        "hook_event_name": event, "tool_name": tool, "tool_input": {"command": command},
    });
    let input = hook.stdin.take();
    input
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    let output = finish(hook).output;
    serde_json::from_str(&output).unwrap_or_default()
}

#[test]
fn agent_is_told_when_the_guard_stops_its_command() {
    let place = use_one_slot();
    let node = copy_fake_node(&place);
    let started = place.text("started");
    let command = format!("wingate hold 1a2b; '{node}' '{JEST}' wait '{started}' 0; exit 1");
    let shell = start(&place, BASH, &command);
    let id = place.wait_for_process("started");
    let candidates = list_candidates().unwrap();
    let candidate = candidates
        .iter()
        .find(|candidate| candidate.process_id == id)
        .unwrap();
    let memory = Memory {
        free_percent: 5,
        free_commit_mb: 100,
    };
    assert!(stop_candidate(candidate, memory, &place.home(), false));
    assert_eq!(finish(shell).code, 1);

    for (agent, event) in [
        ("claude", "PostToolUse"),
        ("claude", "PostToolUseFailure"),
        ("codex", "PostToolUse"),
        ("gemini", "AfterTool"),
    ] {
        let answer = ask_after(&place, agent, event, &command);
        let output = &answer["hookSpecificOutput"];
        assert_eq!(output["hookEventName"], event);
        let context = output["additionalContext"].as_str().unwrap();
        assert!(
            context.contains(&format!("killed process {id}")),
            "{context}"
        );
        assert!(context.contains("not a test failure"), "{context}");
    }
    let other = command.replace("1a2b", "9f9f");
    assert_eq!(
        ask_after(&place, "claude", "PostToolUse", &other),
        Value::Null
    );
}
