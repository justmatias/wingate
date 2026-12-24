// Based on bin/heavy in https://github.com/LautaroAcosta/heavy-gate
// Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::commands::describe_current_folder;
use crate::shared::state::{Settings, append_log, read_json, to_ascii_json};
use crate::shared::win32::{self, Cancellation, Memory};

// Slots are locked far past their text, so `wingate status` can still read it.
const SLOT_LOCK_OFFSET: u64 = 1 << 40;
const NOTE_INTERVAL: Duration = Duration::from_secs(30);

pub enum WaitError {
    /// The queue's files cannot be opened or locked.
    Unavailable(io::Error),
    /// The user pressed Ctrl+C.
    Cancelled,
}

impl From<io::Error> for WaitError {
    fn from(error: io::Error) -> Self {
        Self::Unavailable(error)
    }
}

/// Each waiting command locks one byte of the `line` file.
///
/// The byte's position is the arrival time, so a command is first when no byte
/// before its own is locked. A lock needs no write access and vanishes when its
/// process dies: a sandboxed command can wait, and a dead one cannot block.
pub struct Queue {
    home: PathBuf,
    slots: PathBuf,
    waiting: PathBuf,
    line: PathBuf,
}

/// A slot that is free again when this value goes away.
pub struct HeldSlot {
    pub index: u64,
    pub waited: Duration,
    path: PathBuf,
    _lock: File,
}

impl Drop for HeldSlot {
    fn drop(&mut self) {
        let _ = OpenOptions::new()
            .write(true)
            .truncate(true)
            .open(&self.path);
    }
}

impl Queue {
    pub fn open(home: &Path) -> Self {
        let queue = Self {
            home: home.to_path_buf(),
            slots: home.join("slots"),
            waiting: home.join("waiting"),
            line: home.join("line"),
        };
        // A sandbox may forbid this. The files usually exist already.
        let _ = queue.create_files();
        queue
    }

    fn create_files(&self) -> io::Result<()> {
        fs::create_dir_all(&self.slots)?;
        fs::create_dir_all(&self.waiting)?;
        let slots = (0..Settings::read(&self.home).slots).map(|index| self.find_slot(index));
        for path in slots.chain([self.line.clone()]) {
            OpenOptions::new().append(true).create(true).open(path)?;
        }
        Ok(())
    }

    fn find_slot(&self, index: u64) -> PathBuf {
        self.slots.join(format!("slot{index}"))
    }

    /// Wait in line, then hold a slot until the result is dropped.
    pub fn hold_slot(
        &self,
        command: &str,
        cancellation: &Cancellation,
    ) -> Result<HeldSlot, WaitError> {
        let started = Instant::now();
        let place = PlaceInLine::take(self, command)?;
        let mut notes = WaitNotes::new(&self.home, command, started);
        loop {
            let settings = Settings::read(&self.home);
            let memory = win32::read_memory()?;
            // Ask this first: only the first in line can start after the count.
            let is_first = place.is_first()?;
            let taken = (0..settings.slots)
                .filter(|index| self.is_slot_taken(*index))
                .count();
            // With nothing running, waiting for memory could last forever.
            let has_memory = taken == 0 || has_enough_memory(memory, &settings);
            if is_first
                && has_memory
                && let Some((index, lock)) = self.lock_free_slot(settings.slots)?
            {
                let path = self.find_slot(index);
                write_description(&path, command);
                return Ok(HeldSlot {
                    index,
                    waited: started.elapsed(),
                    path,
                    _lock: lock,
                });
            }
            let reason = if has_memory {
                "other commands are first"
            } else {
                "memory is low"
            };
            notes.report(&format!(
                "{reason}; {taken} of {} slots busy",
                settings.slots
            ));
            if cancellation.sleep(Duration::from_secs_f64(settings.poll_s)) {
                return Err(WaitError::Cancelled);
            }
        }
    }

    fn is_slot_taken(&self, index: u64) -> bool {
        let locked = File::open(self.find_slot(index))
            .and_then(|file| win32::lock_bytes(&file, SLOT_LOCK_OFFSET, 1));
        matches!(locked, Ok(false))
    }

    /// Lock the first free slot. A slot that a sandbox could not create is skipped.
    fn lock_free_slot(&self, slots: u64) -> io::Result<Option<(u64, File)>> {
        let mut failure = None;
        let mut has_usable_slot = false;
        for index in 0..slots {
            let locked = File::open(self.find_slot(index))
                .and_then(|file| Ok((win32::lock_bytes(&file, SLOT_LOCK_OFFSET, 1)?, file)));
            match locked {
                Ok((true, file)) => return Ok(Some((index, file))),
                Ok((false, _)) => has_usable_slot = true,
                Err(error) => failure = Some(error),
            }
        }
        match failure {
            Some(error) if !has_usable_slot => Err(error),
            _ => Ok(None),
        }
    }

