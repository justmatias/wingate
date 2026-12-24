use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::shared::Shell;
use crate::shared::encoding::{AUTOMATIC_SHELL, CommandError, LONGEST_COMMAND_LINE, measure};
use crate::shared::programs::{ends_with_ignoring_case, find_folder, find_program, read_variable};
use crate::shared::win32;

// PowerShell itself would turn exit code 7 into 1.
const KEEP_EXIT_CODE: &str = "\n$wingateSucceeded = $?\
    \nif ($null -ne $LASTEXITCODE) { exit $LASTEXITCODE }\
    \nif (-not $wingateSucceeded) { exit 1 }";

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
    let command_processor = read_variable("COMSPEC")
        .map_or_else(|| find_system_folder().join("cmd.exe"), PathBuf::from);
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

pub fn prepare_shell_command(
    shell_name: &str,
    command: &str,
) -> Result<StartableCommand, CommandError> {
    let (shell, program) = choose_shell(shell_name)?;
    let quoted_program = quote(&program.to_string_lossy());
    let command_line = match shell {
        Shell::Bash => format!("{quoted_program} -c {}", quote_for_bash(command)),
        Shell::PowerShell => format!(
            "{quoted_program} -NoProfile -NonInteractive -Command {}",
            quote(&format!("{command}{KEEP_EXIT_CODE}"))
        ),
    };
    if measure(&command_line) >= LONGEST_COMMAND_LINE {
        return Err(CommandError::new("the command is too long for Windows", 2));
    }
    Ok(StartableCommand {
        label: command.to_owned(),
        executable: program,
        command_line,
    })
}

fn quote_for_bash(text: &str) -> String {
    // Git Bash halves every pair of backslashes, not only those before a quote.
    format!("\"{}\"", text.replace('\\', r"\\").replace('"', "\\\""))
}

/// Use the very shell that called us. Otherwise, find one of the same kind.
fn choose_shell(shell_name: &str) -> Result<(Shell, PathBuf), CommandError> {
    let system_folder = find_system_folder();
    // The bash.exe in System32 opens WSL.
    let wsl = system_folder.join("bash.exe");
    let ancestors = win32::list_ancestor_paths().unwrap_or_default();
    for path in ancestors {
        let Some(shell) = recognize_shell(&path) else {
            continue;
        };
        if path.as_os_str().eq_ignore_ascii_case(&wsl) {
            continue;
        }
        if shell_name == AUTOMATIC_SHELL || shell_name == shell.name() {
            return Ok((shell, path));
        }
    }
    if shell_name == Shell::Bash.name() {
        return Ok((Shell::Bash, find_git_bash()?));
    }
    if shell_name == Shell::PowerShell.name() {
        let program = system_folder.join(r"WindowsPowerShell\v1.0\powershell.exe");
        return Ok((Shell::PowerShell, program));
    }
    Err(CommandError::new(
        format!("cannot tell which shell to use for --shell {shell_name}"),
        2,
    ))
}

fn recognize_shell(path: &Path) -> Option<Shell> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    match name.as_str() {
        "bash.exe" | "sh.exe" => Some(Shell::Bash),
        "powershell.exe" | "pwsh.exe" => Some(Shell::PowerShell),
        _ => None,
    }
}

fn find_git_bash() -> Result<PathBuf, CommandError> {
    let configured = read_variable("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from);
    let beside_git = find_program("git").map(|git| resolve(&git));
    let beside_git = beside_git
        .iter()
        .flat_map(|git| git.ancestors().skip(1))
        .map(|folder| folder.join(r"bin\bash.exe"));
    let installed = find_folder("PROGRAMFILES", r"C:\Program Files").join(r"Git\bin\bash.exe");
    configured
        .into_iter()
        .chain(beside_git)
        .chain([installed])
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| CommandError::new("cannot find Git Bash", 127))
}

fn find_system_folder() -> PathBuf {
    find_folder("SYSTEMROOT", r"C:\Windows").join("System32")
}

/// Follow links. The result has no `\\?\`, which Git Bash does not understand.
fn resolve(path: &Path) -> PathBuf {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = resolved.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => resolved,
    }
}

/// The current folder, for logs and descriptions.
pub fn describe_current_folder() -> String {
    env::current_dir().unwrap_or_default().display().to_string()
}
