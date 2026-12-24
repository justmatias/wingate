// Based on bin/heavy-hook in https://github.com/LautaroAcosta/heavy-gate
// Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

use crate::shared::Shell;

const HEAVY_PROGRAMS: [&str; 10] = [
    "jest", "vitest", "tsc", "eslint", "mocha", "stryker", "pytest", "mypy", "pylint", "pyright",
];
const HEAVY_PYTHON_MODULES: [&str; 4] = ["pytest", "mypy", "pylint", "pyright"];
const HEAVY_SCRIPTS: [&str; 10] = [
    "test",
    "build",
    "lint",
    "typecheck",
    "type-check",
    "tsc",
    "check",
    "e2e",
    "ci",
    "mutation",
];
const HEAVY_NODE_FILES: [&str; 6] = ["jest", "vitest", "tsc", "lerna", "nx", "eslint"];
const LIGHT_NX: [&str; 10] = [
    "graph", "show", "report", "list", "reset", "daemon", "serve", "dev", "start", "watch",
];
const WRAPPERS: [&str; 7] = ["env", "time", "exec", "nice", "command", "nohup", "timeout"];
const SHELL_KEYWORDS: [&str; 10] = [
    "if", "then", "else", "elif", "while", "until", "do", "!", "{", ".",
];
// Options that may come before the program of uv or uvx, or the task of poe. Any other
// option, such as `uv run --script`, may change what runs, so it is not read.
const UV_OPTIONS_WITH_VALUE: [&str; 17] = [
    "--with",
    "-w",
    "--with-editable",
    "--with-requirements",
    "--from",
    "--package",
    "--extra",
    "--group",
    "--only-group",
    "--no-group",
    "--python",
    "-p",
    "--directory",
    "--project",
    "--env-file",
    "--index",
    "--default-index",
];
const UV_SWITCHES: [&str; 18] = [
    "--frozen",
    "--locked",
    "--no-sync",
    "--isolated",
    "--no-project",
    "--active",
    "--all-packages",
    "--all-extras",
    "--no-dev",
    "--dev",
    "--exact",
    "--offline",
    "--no-cache",
    "-n",
    "--quiet",
    "-q",
    "--verbose",
    "-v",
];
const POE_OPTIONS_WITH_VALUE: [&str; 5] = ["--directory", "-C", "--executor", "-e", "--root"];
const POE_SWITCHES: [&str; 6] = ["--quiet", "-q", "--verbose", "-v", "--ansi", "--no-ansi"];
// The commands of Cargo that compile, and so need much memory.
const HEAVY_CARGO_COMMANDS: [&str; 12] = [
    "build", "b", "check", "c", "clippy", "test", "t", "bench", "doc", "d", "install", "nextest",
];
// Options that may come before the command of Cargo, and whose value is the next word.
const CARGO_OPTIONS_WITH_VALUE: [&str; 4] = ["--color", "--config", "-C", "-Z"];
// Options of npm and pnpm whose value is the next word.
const OPTIONS_WITH_VALUE: [&str; 9] = [
    "--filter",
    "-F",
    "--prefix",
    "--dir",
    "-C",
    "--cwd",
    "--workspace",
    "--package",
    "-p",
];

pub fn is_heavy(command: &str, shell: Shell) -> bool {
    let ends_at_once = |words: &[String]| {
        words
            .iter()
            .any(|word| word == "--version" || word == "--help")
    };
    split_commands(command, shell)
        .iter()
        .any(|words| is_heavy_tool(words) && !is_watcher(words) && !ends_at_once(words))
}

/// Whether a part of the command runs until somebody stops it, such as `npm start`.
pub fn is_endless(command: &str, shell: Shell) -> bool {
    split_commands(command, shell)
        .iter()
        .any(|words| is_endless_command(words))
}

