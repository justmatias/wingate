// Based on bin/heavy-guard in https://github.com/LautaroAcosta/heavy-gate
// Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

use std::env;
use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;
use std::thread;

use super::processes::list_candidates;
use super::watch::Guard;
use crate::shared::show;
use crate::shared::state::find_home;
use crate::shared::win32;

const USAGE: &str = "\
Stops the biggest test or build process when memory is almost gone.

wingate-guard [--home <folder>]   keep checking
wingate-guard --once              show the free memory and what would be stopped first
wingate-guard --version           show the version
";

/// Run the program and return its exit code.
pub fn main() -> i32 {
    let arguments: Vec<String> = env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let result = match arguments.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => keep_checking(&find_home()),
        ["--home", folder] => keep_checking(Path::new(folder)),
        ["--once"] => describe().map(|text| show(&text)),
        ["--version"] => {
            show(concat!("wingate-guard ", env!("CARGO_PKG_VERSION"), "\n"));
            Ok(())
        }
        _ => {
            show(USAGE);
            Ok(())
        }
    };
    match result {
        Ok(()) => 0,
        Err(error) => {
            show(&format!("wingate-guard: {error}\n"));
            1
        }
    }
}

fn describe() -> io::Result<String> {
    let memory = win32::read_memory()?;
    let mut text = format!(
        "free RAM: {}%\nfree commit: {} MB\nwould stop first:\n",
        memory.free_percent, memory.free_commit_mb
    );
    for candidate in list_candidates()?.iter().take(5) {
        let command: String = candidate.command_line.chars().take(100).collect();
        let _ = writeln!(
            text,
            "  {}  {} MB  {command}",
            candidate.process_id, candidate.commit_mb
        );
    }
    Ok(text)
}

fn keep_checking(home: &Path) -> io::Result<()> {
    fs::create_dir_all(home)?;
    // Windows does not lock a file that is open only for appending.
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(home.join("guard.lock"))?;
    if !win32::lock_bytes(&lock, 0, 1)? {
        return Ok(()); // Another guard is already running.
    }
    let mut guard = Guard::new(home);
    loop {
        thread::sleep(guard.check());
    }
}
