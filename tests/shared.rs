mod common;

use std::fs::{self, File};
use std::path::Path;
use std::process;
use std::thread;

use common::{Place, helper, is_running, wait_until};
use serde_json::{Value, json};
use wingate::shared::kills::{Kill, find_kill};
use wingate::shared::programs::find_program;
use wingate::shared::state::{Settings, append_log, to_ascii_json};
use wingate::shared::win32::{
    Cancellation, Job, OpenedProcess, lock_bytes, read_memory, start_process,
};

#[test]
fn settings_are_defaults_when_file_is_missing_or_broken() {
    let place = Place::new();
    assert_eq!(Settings::read(&place.home()), Settings::default());
    fs::write(place.home().join("config.json"), "{").unwrap();
    assert_eq!(Settings::read(&place.home()), Settings::default());
}

#[test]
fn settings_are_used_when_valid() {
    let place = Place::new();
    place.write_settings(&json!({"slots": 3, "poll_s": 0.5, "guard_dry_run": true, "x": 1}));
    let expected = Settings {
        slots: 3,
        poll_s: 0.5,
        guard_dry_run: true,
        ..Settings::default()
    };
    assert_eq!(Settings::read(&place.home()), expected);
}

#[test]
fn settings_survive_when_a_windows_program_marks_the_file() {
    let place = Place::new();
    fs::write(place.home().join("config.json"), "\u{feff}{\"slots\": 3}").unwrap();
    assert_eq!(Settings::read(&place.home()).slots, 3);
}

#[test]
fn setting_is_default_when_value_is_wrong() {
    let place = Place::new();
    for wrong in [
        json!({"slots": 0}),
        json!({"slots": true}),
        json!({"slots": "3"}),
        json!({"min_free": -1}),
        json!({"poll_s": 0}),
        json!({"poll_s": 1e9}),
        json!({"guard_dry_run": 1}),
    ] {
        place.write_settings(&wrong);
        assert_eq!(
            Settings::read(&place.home()),
            Settings::default(),
            "{wrong}"
        );
    }
}

#[test]
fn settings_are_unchanged_when_written_and_read() {
    let place = Place::new();
    let settings = Settings {
        slots: 7,
        kill_min_mb: 1,
        ..Settings::default()
    };
    place.write_settings(&settings.to_json());
    assert_eq!(Settings::read(&place.home()), settings);
}

#[test]
fn logging_is_skipped_when_file_cannot_be_written() {
    let place = Place::new();
    append_log(&place.path("missing").join("log.jsonl"), "start", json!({}));
    assert!(!place.path("missing").exists());
}

#[test]
fn every_line_survives_when_many_write_to_a_log_at_once() {
    let place = Place::new();
    let log = place.home().join("log.jsonl");
    thread::scope(|scope| {
        for writer in 0..8 {
            let log = &log;
            scope.spawn(move || {
                for line in 0..200 {
                    append_log(
                        log,
                        "start",
                        json!({"command": "é".repeat(line), "by": writer}),
                    );
                }
            });
        }
    });
    assert_eq!(place.read_log("log.jsonl").len(), 8 * 200);
}

#[test]
fn json_is_ascii_when_text_is_not() {
    let value = json!({"é": "✓ 🎉 \" \\ \n"});
    let text = to_ascii_json(&value);
    assert!(text.is_ascii());
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), value);
}

#[test]
fn kill_is_found_when_log_was_replaced() {
    let place = Place::new();
    let log = place.home().join("guard.jsonl");
    let entry = json!({"event": "kill", "job": "j", "process_id": 1, "commit_mb": 2});
    fs::write(&log, format!("broken\n{entry}\n")).unwrap();
    assert_eq!(
        find_kill(&log, 10_000, "j"),
        Some(Kill {
            process_id: 1,
            commit_mb: 2
        })
    );
    assert_eq!(find_kill(&log, 0, "other"), None);
}

#[test]
fn kill_is_ignored_when_it_is_older_than_the_job() {
    let place = Place::new();
    let log = place.home().join("guard.jsonl");
    let entry = json!({"event": "kill", "job": "j", "process_id": 1, "commit_mb": 2});
    fs::write(&log, format!("{entry}\n")).unwrap();
    assert_eq!(
        find_kill(&log, fs::metadata(&log).unwrap().len(), "j"),
        None
    );
}

#[test]
fn program_is_found_when_its_extension_is_left_out() {
    let found = find_program("cmd").unwrap();
    assert!(found.ends_with("cmd.exe"));
    let full = found.with_extension("");
    assert_eq!(find_program(full.to_str().unwrap()), Some(found));
    assert_eq!(find_program("no-such-program"), None);
}

fn open(path: &Path) -> File {
    File::open(path).unwrap()
}

#[test]
fn lock_is_refused_until_the_other_handle_is_closed() {
    let place = Place::new();
    let path = place.path("lock");
    fs::write(&path, "").unwrap();
    let (first, second) = (open(&path), open(&path));
    assert!(lock_bytes(&first, 1 << 40, 1).unwrap());
    assert!(!lock_bytes(&second, 1 << 40, 1).unwrap());
    assert!(!lock_bytes(&second, 0, 1 << 41).unwrap());
    assert!(lock_bytes(&second, 0, 1 << 40).unwrap());
    drop(first);
    assert!(lock_bytes(&second, 1 << 40, 1).unwrap());
}

/// The queue would wait forever if an error looked like a busy slot.
#[test]
fn locking_fails_when_windows_reports_an_error() {
    let place = Place::new();
    fs::write(place.path("lock"), "").unwrap();
    assert!(lock_bytes(&open(&place.path("lock")), u64::MAX, 2).is_err());
}

#[test]
fn memory_is_in_range_when_read() {
    assert!(read_memory().unwrap().free_percent <= 100);
}

#[test]
fn process_is_in_job_and_ends_with_it() {
    let place = Place::new();
    let name = format!("wingate-test-{}", process::id());
    let job = Job::create(&name).unwrap();
    let helper = helper();
    let start = |file: &str| {
        let line = format!("\"{helper}\" nest \"{}\" 0", place.text(file));
        let process = start_process(Path::new(&helper), &line, Some(&job)).unwrap();
        let child = place.wait_for_process(file);
        assert!(
            OpenedProcess::open(child)
                .unwrap()
                .is_in_job(&name)
                .unwrap()
        );
        (process, child)
    };
    let (process, child) = start("first");
    assert_eq!(job.count_processes().unwrap(), 2);
    job.stop_processes(9).unwrap();
    assert_eq!(
        process.wait(&Cancellation::listen().unwrap()).unwrap(),
        Some(9)
    );
    wait_until(|| !is_running(child));

    let (process, child) = start("second");
    drop(job);
    wait_until(|| !is_running(child) && !is_running(process.id));
}

#[test]
fn process_details_are_read_when_it_belongs_to_the_user() {
    let process = OpenedProcess::open(process::id()).unwrap();
    assert!(process.has_current_user().unwrap());
    assert!(process.read_commit_bytes().unwrap() > 0);
    assert!(process.read_command_line().unwrap().contains("shared"));
    assert_eq!(
        process.read_path().unwrap(),
        std::env::current_exe().unwrap()
    );
    assert!(!process.is_in_job("wingate-test-missing").unwrap());
}

#[test]
fn opening_fails_when_process_does_not_exist() {
    assert!(OpenedProcess::open(0x7FFF_FFFC).is_err());
}