fn is_endless_command(words: &[String]) -> bool {
    let words = strip_prefixes(words);
    let [program, arguments @ ..] = words else {
        return false;
    };
    if is_watcher(words) && is_heavy_tool(words) {
        return true;
    }
    let program = read_program_name(program);
    let rest = drop_options(arguments, &program);
    let first = rest.first().map_or("", String::as_str);
    let runs_until_stopped = |name: &str| {
        let mut parts = name.split([':', '-']);
        let is_server = matches!(parts.next(), Some("start" | "dev" | "serve" | "preview"));
        is_server || name.split([':', '-']).any(|part| part == "watch")
    };
    match program.as_str() {
        "npx" | "bunx" | "pnpx" => is_endless_command(&rest),
        "nest" | "nx" | "next" | "vite" => runs_until_stopped(first),
        // What `cargo run` starts may be a server.
        "cargo" => matches!(find_cargo_command(arguments), "run" | "r" | "watch"),
        "npm" | "pnpm" | "yarn" | "bun" => match first {
            "exec" | "dlx" => is_endless_command(&rest[1..]),
            "run" | "run-script" => rest.get(1).is_some_and(|script| runs_until_stopped(script)),
            script => runs_until_stopped(script),
        },
        _ => false,
    }
}

/// Split shell code into simple commands, each a list of words.
///
/// Quoted text stays whole: `grep 'a|jest' x` is one command, not two.
fn split_commands(text: &str, shell: Shell) -> Vec<Vec<String>> {
    let mut splitter = Splitter {
        text: text.chars().collect(),
        shell,
        position: 0,
        commands: Vec::new(),
        words: Vec::new(),
        word: None,
        heredoc_ends: Vec::new(),
    };
    while splitter.position < splitter.text.len() {
        splitter.read_next();
    }
    splitter.end_command();
    splitter.commands
}

struct Splitter {
    text: Vec<char>,
    shell: Shell,
    position: usize,
    commands: Vec<Vec<String>>,
    words: Vec<String>,
    word: Option<String>,
    heredoc_ends: Vec<String>,
}

impl Splitter {
    fn read_next(&mut self) {
        if self.skip_heredoc_start() || self.skip_here_string() || self.skip_comment() {
            return;
        }
        let character = self.text[self.position];
        self.position += 1;
        if character == self.escape() {
            self.read_escaped();
        } else if matches!(character, '\'' | '"') {
            self.read_quoted(character);
        } else if self.is_separator(character) {
            self.end_command();
            if character == '\n' {
                self.skip_heredocs();
            }
        } else if character.is_whitespace() || matches!(character, '<' | '>') {
            self.end_word();
        } else {
            self.append(character);
        }
    }

    fn is_bash(&self) -> bool {
        self.shell == Shell::Bash
    }

    fn escape(&self) -> char {
        if self.is_bash() { '\\' } else { '`' }
    }

    fn is_separator(&self, character: char) -> bool {
        match character {
            ';' | '&' | '|' | '(' | ')' | '\n' => true,
            '`' => self.is_bash(),
            '{' | '}' => !self.is_bash(),
            _ => false,
        }
    }

    fn peek(&self, distance: usize) -> Option<char> {
        self.text.get(self.position + distance).copied()
    }

    fn starts_with(&self, text: &str) -> bool {
        self.text[self.position..]
            .iter()
            .zip(text.chars())
            .filter(|(actual, expected)| *actual == expected)
            .count()
            == text.len()
    }

    /// Move to `end`, or to the end of the text when there is none.
    fn jump(&mut self, end: Option<usize>) {
        self.position = end.unwrap_or(self.text.len()).min(self.text.len());
    }

    /// Find `text` at the current position or later.
    fn find(&self, text: &str) -> Option<usize> {
        let wanted: Vec<char> = text.chars().collect();
        self.text[self.position..]
            .windows(wanted.len())
            .position(|window| window == wanted)
            .map(|distance| self.position + distance)
    }

    fn append(&mut self, character: char) {
        self.word.get_or_insert_default().push(character);
    }

    fn end_word(&mut self) {
        self.words.extend(self.word.take());
    }

    fn end_command(&mut self) {
        self.end_word();
        if !self.words.is_empty() {
            self.commands.push(std::mem::take(&mut self.words));
        }
    }

