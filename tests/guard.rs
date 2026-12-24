mod common;

use std::cell::Cell;
use std::process::{Child, Stdio};
use std::time::Duration;

use common::{GUARD, JEST, Place, copy_fake_node, finish, wait_until};
use serde_json::json;
use wingate::guard::processes::{Candidate, is_stoppable, list_candidates, stop_candidate};
use wingate::guard::watch::Guard;
use wingate::shared::state::Settings;
use wingate::shared::win32::{Memory, OpenedProcess};

const LOW_COMMIT: Memory = Memory {
    free_percent: 90,
    free_commit_mb: 100,
};
const LOW_RAM: Memory = Memory {
    free_percent: 5,
    free_commit_mb: 90_000,
};
const PLENTY: Memory = Memory {
    free_percent: 90,
    free_commit_mb: 90_000,
};

/// A process that the guard takes for Jest, and the ID of its child. Both end with the
/// test.
struct FakeTest(Child, u32);

impl Drop for FakeTest {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = OpenedProcess::open_for_stopping(self.1).and_then(|child| child.stop(1));
    }
}

impl FakeTest {
    /// Start a process whose child uses the memory.
    fn start(place: &Place, name: &str, megabytes: &str) -> Self {
        let mut command = place.command(&copy_fake_node(place));
        command
            .args([JEST, "nest", &place.text(name), megabytes])
            .stdin(Stdio::null());
        let process = command.spawn().unwrap();
        Self(process, place.wait_for_process(name))
    }

    fn find(&self) -> Candidate {
        let mut candidates = list_candidates().unwrap().into_iter();
        candidates
            .find(|candidate| candidate.process_id == self.0.id())
            .unwrap()
    }

