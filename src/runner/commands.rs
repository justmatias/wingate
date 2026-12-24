use std::env;
use std::path::{Path, PathBuf};

use crate::shared::Shell;
use crate::shared::errors::CommandError;
use crate::shared::programs::{ends_with_ignoring_case, find_folder, find_program, read_variable};

#[derive(Debug)]
pub struct StartableCommand {
    pub label: String,
    pub executable: PathBuf,
    pub command_line: String,
}

pub fn prepare_program(arguments: &[String]) -> Result<StartableCommand, CommandError> {
    let name = &arguments[0];
    let program = find_program(name)
        .ok_or_else(|| CommandError::new(format!("command not found: {name}"), 127))?;
    let text = program.to_string_lossy().into_owned();
    if [".cmd", ".bat"]
        .iter()
        .any(|ending| ends_with_ignoring_case(&text, ending))
    {
        return prepare_batch_file(&text, arguments);
    }
    let words = std::iter::once(text.as_str()).chain(arguments[1..].iter().map(String::as_str));
    Ok(StartableCommand {
        label: arguments.join(" "),
        executable: program,
        command_line: words.map(quote).collect::<Vec<_>>().join(" "),
    })
}

/// Quote a word as Microsoft's C runtime expects, which is what most programs use.
fn quote(word: &str) -> String {
    let needs_quotes = word.is_empty() || word.contains([' ', '\t']);
    let mut quoted = String::new();
    let mut backslashes = 0;
    for character in word.chars() {
        if character == '\\' {
            backslashes += 1;
        } else {
            if character == '"' {
                quoted.push_str(&"\\".repeat(backslashes + 1));
            }
            backslashes = 0;
        }
        quoted.push(character);
    }
    if needs_quotes {
        let ending = "\\".repeat(backslashes);
        return format!("\"{quoted}{ending}\"");
    }
    quoted
}

fn prepare_batch_file(
    program: &str,
    arguments: &[String],
) -> Result<StartableCommand, CommandError> {
    let mut words = vec![format!("\"{program}\"")];
    for argument in &arguments[1..] {
        words.push(quote_for_batch(argument)?);
    }
    let command_processor = read_variable("COMSPEC").map_or_else(
        || find_folder("SYSTEMROOT", r"C:\Windows").join(r"System32\cmd.exe"),
        PathBuf::from,
    );
    Ok(StartableCommand {
        label: arguments.join(" "),
        executable: command_processor,
        command_line: format!("cmd.exe /d /v:off /s /c \"{}\"", words.join(" ")),
    })
}

fn quote_for_batch(argument: &str) -> Result<String, CommandError> {
    if argument.contains(['"', '%', '\r', '\n', '\0']) {
        return Err(CommandError::new(
            format!(
                "cannot pass this argument to a .cmd file safely: {argument:?}. \
                 It has a quote (\"), a percent sign (%) or a line break"
            ),
            2,
        ));
    }
    let is_plain = |character: char| character.is_alphanumeric() || "_.:/\\@+-".contains(character);
    if !argument.is_empty() && argument.chars().all(is_plain) {
        return Ok(argument.to_owned());
    }
    // A backslash before the closing quote would escape it, so double it.
    let trailing_backslashes = &argument[argument.trim_end_matches('\\').len()..];
    Ok(format!("\"{argument}{trailing_backslashes}\""))
}

pub fn recognize_shell(path: &Path) -> Option<Shell> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    match name.as_str() {
        "bash.exe" | "sh.exe" => Some(Shell::Bash),
        "powershell.exe" | "pwsh.exe" => Some(Shell::PowerShell),
        _ => None,
    }
}

/// The current folder, for logs and descriptions.
pub fn describe_current_folder() -> String {
    env::current_dir().unwrap_or_default().display().to_string()
}