    /// Skip `<<END` in Bash, and remember where its text ends.
    fn skip_heredoc_start(&mut self) -> bool {
        // `<<<` starts no block.
        let follows_less_than = self.position > 0 && self.text[self.position - 1] == '<';
        if !self.is_bash() || !self.starts_with("<<") || follows_less_than {
            return false;
        }
        let mut distance = 2;
        if self.peek(distance) == Some('-') {
            distance += 1;
        }
        while self.peek(distance).is_some_and(char::is_whitespace) {
            distance += 1;
        }
        let quote = self
            .peek(distance)
            .filter(|next| matches!(next, '\'' | '"'));
        if quote.is_some() {
            distance += 1;
        }
        let mut marker = String::new();
        while let Some(next) = self.peek(distance).filter(|next| is_word_character(*next)) {
            marker.push(next);
            distance += 1;
        }
        if marker.is_empty() || (quote.is_some() && self.peek(distance) != quote) {
            return false;
        }
        self.heredoc_ends.push(marker);
        self.position += distance + usize::from(quote.is_some());
        true
    }

    /// Skip the text of every heredoc that started on the line that just ended.
    fn skip_heredocs(&mut self) {
        for end_marker in std::mem::take(&mut self.heredoc_ends) {
            while self.position < self.text.len() {
                let end = self.find("\n").unwrap_or(self.text.len());
                let line: String = self.text[self.position..end].iter().collect();
                self.jump(Some(end + 1));
                if line.trim() == end_marker {
                    break;
                }
            }
        }
    }

    /// Skip a whole here-string of PowerShell: `@'`, lines of text, `'@`.
    fn skip_here_string(&mut self) -> bool {
        let quote = self.peek(1).filter(|next| matches!(next, '\'' | '"'));
        let (false, Some('@'), Some(quote)) = (self.is_bash(), self.peek(0), quote) else {
            return false;
        };
        let mut distance = 2;
        while matches!(self.peek(distance), Some(' ' | '\t')) {
            distance += 1;
        }
        if self.peek(distance) == Some('\r') {
            distance += 1;
        }
        if self.peek(distance) != Some('\n') {
            return false;
        }
        let end = self.find(&format!("\n{quote}@"));
        self.word.get_or_insert_default().push_str("(text)");
        self.jump(end.map(|end| end + 3));
        true
    }

    fn skip_comment(&mut self) -> bool {
        if !self.is_bash() && self.starts_with("<#") {
            let end = self.find("#>");
            self.jump(end.map(|end| end + 2));
            return true;
        }
        if self.word.is_some() || self.peek(0) != Some('#') {
            return false;
        }
        let end = self.find("\n");
        self.jump(end);
        true
    }

    fn read_escaped(&mut self) {
        let escaped = self.peek(0);
        self.position += 1;
        match escaped {
            Some('\r') => self.position += 1,
            Some('\n') => {}
            // A word also starts when the escape is the last character.
            None => self.word = Some(self.word.take().unwrap_or_default()),
            Some(escaped) => self.append(escaped),
        }
    }

    fn read_quoted(&mut self, quote: char) {
        self.word.get_or_insert_default();
        while let Some(character) = self.peek(0) {
            self.position += 1;
            if character == quote {
                // Two quotes in a row are one quote character in PowerShell.
                if self.is_bash() || self.peek(0) != Some(quote) {
                    return;
                }
                self.position += 1;
                self.append(character);
            } else if character == self.escape() && quote == '"' {
                let escaped = self.peek(0);
                if self.is_bash() && !matches!(escaped, Some('"' | '\\' | '$' | '`' | '\n')) {
                    self.append('\\');
                }
                if let Some(escaped) = escaped {
                    self.append(escaped);
                }
                self.position += 1;
            } else {
                self.append(character);
            }
        }
    }
}

fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// The program that a word names, without its folder and extension.
fn read_program_name(word: &str) -> String {
    let name = word
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(word)
        .to_lowercase();
    [".cmd", ".exe", ".bat", ".ps1"]
        .iter()
        .find_map(|extension| name.strip_suffix(extension))
        .unwrap_or(&name)
        .to_owned()
}

/// Whether a word is `NAME=value`.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_')
            && name
                .chars()
                .all(|next| next.is_ascii_alphanumeric() || next == '_')
    })
}

