mod common;

use std::fs;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::LazyLock;

use common::{
    HOOK, JEST, Place, WINGATE, copy_fake_node, current_path, finish, helper, is_running,
    wait_until,
};
use serde_json::json;
use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent};
use windows_sys::Win32::System::Threading::CREATE_NEW_PROCESS_GROUP;
use wingate::guard::processes::{list_candidates, stop_candidate};
use wingate::shared::encoding::encode_command;
use wingate::shared::kills::name_job;
use wingate::shared::win32::Memory;

static HELPER: LazyLock<String> = LazyLock::new(helper);

fn use_one_slot(place: &Place) {
    place.write_settings(&json!({"slots": 1, "poll_s": 0.05, "min_free": 0, "min_commit_mb": 0}));
}

fn require_impossible_memory(place: &Place) {
    place.write_settings(&json!({"poll_s": 0.05, "min_free": 0, "min_commit_mb": 1_000_000_000}));
}

/// Start a command that holds a slot until it is stopped.
fn start_blocker(place: &Place) -> Child {
    let blocker = place.start(&[&HELPER, "nest", &place.text("blocker"), "0"]);
    place.wait_for_process("blocker");
    blocker
}

fn wait_for_line(place: &Place, length: usize) {
    let expected = format!("waiting: {length}\n");
    wait_until(|| place.run(&["status"]).output.contains(&expected));
}

fn stop(mut process: Child) {
    process.kill().unwrap();
    process.wait().unwrap();
}

#[test]
fn input_output_and_exit_code_are_kept_when_command_fails() {
    let place = Place::new();
    let mut process = place.start(&[&HELPER, "cat"]);
    process.stdin.take().unwrap().write_all(b"typed").unwrap();
    let result = finish(process);
    assert_eq!((result.code, result.output.as_str()), (7, "typed"));
}

#[test]
fn large_exit_code_is_kept_when_command_crashes() {
    let place = Place::new();
    let result = place.run(&[&HELPER, "exit", "3221225477"]);
    assert_eq!(result.code.cast_unsigned(), 0xC000_0005);
}

#[test]
fn wingate_explains_itself_when_asked() {
    let place = Place::new();
    assert!(place.run(&[]).output.contains("wingate status"));
    assert_eq!(place.run(&["--version"]).output, "wingate 0.3.0\n");
}

#[test]
fn exit_code_tells_why_when_command_cannot_start() {
    let place = Place::new();
    assert_eq!(place.run(&["no-such-command"]).code, 127);
    assert_eq!(place.run(&["--wrong"]).code, 2);
    assert_eq!(place.run(&["--shell", "bash", "--encoded", "é"]).code, 2);
}

#[test]
fn word_after_two_dashes_is_a_command_when_it_looks_like_ours() {
    let result = Place::new().run(&["--", "status"]);
    assert_eq!(result.code, 127, "{result:?}");
}

/// A repository must not be able to replace a program with a file of its own.
#[test]
fn program_in_current_folder_is_ignored() {
    let place = Place::new();
    fs::write(place.path("planted.cmd"), "@echo planted").unwrap();
    assert_eq!(place.run(&["planted"]).code, 127);
    assert_eq!(place.run(&[r".\planted.cmd"]).output.trim(), "planted");
}

#[test]
fn leftover_children_stop_when_command_ends() {
    let place = Place::new();
    assert_eq!(
        place.run(&[&HELPER, "leave", &place.text("started")]).code,
        0
    );
    let child = place.wait_for_process("started");
    wait_until(|| !is_running(child));
}

#[test]
fn command_stops_and_is_logged_when_user_cancels() {
    let place = Place::new();
    let process = place
        .command(WINGATE)
        .args([&HELPER, "nest", &place.text("started"), "0"])
        .creation_flags(CREATE_NEW_PROCESS_GROUP)
        .spawn()
        .unwrap();
    let child = place.wait_for_process("started");
    #[allow(unsafe_code)]
    // SAFETY: the call takes no pointers.
    let is_sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, process.id()) };
    assert_ne!(is_sent, 0);
    assert_eq!(finish(process).code, 130);
    wait_until(|| !is_running(child));
    let log = place.read_log("log.jsonl");
    assert_eq!(
        (&log[1]["event"], &log[1]["exit_code"]),
        (&json!("end"), &json!(130))
    );
}

#[test]
fn exit_code_is_75_when_guard_stops_the_command() {
    let place = Place::new();
    let node = copy_fake_node(&place);
    let process = place.start(&[&node, JEST, "wait", &place.text("started"), "0"]);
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
    assert!(stop_candidate(
        candidate,
        memory,
        &place.home().join("guard.jsonl"),
        false
    ));
    let result = finish(process);
    assert_eq!(result.code, 75);
    assert!(result.errors.contains("not a test failure"));
}

