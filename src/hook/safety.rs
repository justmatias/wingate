use super::classify::{
    drop_options, find_uv_program, is_assignment, is_heavy_command, is_watcher, is_word_character,
    read_program_name, strip_prefixes,
};

// Agents ask before some commands, such as a forced delete. A rewritten command hides
// its parts from them. So only a command written in this small grammar is rewritten.
// Bash and PowerShell read it alike, so nothing can hide in it. Do not try to list what
// is dangerous instead: shells have too many ways to write it.
//
//     command  = part { separator part }
//     part     = { word | redirect }, with spaces between them
//     word     = plain [ quoted ] | quoted
const SEPARATORS: [&str; 6] = ["&&", "||", ";", "|", "\r\n", "\n"];
const REDIRECTS: [&str; 7] = [
    "2>&1",
    ">/dev/null",
    "1>/dev/null",
    "2>/dev/null",
    ">$null",
    "1>$null",
    "2>$null",
];

const HARMLESS_PROGRAMS: [&str; 32] = [
    "cd",
    "pushd",
    "popd",
    "set-location",
    "pwd",
    "get-location",
    "echo",
    "printf",
    "write-output",
    "write-host",
    "true",
    "false",
    "exit",
    "ls",
    "dir",
    "get-childitem",
    "cat",
    "get-content",
    "head",
    "tail",
    "grep",
    "findstr",
    "select-string",
    "select-object",
    "out-string",
    "out-null",
    "measure-object",
    "wc",
    "sleep",
    "start-sleep",
    "date",
    "get-date",
];
// These make a package manager run any text as a command, or pylint run Python.
const OPTIONS_THAT_RUN_TEXT: [&str; 4] =
    ["--call", "--script-shell", "--shell-mode", "--init-hook"];
const HARMLESS_NODE_OPTIONS: [&str; 2] = ["--max-old-space-size", "--experimental-vm-modules"];

/// Tell whether every part of a command is heavy, or known to be harmless.
pub fn has_only_known_parts(command: &str) -> bool {
    parse(command).is_some_and(|parts| parts.iter().all(|words| is_known(words)))
}

/// Split a command into parts. Return `None` if it does not fit the grammar.
fn parse(command: &str) -> Option<Vec<Vec<String>>> {
    let mut rest = command.trim_matches([' ', '\t', '\r', '\n']);
    let mut parts = vec![Vec::new()];
    let mut is_after_space = true;
    while !rest.is_empty() {
        let after_space = rest.trim_start_matches([' ', '\t']);
        if after_space.len() < rest.len() {
            rest = after_space;
            is_after_space = true;
        } else if let Some(after) = SEPARATORS.iter().find_map(|text| rest.strip_prefix(text)) {
            rest = after;
            is_after_space = true;
            parts.push(Vec::new());
        } else if !is_after_space {
            return None;
        } else if let Some(after) = read_redirect(rest) {
            rest = after;
            is_after_space = false;
        } else {
            let (word, after) = rest.split_at(measure_word(rest)?);
            parts.last_mut()?.push(word.replace(['\'', '"'], ""));
            rest = after;
            is_after_space = false;
        }
    }
    parts.retain(|words| !words.is_empty());
    Some(parts)
}

fn read_redirect(text: &str) -> Option<&str> {
    REDIRECTS
        .iter()
        .find_map(|redirect| text.strip_prefix(redirect))
        .filter(|rest| is_word_end(rest))
}

fn is_word_end(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with([' ', '\t', '\r', '\n', ';', '|', '&'])
}

/// Measure the word at the start of `text`. Return `None` if there is no valid one.
fn measure_word(text: &str) -> Option<usize> {
    let plain = measure_plain(text);
    let end = match text[plain..].chars().next() {
        Some(quote @ ('\'' | '"')) => plain + measure_quoted(&text[plain..], quote)?,
        _ => plain,
    };
    (end > 0 && is_word_end(&text[end..])).then_some(end)
}

fn measure_plain(text: &str) -> usize {
    let bytes = text.as_bytes();
    let is_plain = |index: usize| match bytes[index] {
        b'@' => index > 0 && is_name_byte(bytes[index - 1], b"_./-"),
        b'\\' => bytes
            .get(index + 1)
            .is_some_and(|next| is_name_byte(*next, b"_.")),
        byte => is_name_byte(byte, b"_./:=,+*?~-"),
    };
    (0..bytes.len())
        .find(|index| !is_plain(*index))
        .unwrap_or(bytes.len())
}