/// Drop what may come before the program, such as `VAR=x` or `time`.
fn strip_prefixes(mut words: &[String]) -> &[String] {
    while let [first, rest @ ..] = words {
        if first.starts_with('$') && rest.first().is_some_and(|next| next == "=") {
            words = &rest[1..];
        } else if is_assignment(first) || SHELL_KEYWORDS.contains(&first.as_str()) {
            words = rest;
        } else if WRAPPERS.contains(&read_program_name(first).as_str()) {
            let is_option =
                |word: &&String| word.starts_with(|next: char| next == '-' || next.is_numeric());
            words = &rest[rest.iter().take_while(is_option).count()..];
        } else {
            break;
        }
    }
    words
}

/// Drop the options of a package manager, and the values of those that take one.
fn drop_options(words: &[String], program: &str) -> Vec<String> {
    // pnpm has `-w` too, but there it takes no value.
    let takes_value = |word: &str| {
        OPTIONS_WITH_VALUE.contains(&word) || (word == "-w" && matches!(program, "npm" | "npx"))
    };
    let mut is_value = false;
    let mut kept = Vec::new();
    for word in words {
        if !is_value && !word.starts_with('-') {
            kept.push(word.clone());
        }
        is_value = takes_value(word);
    }
    kept
}

fn is_heavy_tool(words: &[String]) -> bool {
    let words = strip_prefixes(words);
    let [program, arguments @ ..] = words else {
        return false;
    };
    let program = read_program_name(program);
    let first = arguments.first().map_or("", String::as_str);
    match program.as_str() {
        "npx" | "bunx" | "pnpx" => is_heavy_tool(&drop_options(arguments, &program)),
        "node" => drop_options(arguments, "")
            .first()
            .is_some_and(|script| is_heavy_node_file(script)),
        "lerna" => matches!(first, "run" | "exec"),
        "nx" => !first.is_empty() && !first.starts_with('-') && !LIGHT_NX.contains(&first),
        "nest" => first == "build",
        "npm" | "pnpm" | "yarn" | "bun" => is_heavy_package_command(&program, arguments),
        "cargo" => HEAVY_CARGO_COMMANDS.contains(&find_cargo_command(arguments)),
        "uv" | "uvx" => is_heavy_tool(find_uv_program(&program, arguments)),
        "poe" => drop_known_options(arguments, &POE_OPTIONS_WITH_VALUE, &POE_SWITCHES)
            .first()
            .is_some_and(|task| is_heavy_script(task)),
        "pre-commit" => first == "run",
        name if HEAVY_PROGRAMS.contains(&name) => true,
        name => is_python(name) && runs_heavy_module(arguments),
    }
}

/// Whether an option makes the command run until somebody stops it.
fn is_watcher(words: &[String]) -> bool {
    let is_watch_option = |word: &String| {
        matches!(
            word.as_str(),
            "--watch" | "--watchAll" | "--watch=true" | "--watchAll=true"
        )
    };
    // `-w` means something else to other tools, and to `npx` before the tool's name.
    let mut after_tsc = words
        .iter()
        .skip_while(|word| read_program_name(word) != "tsc");
    words.iter().any(is_watch_option) || after_tsc.any(|word| word == "-w")
}

fn is_heavy_node_file(script: &str) -> bool {
    let script = script.replace('\\', "/");
    let name = script.rsplit('/').next().unwrap_or_default();
    HEAVY_NODE_FILES.contains(&name.strip_suffix(".js").unwrap_or(name))
        || script.contains("jest-cli")
        || script.contains("/bin/jest")
}

/// Whether a script's name says that it is heavy, such as `test` or `build:app`.
fn is_heavy_script(name: &str) -> bool {
    let is_heavy = HEAVY_SCRIPTS.iter().any(|script| {
        name.strip_prefix(script)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '-']))
    });
    is_heavy && !name.split([':', '-']).any(|part| part == "watch")
}

fn is_heavy_package_command(program: &str, arguments: &[String]) -> bool {
    let words = drop_options(arguments, program);
    let [action, rest @ ..] = words.as_slice() else {
        return false;
    };
    match action.as_str() {
        "exec" | "dlx" => is_heavy_tool(rest),
        "test" | "t" | "tst" => true,
        "run" | "run-script" => rest.first().is_some_and(|script| is_heavy_script(script)),
        action => program != "npm" && (is_heavy_script(action) || HEAVY_PROGRAMS.contains(&action)),
    }
}

