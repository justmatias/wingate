use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE;

pub const AUTOMATIC_SHELL: &str = "auto";
pub const LONGEST_COMMAND_LINE: usize = 32_767;

/// The command cannot be started as written.
#[derive(Debug)]
pub struct CommandError {
    pub message: String,
    pub exit_code: i32,
}

impl CommandError {
    pub fn new(message: impl Into<String>, exit_code: i32) -> Self {
        Self {
            message: message.into(),
            exit_code,
        }
    }
}

impl fmt::Display for CommandError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

/// Encode a command so that no shell on the way can change it.
pub fn encode_command(command: &str) -> String {
    URL_SAFE.encode(command)
}

pub fn decode_command(encoded: &str) -> Result<String, CommandError> {
    URL_SAFE
        .decode(encoded)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or_else(|| CommandError::new("--encoded needs text made by wingate-hook", 2))
}

/// The length that Windows compares with its limit.
pub fn measure(command_line: &str) -> usize {
    command_line.encode_utf16().count()
}