#[test]
fn exit_code_stays_0_when_command_survives_the_guard() {
    let place = Place::new();
    let process = place.start(&[&HELPER, "ask", &place.text("started")]);
    place.wait_for_process("started");
    let job = name_job(process.id());
    let entry = json!({"event": "kill", "job": job, "process_id": 1, "commit_mb": 2});
    fs::write(place.home().join("guard.jsonl"), format!("{entry}\n")).unwrap();
    let result = finish(process);
    assert_eq!(result.code, 0);
    assert!(result.errors.contains("output may be missing"));
}

#[test]
fn text_survives_when_bash_runs_it() {
    let command =
        r#"printf '%s|' /c/x "a  'b'" é '%PATH%' 'x&y^z' '$HOME' 'x\\.y\' 'say "hi"'; exit 7"#;
    let place = Place::new();
    let result = place.run(&["--shell", "bash", "--encoded", &encode_command(command)]);
    assert_eq!(
        result.output,
        r#"/c/x|a  'b'|é|%PATH%|x&y^z|$HOME|x\\.y\|say "hi"|"#
    );
    assert_eq!(result.code, 7);
    assert_eq!(place.read_log("log.jsonl")[0]["command"], command);
}

#[test]
fn text_survives_when_powershell_runs_it() {
    let command = "[Console]::OutputEncoding = [Text.Encoding]::UTF8\n\
        Write-Output '/c/x' \"a  'b'\" 'é' '%PATH%' 'x&y^z' 'say \"hi\"' 'a\\'\n\
        cmd /c exit 7 # done";
    let encoded = encode_command(command);
    let result = Place::new().run(&["--shell", "powershell", "--encoded", &encoded]);
    let lines: Vec<&str> = result
        .output
        .trim_start_matches('\u{feff}')
        .lines()
        .collect();
    assert_eq!(
        lines,
        [
            "/c/x",
            "a  'b'",
            "é",
            "%PATH%",
            "x&y^z",
            "say \"hi\"",
            "a\\"
        ]
    );
    assert_eq!(result.code, 7);
}

#[test]
fn exit_code_is_1_when_powershell_command_fails_by_itself() {
    let encoded = encode_command("Get-Item no-such-item");
    let result = Place::new().run(&["--shell", "powershell", "--encoded", &encoded]);
    assert_eq!(result.code, 1);
}

#[test]
fn same_shell_is_used_when_shell_is_automatic() {
    let encoded = encode_command("$PSVersionTable.PSEdition; cmd /c exit 7");
    let line = format!("& '{WINGATE}' --shell auto --encoded {encoded}; exit $LASTEXITCODE");
    let result: common::Finished = Place::new()
        .command("powershell")
        .args(["-NoProfile", "-Command", &line])
        .stdin(Stdio::null())
        .output()
        .unwrap()
        .into();
    assert_eq!((result.code, result.output.trim()), (7, "Desktop"));
}

/// Make a .cmd file like npx.cmd: it hands its arguments to a program.
fn make_batch_file(place: &Place) -> String {
    let path = place.path("print arguments.cmd");
    fs::write(&path, format!("@\"{}\" print %*\n@exit /b 7\n", *HELPER)).unwrap();
    path.to_str().unwrap().to_owned()
}

#[test]
fn arguments_survive_when_program_is_a_batch_file() {
    let place = Place::new();
    let words = [
        "a b", "x&y", "x^y", "a b\\", "C:\\d\\", "!PATH!", "(x)", "é", "",
    ];
    let batch_file = make_batch_file(&place);
    let result = place.run(&[&[batch_file.as_str()], &words[..]].concat());
    assert_eq!(
        (result.code, result.output.trim()),
        (7, format!("{words:?}").as_str())
    );
}

#[test]
fn arguments_survive_when_program_is_an_executable() {
    let place = Place::new();
    let words = [
        "a b",
        "say \"hi\"",
        "a\\\"b",
        "a b\\",
        "C:\\d\\",
        "%PATH%",
        "é",
        "",
        "a\tb",
    ];
    let result = place.run(&[&[HELPER.as_str(), "print"], &words[..]].concat());
    assert_eq!(result.output.trim(), format!("{words:?}"));
}

#[test]
fn argument_is_refused_when_batch_file_would_change_it() {
    let place = Place::new();
    let batch_file = make_batch_file(&place);
    for unsafe_word in ["50%", "say \"hi\"", "a\nb"] {
        let result = place.run(&[&batch_file, unsafe_word]);
        assert_eq!((result.code, result.output.as_str()), (2, ""));
    }
}

#[test]
fn batch_file_is_found_when_extension_is_left_out() {
    let place = Place::new();
    let batch_file = make_batch_file(&place);
    let folder = batch_file.rsplit_once('\\').unwrap().0;
    let result: common::Finished = place
        .command(WINGATE)
        .env("PATH", format!("{folder};{}", current_path()))
        .args(["print arguments", "x"])
        .output()
        .unwrap()
        .into();
    assert_eq!(result.output.trim(), "[\"x\"]");
}