/// Find the command in `cargo [+toolchain] [options] command`.
fn find_cargo_command(arguments: &[String]) -> &str {
    let mut words = arguments.iter().map(String::as_str);
    while let Some(word) = words.next() {
        if CARGO_OPTIONS_WITH_VALUE.contains(&word) {
            words.next();
        } else if !word.starts_with(['-', '+']) {
            return word;
        }
    }
    ""
}

/// Find what `uv run`, `uv tool run` or `uvx` runs: the program and its words.
fn find_uv_program<'a>(program: &str, arguments: &'a [String]) -> &'a [String] {
    let arguments = match arguments {
        _ if program == "uvx" => arguments,
        [first, second, rest @ ..] if first == "tool" && second == "run" => rest,
        [first, rest @ ..] if first == "run" => rest,
        _ => return &[],
    };
    let words = drop_known_options(arguments, &UV_OPTIONS_WITH_VALUE, &UV_SWITCHES);
    // uv downloads and runs a script from a URL, whatever its name.
    match words.first() {
        Some(word) if word.contains("://") => &[],
        _ => words,
    }
}

/// Drop the options before the first other word. Empty for an unknown option.
fn drop_known_options<'a>(
    arguments: &'a [String],
    with_value: &[&str],
    switches: &[&str],
) -> &'a [String] {
    let mut position = 0;
    while let Some(word) = arguments.get(position).filter(|word| word.starts_with('-')) {
        let (name, has_value) = match word.split_once('=') {
            Some((name, _)) => (name, true),
            None => (word.as_str(), false),
        };
        position += 1;
        if word == "--" {
            break;
        }
        if with_value.contains(&name) {
            position += usize::from(!has_value);
        } else if !switches.contains(&word.as_str()) {
            return &[];
        }
    }
    arguments.get(position..).unwrap_or_default()
}

/// Whether a program is `python`, `python3`, `python3.12` or `py`.
fn is_python(program: &str) -> bool {
    program == "py" || program.strip_prefix("python").is_some_and(is_version)
}

/// Whether a text is empty, `3` or `3.12`.
fn is_version(text: &str) -> bool {
    match text.split_once('.') {
        Some((major, minor)) => is_number(major) && is_number(minor),
        None => text.is_empty() || is_number(text),
    }
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|next| next.is_ascii_digit())
}

/// Only `python [flags] -m tool`: other options, such as -c, run any text.
fn runs_heavy_module(arguments: &[String]) -> bool {
    let flags = arguments.iter().take_while(|word| is_python_flag(word));
    match &arguments[flags.count()..] {
        [option, module, ..] => option == "-m" && HEAVY_PYTHON_MODULES.contains(&module.as_str()),
        _ => false,
    }
}

/// Whether a word is a Python option that takes no value, or the `py` launcher's
/// version, such as `-3.12` or `-3.12-64`.
fn is_python_flag(word: &str) -> bool {
    let Some(name) = word.strip_prefix('-').filter(|name| !name.is_empty()) else {
        return false;
    };
    let version = match name.rsplit_once('-') {
        Some((version, bits)) if is_number(bits) => version,
        _ => name,
    };
    name.chars().all(|flag| "bBdEiIOqsSuvR".contains(flag))
        || (!version.is_empty() && is_version(version))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The time to read a command must not grow with the square of its length.
    #[test]
    fn long_command_is_read_quickly() {
        let command = format!("cat <<'E' > f\n{}E\n", "some text here\n".repeat(70_000));
        let started = std::time::Instant::now();
        assert!(!is_heavy(&command, Shell::PowerShell));
        assert!(started.elapsed().as_secs() < 5);
    }

    #[test]
    fn python_flags_are_told_from_other_options() {
        for flag in ["-I", "-bB", "-3", "-3.12", "-3.12-64"] {
            assert!(is_python_flag(flag), "{flag}");
        }
        for other in ["-", "-c", "-m", "-X", "--version", "-3.", "-3.12-"] {
            assert!(!is_python_flag(other), "{other}");
        }
    }
}