    /// Say which slots are busy, who is waiting and how much memory is free.
    pub fn describe(&self) -> io::Result<String> {
        let settings = Settings::read(&self.home);
        let memory = win32::read_memory()?;
        let mut text = format!(
            "free RAM: {}% (needs {}%)\nfree commit: {} MB (needs {})\nslots: {}\n",
            memory.free_percent,
            settings.min_free,
            memory.free_commit_mb,
            settings.min_commit_mb,
            settings.slots
        );
        let existing = fs::read_dir(&self.slots).map_or(0, |files| files.count() as u64);
        for index in 0..settings.slots.max(existing) {
            if self.is_slot_taken(index) {
                let job = describe_job(&self.find_slot(index));
                let _ = writeln!(text, "  [{index}] busy {job}");
            } else if index < settings.slots {
                let _ = writeln!(text, "  [{index}] free");
            }
        }
        let waiting = self.list_waiting()?;
        let _ = writeln!(text, "waiting: {}", waiting.len());
        for path in waiting {
            let _ = writeln!(text, "  {}", describe_job(&path));
        }
        Ok(text)
    }

    /// Find the descriptions of waiting commands, and delete those that were left
    /// behind by commands that died.
    fn list_waiting(&self) -> io::Result<Vec<PathBuf>> {
        let Ok(files) = fs::read_dir(&self.waiting) else {
            return Ok(Vec::new());
        };
        let mut tickets: Vec<(u64, PathBuf)> = files
            .filter_map(|file| {
                let path = file.ok()?.path();
                Some((path.file_stem()?.to_str()?.parse().ok()?, path))
            })
            .collect();
        tickets.sort();
        let mut waiting = Vec::new();
        for (ticket, path) in tickets {
            if win32::lock_bytes(&File::open(&self.line)?, ticket, 1)? {
                let _ = fs::remove_file(path);
            } else {
                waiting.push(path);
            }
        }
        Ok(waiting)
    }
}

/// A command's place in line, which it leaves when this value goes away.
struct PlaceInLine {
    line: PathBuf,
    ticket: u64,
    description: PathBuf,
    _lock: File,
}

impl PlaceInLine {
    fn take(queue: &Queue, command: &str) -> io::Result<Self> {
        let lock = File::open(&queue.line)?;
        let mut ticket = read_microseconds();
        while !win32::lock_bytes(&lock, ticket, 1)? {
            ticket = read_microseconds();
        }
        let description = queue.waiting.join(format!("{ticket}.json"));
        write_description(&description, command);
        Ok(Self {
            line: queue.line.clone(),
            ticket,
            description,
            _lock: lock,
        })
    }

    fn is_first(&self) -> io::Result<bool> {
        win32::lock_bytes(&File::open(&self.line)?, 0, self.ticket)
    }
}

impl Drop for PlaceInLine {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.description);
    }
}

/// Tells the agent why its command has not started yet.
struct WaitNotes<'a> {
    home: &'a Path,
    command: &'a str,
    started: Instant,
    last_note: Option<Instant>,
}

impl<'a> WaitNotes<'a> {
    fn new(home: &'a Path, command: &'a str, started: Instant) -> Self {
        Self {
            home,
            command,
            started,
            last_note: None,
        }
    }

    fn report(&mut self, reason: &str) {
        match self.last_note {
            Some(last_note) if last_note.elapsed() < NOTE_INTERVAL => return,
            Some(_) => {}
            None => append_log(
                &self.home.join("log.jsonl"),
                "queued",
                json!({"command": self.command, "folder": describe_current_folder()}),
            ),
        }
        self.last_note = Some(Instant::now());
        tell(&format!(
            "waiting ({reason}), {}s so far. Do not cancel or retry. See: wingate status",
            self.started.elapsed().as_secs()
        ));
    }
}

pub fn tell(message: &str) {
    // Unlike `eprintln!`, this does not crash when nobody reads the output.
    let _ = io::stderr().write_all(
        format!(
            "[wingate] {message}
"
        )
        .as_bytes(),
    );
}

fn has_enough_memory(memory: Memory, settings: &Settings) -> bool {
    memory.free_percent >= settings.min_free && memory.free_commit_mb >= settings.min_commit_mb
}

fn read_clock() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn read_microseconds() -> u64 {
    u64::try_from(read_clock().as_micros()).unwrap_or(u64::MAX)
}

fn write_description(path: &Path, command: &str) {
    let description = json!({
        "command": command,
        "folder": describe_current_folder(),
        "since": read_clock().as_secs_f64(),
    });
    let _ = fs::write(path, to_ascii_json(&description));
}

fn describe_job(path: &Path) -> String {
    let data = read_json(path);
    let read = |name: &str| {
        data.get(name)
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_owned()
    };
    let now = read_clock().as_secs_f64();
    let since = data.get("since").and_then(Value::as_f64).unwrap_or(now);
    let command: String = read("command")
        .replace('\n', "\\n")
        .chars()
        .take(120)
        .collect();
    format!(
        "{:>6.0}s  {}  $ {command}",
        (now - since).floor(),
        read("folder")
    )
}
