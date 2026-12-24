//! `wingate hold`: makes the rest of a shell command wait its turn.
//!
//! An agent runs `wingate hold 3f2a91; npm test`. The first part must end before the
//! second starts, but the slot must stay taken until the second ends. So `hold` starts a
//! keeper: another `wingate` that waits in line, tells `hold` to end when it has a slot,
//! and keeps the slot until the shell ends.
//!
//! The keeper has no access to the output of the shell. Whoever reads that output may
//! wait until nobody can write to it, which would be forever.

use std::env;
use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{self, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::json;
use windows_sys::Win32::System::Threading::DETACHED_PROCESS;

use super::commands::{describe_current_folder, recognize_shell};
use super::queue::{Queue, WaitError, tell};
use crate::shared::kills::{KEEP_OPTION, find_queue_process, name_job};
use crate::shared::state::{append_log, find_home};
use crate::shared::win32::{Job, OpenedProcess, keep_own_streams, list_ancestors};

const HOLD_COMMAND: &str = "wingate hold";
const LONGEST_LABEL: usize = 500;
/// What the keeper says when it has a slot.
const READY: &str = "ready";

/// Wait for a slot that the calling shell then holds. The rest of the command must run
/// in any case, so problems are only reported.
pub fn hold(id: &str) {
    if let Err(error) = start_keeper(id) {
        tell(&format!("running without waiting: {error}"));
    }
}

fn start_keeper(id: &str) -> io::Result<()> {
    if is_in_queued_command(&find_home()) {
        return Ok(());
    }
    let shells = find_calling_shells()?;
    if shells.is_empty() {
        let message = "`wingate hold` works only inside a shell command";
        return Err(io::Error::other(message));
    }
    keep_own_streams()?;
    let mut keeper = Command::new(env::current_exe()?)
        .args([KEEP_OPTION, id])
        .args(shells.iter().map(u32::to_string))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(DETACHED_PROCESS)
        .spawn()?;
    // Pass its notes on until it is our turn. If the keeper dies, this ends too.
    let notes = keeper.stderr.take().ok_or(io::ErrorKind::BrokenPipe)?;
    for note in BufReader::new(notes).lines() {
        let note = note?;
        if note == READY {
            break;
        }
        let _ = writeln!(io::stderr(), "{note}");
    }
    Ok(())
}

/// Whether a `wingate` above us already holds a slot of this queue for this command.
pub fn is_in_queued_command(home: &Path) -> bool {
    OpenedProcess::open(process::id())
        .is_ok_and(|current| find_queue_process(&current, home).is_some())
}

/// Find the shells right above this process, nearest first. Git Bash starts a copy of
/// itself for each program, so there may be several.
fn find_calling_shells() -> io::Result<Vec<u32>> {
    let ancestors = list_ancestors()?.into_iter();
    let shells = ancestors.take_while(|(_, path)| recognize_shell(path).is_some());
    Ok(shells.map(|(process_id, _)| process_id).collect())
}

/// Hold a slot until the last of `shells`, the one that runs the command, ends.
pub fn keep(shells: &[&str]) -> io::Result<()> {
    let shells = shells
        .iter()
        .map(|id| id.parse().map_err(io::Error::other))
        .map(|id| OpenedProcess::open_for_watching(id?))
        .collect::<io::Result<Vec<OpenedProcess>>>()?;
    let shell = shells.last().ok_or(io::ErrorKind::InvalidInput)?;
    let home = find_home();
    let label = read_label(&shell.read_command_line().unwrap_or_default());
    let slot = match Queue::open(&home).hold_slot(&label, &shell.when_ended()) {
        Ok(slot) => Some(slot),
        Err(WaitError::Cancelled) => return Ok(()),
        Err(WaitError::Unavailable(error)) => {
            tell(&format!(
                "running without waiting, because the queue cannot be used: {error}"
            ));
            None
        }
    };
    // The guard finds the command by this job. Unlike the job of `wingate <command>`, it
    // stops nothing: the shell may leave a server running on purpose.
    let job = Job::create_for_finding(&name_job(&home, process::id()))?;
    for shell in &shells {
        // The nearest one is a copy that may have ended already.
        let _ = job.add(shell);
    }
    let log = home.join("log.jsonl");
    let index = slot.as_ref().map(|slot| slot.index);
    let waited = slot.as_ref().map_or(Duration::ZERO, |slot| slot.waited);
    append_log(
        &log,
        "start",
        json!({
            "command": label,
            "folder": describe_current_folder(),
            "slot": index,
            "waited_s": waited.as_secs(),
        }),
    );
    if waited >= Duration::from_secs(1) {
        tell(&format!("starting after {}s in line", waited.as_secs()));
    }
    // A folder cannot be deleted while a process is in it.
    let _ = env::set_current_dir(&home);
    let started = Instant::now();
    let _ = writeln!(io::stderr(), "{READY}");
    shell.when_ended().wait();
    append_log(
        &log,
        "end",
        json!({
            "command": label,
            "slot": index,
            "duration_s": started.elapsed().as_secs(),
        }),
    );
    Ok(())
}

/// Find the agent's command in the command line of its shell, for people to read.
fn read_label(command_line: &str) -> String {
    let command = match command_line.split_once(HOLD_COMMAND) {
        Some((_, rest)) => rest.split_once("; ").map_or(rest, |(_, command)| command),
        None => command_line,
    };
    // Claude wraps the command: `eval '<command>' < /dev/null`, and more after it.
    let command = command.split("' < /dev/null").next().unwrap_or(command);
    command.chars().take(LONGEST_LABEL).collect()
}
