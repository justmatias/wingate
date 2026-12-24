//! What the programs share: settings, logs and every call to Windows.

use std::io::{self, Write};

pub mod encoding;
pub mod kills;
pub mod programs;
pub mod state;
pub mod win32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    Bash,
    PowerShell,
}

impl Shell {
    pub const ALL: [Shell; 2] = [Shell::Bash, Shell::PowerShell];

    pub fn name(self) -> &'static str {
        match self {
            Shell::Bash => "bash",
            Shell::PowerShell => "powershell",
        }
    }
}

/// Print text. Unlike `print!`, this does not crash when nobody reads the output.
pub fn show(text: &str) {
    let _ = io::stdout().write_all(text.as_bytes());
}