    fn is_running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

/// Check once with this memory and these processes. Returns the wait in seconds.
fn check(place: &Place, memory: Memory, candidates: &[Candidate]) -> u64 {
    let mut guard = Guard::new(&place.home());
    let settings = Settings::read(&place.home());
    guard
        .act(&settings, memory, || Ok(candidates.to_vec()))
        .unwrap()
        .as_secs()
}

fn read_events(place: &Place) -> Vec<String> {
    let lines = place.read_log("guard.jsonl");
    lines
        .iter()
        .map(|line| line["event"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn runtime_is_stoppable_when_it_runs_a_test_or_lint() {
    for (program, command_line) in [
        ("node.exe", r"node C:\app\node_modules\jest\bin\jest.js"),
        (
            "node.exe",
            r#"node "C:\a b\node_modules\typescript\lib\tsc.js" --noEmit"#,
        ),
        ("node.exe", "node /app/node_modules/.bin/vitest run"),
        (
            "node.exe",
            r"node C:\app\node_modules\jest-worker\build\processChild.js",
        ),
        (
            "node.exe",
            r"node C:\app\node_modules\nx\dist\bin\run-executor.js",
        ),
        ("node.exe", "node jest --watch"),
        (
            "node.exe",
            r"node --max-old-space-size=4096 -r x C:\app\node_modules\.bin\eslint .",
        ),
        (
            "node.exe",
            r"node C:\cache\pyright\node_modules\pyright\index.js",
        ),
        (
            "python.exe",
            r#"python.exe "C:\app\.venv\Scripts\pytest.exe" -q -x"#,
        ),
        (
            "python.exe",
            r"C:\app\.venv\Scripts\python.exe -m pytest tests",
        ),
        ("python3.exe", "python3 -m pytest"),
        ("python3.12.exe", "python3.12 -m mypy ."),
        ("python.exe", r#""C:\Python\python.exe" -I -m mypy wingate"#),
        ("python.exe", r#"python.exe "C:\my app\Scripts\pytest.exe""#),
        (
            "python.exe",
            r"python.exe C:\app\.venv\Scripts\pylint.exe wingate",
        ),
    ] {
        assert!(is_stoppable(program, command_line), "{command_line}");
    }
}

#[test]
fn runtime_is_protected_when_it_runs_something_else() {
    for (program, command_line) in [
        ("node.exe", r"node C:\app\server.js"),
        ("node.exe", r"node C:\app\server.js --suite jest"),
        (
            "node.exe",
            r"node C:\app\node_modules\typescript\lib\tsserver.js",
        ),
        (
            "node.exe",
            r"node C:\Users\a\.vscode\extensions\eslint\node_modules\eslint\x.js",
        ),
        (
            "node.exe",
            r"node C:\npm\node_modules\@anthropic-ai\claude-code\cli.js -p jest now",
        ),
        (
            "node.exe",
            r"node C:\npm\node_modules\@openai\codex\bin\codex.js jest ",
        ),
        (
            "node.exe",
            r"node C:\npm\node_modules\@google\gemini-cli\dist\index.js jest",
        ),
        (
            "node.exe",
            r#"node C:\npm\node_modules\@github\copilot\index.js -p "run jest now""#,
        ),
        (
            "node.exe",
            r#"node C:\npm\node_modules\opencode-ai\bin\opencode run "fix vitest""#,
        ),
        (
            "node.exe",
            r"node C:\app\node_modules\jest-mcp-server\index.js",
        ),
        (
            "node.exe",
            r"node C:\app\node_modules\pyright\langserver.index.js --stdio",
        ),
        ("python.exe", r"python.exe C:\app\manage.py runserver"),
        ("python.exe", "python.exe -m pip install pytest"),
        (
            "python.exe",
            r"python.exe C:\Users\a\.vscode\extensions\ms-python.mypy\lsp_server.py",
        ),
        ("python.exe", "python.exe -m dmypy run"),
        ("python.exe", "python.exe -c pytest"),
        ("pythonw.exe", "pythonw.exe -m pytest"),
        ("chrome.exe", "chrome -m pytest"),
        ("Code.exe", "code -m pytest"),
        ("wingate.exe", "wingate -m pytest"),
    ] {
        assert!(!is_stoppable(program, command_line), "{command_line}");
    }
}

#[test]
fn memory_is_shown_when_guard_checks_once() {
    let place = Place::new();
    let output = place.command(GUARD).arg("--once").output().unwrap();
    assert!(String::from_utf8_lossy(&output.stdout).contains("free commit"));
}

#[test]
fn second_guard_ends_when_one_is_running() {
    let place = Place::new();
    place.write_settings(&json!({"guard_dry_run": true}));
    let start = || place.command(GUARD).spawn().unwrap();
    let mut first = start();
    wait_until(|| place.home().join("guard.lock").exists());
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(finish(start()).code, 0);
    assert!(first.try_wait().unwrap().is_none());
    first.kill().unwrap();
    first.wait().unwrap();
}

#[test]
fn only_the_first_big_process_stops_when_memory_is_low() {
    for memory in [LOW_COMMIT, LOW_RAM] {
        let place = Place::new();
        let mut target = FakeTest::start(&place, "target", "300");
        let mut other = FakeTest::start(&place, "other", "300");
        assert_eq!(check(&place, memory, &[target.find(), other.find()]), 5);
        assert_eq!(target.0.wait().unwrap().code(), Some(75));
        assert!(other.is_running());
        let entry = &place.read_log("guard.jsonl").pop().unwrap();
        assert_eq!(
            (&entry["event"], &entry["job"]),
            (&json!("kill"), &json!(null))
        );
    }
}

/// Test runners such as pytest-xdist keep their memory in processes of their own.
#[test]
fn process_counts_as_big_when_its_children_are() {
    let place = Place::new();
    let candidate = FakeTest::start(&place, "started", "300").find();
    assert!(
        (300..400).contains(&candidate.commit_mb),
        "{} MB",
        candidate.commit_mb
    );
}

#[test]
fn small_process_is_spared_when_memory_is_low() {
    let place = Place::new();
    let mut small = FakeTest::start(&place, "started", "0");
    assert_eq!(check(&place, LOW_COMMIT, &[small.find()]), 2);
    assert!(small.is_running());
    assert_eq!(read_events(&place), ["no_candidate"]);
}

#[test]
fn nothing_is_looked_for_when_there_is_plenty_of_memory() {
    let place = Place::new();
    let has_looked = Cell::new(false);
    let look = || {
        has_looked.set(true);
        Ok(Vec::new())
    };
    let wait = Guard::new(&place.home())
        .act(&Settings::default(), PLENTY, look)
        .unwrap();
    assert_eq!(wait.as_secs(), 2);
    assert!(!has_looked.get());
}

#[test]
fn process_is_spared_when_its_id_was_reused() {
    let place = Place::new();
    let mut process = FakeTest::start(&place, "started", "300");
    let mut ended = process.find();
    ended.creation_time -= 1;
    check(&place, LOW_RAM, &[ended]);
    assert!(process.is_running());
    assert_eq!(read_events(&place), ["warn", "no_candidate"]);
}

#[test]
fn process_is_spared_when_dry_run_is_on() {
    let place = Place::new();
    let mut process = FakeTest::start(&place, "started", "300");
    let log = place.home().join("guard.jsonl");
    assert!(stop_candidate(&process.find(), LOW_RAM, &log, true));
    assert!(process.is_running());
    assert_eq!(read_events(&place), ["dry_run"]);
}

#[test]
fn warning_is_logged_once_when_memory_stays_low() {
    let place = Place::new();
    let mut guard = Guard::new(&place.home());
    for _ in 0..2 {
        guard
            .act(&Settings::default(), LOW_RAM, || Ok(Vec::new()))
            .unwrap();
    }
    assert_eq!(read_events(&place), ["warn", "no_candidate"]);
}
