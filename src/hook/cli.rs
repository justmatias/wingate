// Based on bin/heavy-hook in https://github.com/LautaroAcosta/heavy-gate
// Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

use std::env;
use std::io::{self, Read};
use std::panic;

use serde_json::{Value, json};

use super::answers::{answer_claude, answer_codex, answer_gemini};
use crate::shared::show;
use crate::shared::state::{append_log, find_home, to_ascii_json};

const USAGE: &str = "\
Decides which commands of an agent wait in line. The agent runs it before each command.

wingate-hook <claude|codex|gemini>   read an event, and print the answer if there is one
wingate-hook --version               show the version
";

/// Run the program and return its exit code. That is always 0: a broken hook must not
/// stop the agent from working.
pub fn main() -> i32 {
    let answer: fn(&Value) -> Option<Value> = match env::args().nth(1).as_deref() {
        Some("claude") => answer_claude,
        Some("codex") => answer_codex,
        Some("gemini") => answer_gemini,
        Some("--version") => {
            show(concat!("wingate-hook ", env!("CARGO_PKG_VERSION"), "\n"));
            return 0;
        }
        _ => {
            show(USAGE);
            return 0;
        }
    };
    panic::set_hook(Box::new(|information| {
        log_failure(&information.to_string());
    }));
    let _ = panic::catch_unwind(|| match read_event() {
        Ok(event) => {
            if let Some(answer) = answer(&event) {
                show(&to_ascii_json(&answer));
            }
        }
        Err(error) => log_failure(&error.to_string()),
    });
    0
}

fn read_event() -> io::Result<Value> {
    let mut text = String::new();
    io::stdin().read_to_string(&mut text)?;
    Ok(serde_json::from_str(text.trim_start_matches('\u{feff}'))?)
}

fn log_failure(error: &str) {
    let log = find_home().join("log.jsonl");
    append_log(&log, "hook_failed", json!({"error": error}));
}