fn is_name_byte(byte: u8, others: &[u8]) -> bool {
    byte.is_ascii_alphanumeric() || others.contains(&byte)
}

/// Measure quoted text that means the same in every shell.
fn measure_quoted(text: &str, quote: char) -> Option<usize> {
    let mut characters = text.char_indices().skip(1).peekable();
    while let Some((index, character)) = characters.next() {
        if character == quote {
            return Some(index + 1);
        }
        let next = characters.peek().map(|(_, next)| *next);
        let is_allowed = match character {
            // PowerShell takes curly quotes for quotes.
            '\u{2018}'..='\u{201f}' | '\u{2028}' | '\u{2029}' => false,
            '$' | '`' if quote == '"' => false,
            '\\' if quote == '"' => next.is_some_and(|next| is_word_character(next) || next == '.'),
            _ => !character.is_control(),
        };
        if !is_allowed {
            return None;
        }
    }
    None
}

fn is_known(words: &[String]) -> bool {
    let words = drop_prefixes(words);
    words.first().is_none_or(|program| {
        HARMLESS_PROGRAMS.contains(&program.to_lowercase().as_str()) || is_known_tool(words)
    })
}

fn drop_prefixes(mut words: &[String]) -> &[String] {
    loop {
        words = match words {
            [first, rest @ ..] if is_assignment(first) || first == "env" || first == "time" => rest,
            [first, duration, rest @ ..] if first == "timeout" && is_duration(duration) => rest,
            _ => return words,
        };
    }
}

/// Whether a word is a time such as `60` or `5m`.
fn is_duration(word: &str) -> bool {
    let digits = word.strip_suffix(['s', 'm', 'h']).unwrap_or(word);
    !digits.is_empty() && digits.chars().all(|next| next.is_ascii_digit())
}

fn is_known_tool(words: &[String]) -> bool {
    let [program, arguments @ ..] = words else {
        return false;
    };
    // A wrapper such as `exec -a name` could run another program than it seems.
    let is_wrapped = strip_prefixes(words).len() != words.len();
    if is_wrapped || is_watcher(words) || arguments.iter().any(|word| may_run_text(word)) {
        return false;
    }
    let program = read_program_name(program);
    let first = arguments.first().map_or("", String::as_str);
    match (program.as_str(), first) {
        ("npx" | "pnpx" | "bunx", _) => is_known_run(arguments, &drop_options(arguments, &program)),
        ("npm" | "pnpm" | "yarn" | "bun", _) => is_known_package_command(words, &program),
        ("uv" | "uvx", _) => is_known_tool(find_uv_program(&program, arguments)),
        ("node", _) => has_harmless_node_options(arguments) && is_heavy_command(words),
        ("lerna" | "nx", "exec") | ("nx", "run-commands") => false,
        _ => is_heavy_command(words),
    }
}

fn may_run_text(word: &str) -> bool {
    // npm and pylint also accept a shortened option, such as `--init-h`.
    let name = word.split('=').next().unwrap_or(word);
    let is_shortened = name.starts_with("--") && name.len() > 2;
    OPTIONS_THAT_RUN_TEXT
        .iter()
        .any(|option| word.starts_with(option) || (is_shortened && option.starts_with(name)))
}

/// Whether the options before Node's script are all known.
fn has_harmless_node_options(arguments: &[String]) -> bool {
    let Some(script) = drop_options(arguments, "").into_iter().next() else {
        return false;
    };
    arguments
        .iter()
        .take_while(|word| **word != script)
        .all(|word| {
            HARMLESS_NODE_OPTIONS
                .iter()
                .any(|option| word.starts_with(option))
        })
}

fn is_known_package_command(words: &[String], program: &str) -> bool {
    let arguments = &words[1..];
    let actions = drop_options(arguments, program);
    match actions.first().map(String::as_str) {
        Some("exec" | "dlx") => is_known_run(arguments, &actions[1..]),
        Some("ci" | "install" | "i") => true,
        _ => is_heavy_command(words),
    }
}

fn is_known_run(arguments: &[String], tool: &[String]) -> bool {
    let Some(name) = tool.first() else {
        return false;
    };
    // Before the tool's name, `-c` means "run this text". After it, it is the tool's.
    let mut options = arguments.iter().take_while(|word| *word != name);
    !options.any(|word| word.starts_with("-c")) && is_known_tool(tool)
}
