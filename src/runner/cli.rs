// Based on bin/heavy in https://github.com/LautaroAcosta/heavy-gate
// Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

use std::env;
use std::fs;
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;

use super::commands::{StartableCommand, describe_current_folder, prepare_program};
use super::hold::{hold, is_in_queued_command, keep};
use super::queue::{HeldSlot, Queue, WaitError, tell};
use crate::shared::errors::CommandError;
use crate::shared::kills::{CUT_SHORT_EXIT_CODE, KEEP_OPTION, find_kill, name_job};
use crate::shared::show;
use crate::shared::state::{append_log, find_home};
use crate::shared::win32::{self, Cancellation, Job};

const USAGE: &str = "\
Makes a heavy command wait its turn, then runs it.

wingate <command> [args...]   wait for a free slot, then run the command
wingate -- <command> [args]   the same, for a command that is named like an option
wingate hold [id]; <commands>  in a shell: wait for a slot, and hold it until the shell ends
wingate status                show the slots, the line and the free memory
wingate --version             show the version
";
const CANCELLED_EXIT_CODE: u32 = 130;
const CANNOT_START_EXIT_CODE: i32 = 126;
const STOPPED_EXIT_CODE: u32 = 1;
const CLEANUP_LIMIT: Duration = Duration::from_secs(5);
const HELD_VARIABLE: &str = "WINGATE_HELD";

/// Run the program and return its exit code.
pub fn main() -> i32 {
    let arguments: Vec<String> = env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let result = match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] | ["-h" | "--help" | "--"] => {
            show(USAGE);
            return 0;
        }
        ["--version"] => {
            show(concat!("wingate ", env!("CARGO_PKG_VERSION"), "\n"));
            return 0;
        }
        ["status"] => return show_status(),
        ["--", ..] => prepare_program(&arguments[1..]),
        ["hold", ref id @ ..] => {
            hold(id.first().unwrap_or(&""));
            return 0;
        }
        // The guard reads the ID from this command line.
        [KEEP_OPTION, _id, ref shells @ ..] => return i32::from(keep(shells).is_err()),
        [option, ..] if option.starts_with('-') => {
            Err(CommandError::new(format!("unknown option: {option}"), 2))
        }
        _ => prepare_program(&arguments),
    };
    match result {
        Ok(command) => run_command(&find_home(), &command).unwrap_or_else(|error| {
            tell(&format!("cannot start the command: {error}"));
            CANNOT_START_EXIT_CODE
        }),
        Err(error) => {
            tell(&error.to_string());
            error.exit_code
        }
    }
}

fn show_status() -> i32 {
    match Queue::open(&find_home()).describe() {
        Ok(text) => {
            show(&text);
            0
        }
        Err(error) => {
            tell(&format!("cannot read the queue: {error}"));
            1
        }
    }
}

fn run_command(home: &Path, command: &StartableCommand) -> io::Result<i32> {
    let cancellation = Cancellation::listen()?;
    if env::var(HELD_VARIABLE).is_ok_and(|value| value == "1") || is_in_queued_command(home) {
        let process = win32::start_process(&command.executable, &command.command_line, None)?;
        let exit_code = process.wait(&cancellation)?;
        return Ok(exit_code.unwrap_or(CANCELLED_EXIT_CODE).cast_signed());
    }
    let slot = match Queue::open(home).hold_slot(&command.label, &cancellation) {
        Ok(slot) => Some(slot),
        Err(WaitError::Cancelled) => return Ok(CANCELLED_EXIT_CODE.cast_signed()),
        Err(WaitError::Unavailable(error)) => {
            tell(&format!(
                "running without waiting, because the queue cannot be used: {error}"
            ));
            None
        }
    };
    if let Some(slot) = &slot
        && slot.waited >= Duration::from_secs(1)
    {
        tell(&format!(
            "starting after {}s in line",
            slot.waited.as_secs()
        ));
    }
    run_job(home, command, slot.as_ref(), &cancellation).map(u32::cast_signed)
}

fn run_job(
    home: &Path,
    command: &StartableCommand,
    slot: Option<&HeldSlot>,
    cancellation: &Cancellation,
) -> io::Result<u32> {
    let (log, guard_log) = (home.join("log.jsonl"), home.join("guard.jsonl"));
    let guard_log_size = fs::metadata(&guard_log).map_or(0, |details| details.len());
    let started = Instant::now();
    let slot_index = slot.map(|slot| slot.index);
    append_log(
        &log,
        "start",
        json!({
            "command": command.label,
            "folder": describe_current_folder(),
            "slot": slot_index,
            "waited_s": round(slot.map_or(Duration::ZERO, |slot| slot.waited)),
        }),
    );
    let job_name = name_job(home, std::process::id());
    let exit_code = run_in_job(command, &job_name, cancellation)?;
    append_log(
        &log,
        "end",
        json!({
            "command": command.label,
            "slot": slot_index,
            "exit_code": exit_code.unwrap_or(CANCELLED_EXIT_CODE),
            "duration_s": round(started.elapsed()),
        }),
    );
    Ok(exit_code.map_or(CANCELLED_EXIT_CODE, |exit_code| {
        apply_guard_decision(&guard_log, guard_log_size, &job_name, exit_code)
    }))
}

fn round(duration: Duration) -> f64 {
    (duration.as_secs_f64() * 10.0).round() / 10.0
}

/// Run the command and stop every process it leaves behind. Returns `None` if the
/// user cancels.
fn run_in_job(
    command: &StartableCommand,
    job_name: &str,
    cancellation: &Cancellation,
) -> io::Result<Option<u32>> {
    // A `wingate` inside the command must not wait for the slot that this one holds.
    win32::set_variable(HELD_VARIABLE, "1");
    let job = Job::create(job_name)?;
    let process = win32::start_process(&command.executable, &command.command_line, Some(&job))?;
    let exit_code = process.wait(cancellation)?;
    let leftover_code = if exit_code.is_some() {
        STOPPED_EXIT_CODE
    } else {
        CANCELLED_EXIT_CODE
    };
    job.stop_processes(leftover_code)?;
    let deadline = Instant::now() + CLEANUP_LIMIT;
    while job.count_processes()? > 0 && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    Ok(exit_code)
}

fn apply_guard_decision(guard_log: &Path, offset: u64, job_name: &str, exit_code: u32) -> u32 {
    let Some(kill) = find_kill(guard_log, offset, job_name) else {
        return exit_code;
    };
    let note = format!(
        "wingate-guard killed process {} ({} MB) in this command, because the PC was \
         almost out of memory.",
        kill.process_id, kill.commit_mb
    );
    if exit_code == 0 {
        tell(&format!(
            "{note} The command still returned 0, but some output may be missing: check \
             that it is complete."
        ));
        return 0;
    }
    tell(&format!(
        "{note} This is not a test failure. Retry later, before changing any code or tests \
         (see: wingate status). Using fewer workers also helps. If it fails again without \
         this message, the failure is real. Exit code {CUT_SHORT_EXIT_CODE} (the command \
         returned {exit_code})."
    ));
    CUT_SHORT_EXIT_CODE
}