#[test]
fn jobs_run_in_arrival_order_when_there_is_one_slot() {
    let place = Place::new();
    use_one_slot(&place);
    let blocker = start_blocker(&place);
    let mut waiting = Vec::new();
    for number in ["1", "2", "3"] {
        waiting.push(place.start(&[&HELPER, "append", &place.text("order"), number]));
        wait_for_line(&place, waiting.len());
    }
    stop(blocker);
    for process in waiting {
        assert_eq!(finish(process).code, 0);
    }
    assert_eq!(fs::read_to_string(place.path("order")).unwrap(), "123");
}

#[test]
fn line_moves_on_when_waiter_is_force_stopped() {
    let place = Place::new();
    use_one_slot(&place);
    let blocker = start_blocker(&place);
    let dead = place.start(&[&HELPER, "exit", "0"]);
    wait_for_line(&place, 1);
    let last = place.start(&[&HELPER, "exit", "7"]);
    wait_for_line(&place, 2);
    stop(dead);
    stop(blocker);
    assert_eq!(finish(last).code, 7);
}

#[test]
fn children_stop_and_slot_is_free_when_wingate_is_force_stopped() {
    let place = Place::new();
    use_one_slot(&place);
    let blocker = start_blocker(&place);
    let child = place.wait_for_process("blocker");
    assert!(place.run(&["status"]).output.contains("[0] busy"));
    stop(blocker);
    wait_until(|| !is_running(child));
    assert!(place.run(&["status"]).output.contains("[0] free"));
}

#[test]
fn inner_wingate_runs_at_once_when_inside_another() {
    let place = Place::new();
    use_one_slot(&place);
    assert_eq!(place.run(&[WINGATE, &HELPER, "exit", "7"]).code, 7);
}

#[test]
fn job_starts_when_memory_is_low_and_nothing_runs() {
    let place = Place::new();
    require_impossible_memory(&place);
    assert_eq!(place.run(&[&HELPER, "exit", "7"]).code, 7);
}

#[test]
fn second_job_waits_when_commit_is_low() {
    let place = Place::new();
    require_impossible_memory(&place);
    let first = start_blocker(&place);
    let second = place.start(&[&HELPER, "exit", "7"]);
    wait_for_line(&place, 1);
    stop(first);
    let result = finish(second);
    assert_eq!(result.code, 7);
    assert!(result.errors.contains("memory is low"));
}

#[test]
fn command_runs_when_queue_cannot_be_used() {
    let place = Place::new();
    let blocked = place.path("file");
    fs::write(&blocked, "").unwrap();
    let result: common::Finished = place
        .command(WINGATE)
        .env("WINGATE_HOME", blocked)
        .args([&HELPER, "exit", "7"])
        .output()
        .unwrap()
        .into();
    assert_eq!(result.code, 7);
    assert!(result.errors.contains("running without waiting"));
}

#[test]
fn queue_works_when_its_folder_is_read_only() {
    let place = Place::new();
    place.run(&[&HELPER, "exit", "0"]);
    let user = std::env::var("USERNAME").unwrap();
    let change = |options: &[&str]| {
        let mut command = Command::new("icacls");
        let result = command.arg(place.home()).args(options).output().unwrap();
        assert!(result.status.success());
    };
    change(&["/deny", &format!("{user}:(OI)(CI)(WD,AD)")]);
    let result = place.run(&[&HELPER, "exit", "7"]);
    change(&["/remove:d", &user, "/t"]);
    assert_eq!(result.code, 7);
    assert!(!result.errors.contains("running without waiting"));
}

/// The two programs must agree on the command line between them.
#[test]
fn rewritten_command_runs_when_shell_receives_it() {
    let place = Place::new();
    let script = "npx jest src '; exit 9' || exit 7";
    let folder = place.path("tools");
    fs::create_dir(&folder).unwrap();
    // This `npx` shows its arguments, and fails.
    fs::write(
        folder.join("npx"),
        "#!/bin/sh\nprintf '%s|' \"$@\"\nexit 1\n",
    )
    .unwrap();
    let wingate = WINGATE.rsplit_once('\\').unwrap().0;
    let path = format!("{};{wingate};{}", folder.display(), current_path());
    let event = json!({
        "tool_name": "Bash", "cwd": place.home(), "tool_input": {"command": script},
    });
    let mut hook = place
        .command(HOOK)
        .arg("claude")
        .env("PATH", &path)
        .env("CLAUDE_CONFIG_DIR", place.home())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    hook.stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    let answer: serde_json::Value = serde_json::from_str(&finish(hook).output).unwrap();
    let rewritten = &answer["hookSpecificOutput"]["updatedInput"]["command"];
    let bash = r"C:\Program Files\Git\bin\bash.exe";
    let result: common::Finished = place
        .command(bash)
        .env("PATH", &path)
        .args(["-c", rewritten.as_str().unwrap()])
        .output()
        .unwrap()
        .into();
    assert_eq!(
        (result.code, result.output.as_str()),
        (7, "jest|src|; exit 9|"),
        "{result:?}"
    );
}
