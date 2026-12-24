#![allow(dead_code, reason = "each test file uses a part of this")]

pub mod commands;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use tempfile::TempDir;
use wingate::shared::win32::OpenedProcess;

pub const WINGATE: &str = env!("CARGO_BIN_EXE_wingate");
pub const HOOK: &str = env!("CARGO_BIN_EXE_wingate-hook");
pub const GUARD: &str = env!("CARGO_BIN_EXE_wingate-guard");
pub const SETUP: &str = env!("CARGO_BIN_EXE_wingate-setup");
pub const JEST: &str = r"C:\app\node_modules\jest\bin\jest.js";

/// The program in `examples/helper.rs`.
pub fn helper() -> String {
    let path = Path::new(WINGATE).with_file_name(r"examples\helper.exe");
    assert!(
        path.exists(),
        "run `cargo test` without `--test`, which skips the helper"
    );
    path.to_str().unwrap().to_owned()
}

/// A folder that holds everything a test writes, and the settings of `wingate`.
pub struct Place(TempDir);

impl Place {
    pub fn new() -> Self {
        let place = Self(TempDir::with_prefix("wingate test ").unwrap());
        fs::create_dir(place.home()).unwrap();
        place
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    pub fn text(&self, name: &str) -> String {
        self.path(name).to_str().unwrap().to_owned()
    }

    pub fn home(&self) -> PathBuf {
        self.path("home")
    }

    pub fn write_settings(&self, settings: &Value) {
        fs::write(self.home().join("config.json"), settings.to_string()).unwrap();
    }

    pub fn read_log(&self, name: &str) -> Vec<Value> {
        read_lines(&self.home().join(name))
    }

    /// Prepare a program that uses only this folder.
    pub fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .env("WINGATE_HOME", self.home())
            .current_dir(self.0.path());
        // The tests themselves may run inside `wingate`, or inside an agent.
        for name in [
            "WINGATE_HELD",
            "WINGATE_DISABLE",
            "CLAUDE_PROJECT_DIR",
            "GEMINI_PROJECT_DIR",
        ] {
            command.env_remove(name);
        }
        command
    }

    pub fn run(&self, arguments: &[&str]) -> Finished {
        self.command(WINGATE)
            .args(arguments)
            .stdin(Stdio::null())
            .output()
            .unwrap()
            .into()
    }

    pub fn start(&self, arguments: &[&str]) -> Child {
        self.command(WINGATE)
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    /// Wait until `wait` has written its process ID, and return it.
    pub fn wait_for_process(&self, name: &str) -> u32 {
        let read = || fs::read_to_string(self.path(name)).ok()?.parse().ok();
        wait_until(|| read().is_some());
        read().unwrap()
    }
}

pub fn read_lines(path: &Path) -> Vec<Value> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[derive(Debug)]
pub struct Finished {
    pub code: i32,
    pub output: String,
    pub errors: String,
}

impl From<Output> for Finished {
    fn from(result: Output) -> Self {
        Self {
            code: result.status.code().unwrap(),
            output: String::from_utf8_lossy(&result.stdout).into_owned(),
            errors: String::from_utf8_lossy(&result.stderr).into_owned(),
        }
    }
}

pub fn finish(process: Child) -> Finished {
    process.wait_with_output().unwrap().into()
}

pub fn wait_until(condition: impl Fn() -> bool) {
    let started = Instant::now();
    while !condition() {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "it never happened"
        );
        thread::sleep(Duration::from_millis(20));
    }
}

/// A process that has ended may still exist while somebody has a handle to it, so ask
/// whether it can be found by its program.
pub fn is_running(process_id: u32) -> bool {
    let is_listed = wingate::shared::win32::list_processes()
        .unwrap()
        .iter()
        .any(|entry| entry.process_id == process_id);
    is_listed && OpenedProcess::open(process_id).is_ok_and(|process| process.read_path().is_ok())
}

/// Copy the helper under a name that the guard takes for Node.
pub fn copy_fake_node(place: &Place) -> String {
    let program = place.path("node.exe");
    if !program.exists() {
        fs::copy(helper(), &program).unwrap();
    }
    program.to_str().unwrap().to_owned()
}

/// Put an empty `wingate.exe` in a folder of its own, and return the folder.
pub fn make_path_with_wingate(place: &Place) -> PathBuf {
    let folder = place.path("bin");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("wingate.exe"), "").unwrap();
    folder
}

pub fn current_path() -> String {
    env::var("PATH").unwrap()
}
