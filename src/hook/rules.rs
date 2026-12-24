use std::fs;
use std::io::{self, ErrorKind};
use std::iter;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde_json::{Value, json};

use super::classify::is_word_character;
use super::codex_rules::{Rule, read_rules};
use crate::shared::Shell;
use crate::shared::programs::{find_folder, find_user_folder, read_variable};
use crate::shared::state::read_text;

// Agents check their rules against the command the hook returns, not the one the agent
// sent. A rewritten command would slip past a rule, so a command that a rule may match
// must not be rewritten. When unsure, these functions say it may match.

const FILE_TOOLS: [&str; 7] = [
    "Read",
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "Glob",
    "Grep",
];
const GEMINI_SHELL_TOOLS: [&str; 2] = ["run_shell_command", "ShellTool"];

pub fn may_match_claude_rule(command: &str, shell: Shell, folder: &Path) -> bool {
    let command = Command::new(command);
    list_claude_settings(folder).any(|path| {
        may_match_file(&path, |text| {
            let settings: Value = serde_json::from_str(text).ok()?;
            let rules = read_claude_rules(&settings)?;
            Some(
                rules
                    .iter()
                    .any(|rule| may_match_claude(rule, &command, shell)),
            )
        })
    })
}

/// Apply `check` to a file's text. A missing file has no rules. One that cannot be
/// read, or that `check` cannot understand, may have any rule.
fn may_match_file(path: &Path, check: impl Fn(&str) -> Option<bool>) -> bool {
    match read_text(path) {
        Ok(text) => check(&text).unwrap_or(true),
        Err(error) => error.kind() != ErrorKind::NotFound,
    }
}

fn list_claude_settings(folder: &Path) -> impl Iterator<Item = PathBuf> {
    let home = read_variable("CLAUDE_CONFIG_DIR")
        .map_or_else(|| find_user_folder().join(".claude"), PathBuf::from);
    let managed = find_folder("PROGRAMFILES", r"C:\Program Files").join("ClaudeCode");
    let mut paths = vec![
        home.join("settings.json"),
        home.join("remote-settings.json"),
        managed.join("managed-settings.json"),
    ];
    // A folder that cannot be listed is returned as a path, which then cannot be read.
    let parts = managed.join("managed-settings.d");
    paths.extend(list_files(&parts, "json").unwrap_or_else(|_| vec![parts]));
    // The agent may have changed folder since its project was opened.
    for project in list_projects(folder, "CLAUDE_PROJECT_DIR") {
        paths.push(project.join(r".claude\settings.json"));
        paths.push(project.join(r".claude\settings.local.json"));
    }
    paths.into_iter()
}

/// List the folder, the one in `variable`, and all the folders that hold them.
fn list_projects(folder: &Path, variable: &str) -> Vec<PathBuf> {
    let opened = read_variable(variable).map(PathBuf::from);
    iter::once(folder)
        .chain(opened.as_deref())
        .flat_map(Path::ancestors)
        .map(Path::to_path_buf)
        .collect()
}

/// List the files with an extension. A missing folder has none.
fn list_files(folder: &Path, extension: &str) -> io::Result<Vec<PathBuf>> {
    let files = match fs::read_dir(folder) {
        Ok(files) => files,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut paths = Vec::new();
    for file in files {
        let path = file?.path();
        if path
            .extension()
            .is_some_and(|found| found.eq_ignore_ascii_case(extension))
        {
            paths.push(path);
        }
    }
    Ok(paths)
}

/// Read the rules that deny or ask. Returns `None` for settings of an unknown shape.
fn read_claude_rules(settings: &Value) -> Option<Vec<&str>> {
    let permissions = match settings.as_object()?.get("permissions") {
        None | Some(Value::Null) => return Some(Vec::new()),
        Some(permissions) => permissions.as_object()?,
    };
    let mut rules = Vec::new();
    for kind in ["deny", "ask"] {
        for rule in read_list(permissions.get(kind))? {
            rules.push(rule.as_str()?);
        }
    }
    Some(rules)
}

/// Read a list that may be missing. Returns `None` for anything else.
fn read_list(value: Option<&Value>) -> Option<&[Value]> {
    match value {
        None | Some(Value::Null) => Some(&[]),
        Some(value) => value.as_array().map(Vec::as_slice),
    }
}

fn may_match_claude(rule: &str, command: &Command, shell: Shell) -> bool {
    if rule.starts_with("mcp__") {
        return false;
    }
    let Some((tool, pattern)) = parse_rule(rule) else {
        return true;
    };
    if FILE_TOOLS.contains(&tool) {
        // A shell command can read or write the file too.
        let name = pattern
            .split(['\\', '/', '*', '?'])
            .rfind(|part| !matches!(*part, "" | "." | "~") && !part.contains('['));
        return name.is_none_or(|name| command.contains(name));
    }
    match (tool, shell) {
        // Claude also matches aliases of the rule's command, so any rule may match.
        ("PowerShell", Shell::PowerShell) => true,
        // Each piece between wildcards must appear in a command that the rule matches.
        ("Bash", Shell::Bash) => {
            let pattern = pattern.strip_suffix(":*").unwrap_or(pattern);
            let (start, others) = pattern.split_once('*').unwrap_or((pattern, ""));
            command.contains_start(start) && others.split('*').all(|piece| command.contains(piece))
        }
        _ => false,
    }
}

/// Split a rule such as `Bash(npm test)` into its tool and its pattern.
fn parse_rule(rule: &str) -> Option<(&str, &str)> {
    let rule = rule.trim();
    let (tool, pattern) = match rule.split_once('(') {
        Some((tool, rest)) => (tool, rest.strip_suffix(')')?),
        None => (rule, ""),
    };
    let is_name = !tool.is_empty() && tool.chars().all(is_word_character);
    is_name.then_some((tool, pattern))
}

pub fn may_match_codex_rule(command: &str, folder: &Path) -> bool {
    let command = Command::new(command);
    let home = read_variable("CODEX_HOME")
        .map_or_else(|| find_user_folder().join(".codex"), PathBuf::from);
    let system = find_folder("PROGRAMDATA", r"C:\ProgramData").join(r"OpenAI\Codex");
    let requirements = system.join("requirements.toml");
    if may_match_file(&requirements, |text| Some(text.contains("prefix_rules"))) {
        return true;
    }
    let projects = folder.ancestors().map(|project| project.join(".codex"));
    [home, system].into_iter().chain(projects).any(|holder| {
        may_match_folder(&holder.join("rules"), "rules", |text| {
            Some(
                read_rules(text)
                    .iter()
                    .any(|rule| may_match_codex(rule, &command)),
            )
        })
    })
}

/// Apply `check` to every file of a folder that has the extension.
fn may_match_folder(folder: &Path, extension: &str, check: impl Fn(&str) -> Option<bool>) -> bool {
    list_files(folder, extension).map_or(true, |paths| {
        paths.iter().any(|path| may_match_file(path, &check))
    })
}

fn may_match_codex(rule: &Rule, command: &Command) -> bool {
    let Rule::Words(groups) = rule else {
        return true;
    };
    groups.iter().all(|choices| {
        choices.iter().any(|choice| {
            choice
                .as_ref()
                .is_none_or(|word| command.contains_start(word))
        })
    })
}

pub fn may_match_gemini_rule(command: &str, folder: &Path) -> bool {
    let command = Command::new(command);
    let root = read_variable("GEMINI_CLI_HOME").map_or_else(find_user_folder, PathBuf::from);
    let home = root.join(".gemini");
    let system = find_folder("PROGRAMDATA", r"C:\ProgramData").join("gemini-cli");
    let system_settings = [
        ("GEMINI_CLI_SYSTEM_SETTINGS_PATH", "settings.json"),
        ("GEMINI_CLI_SYSTEM_DEFAULTS_PATH", "system-defaults.json"),
    ]
    .map(|(variable, name)| {
        read_variable(variable).map_or_else(|| system.join(name), PathBuf::from)
    });
    let projects: Vec<PathBuf> = list_projects(folder, "GEMINI_PROJECT_DIR")
        .into_iter()
        .map(|project| project.join(".gemini"))
        .collect();
    let in_projects = |name: &str| {
        projects
            .iter()
            .map(|path| path.join(name))
            .collect::<Vec<_>>()
    };
    let mut settings = iter::once(home.join("settings.json"))
        .chain(system_settings)
        .chain(in_projects("settings.json"));
    let mut policies = [home.join("policies"), system.join("policies")]
        .into_iter()
        .chain(in_projects("policies"));
    settings.any(|path| may_match_file(&path, |text| may_match_gemini_settings(text, &command)))
        || policies.any(|path| {
            may_match_folder(&path, "toml", |text| {
                may_match_gemini_policy(text, &command)
            })
        })
}

fn may_match_gemini_settings(text: &str, command: &Command) -> Option<bool> {
    let settings: Value = serde_json::from_str(text).ok()?;
    let settings = settings.as_object()?;
    let empty = serde_json::Map::new();
    let tools = match settings.get("tools") {
        None | Some(Value::Null) => &empty,
        Some(tools) => tools.as_object()?,
    };
    let read_both = |name: &str, old_name: &str| {
        let names = read_list(tools.get(name))?.iter();
        let names = names.chain(read_list(settings.get(old_name))?);
        names.map(Value::as_str).collect::<Option<Vec<&str>>>()
    };
    let excluded = read_both("exclude", "excludeTools")?;
    let core = read_both("core", "coreTools")?;
    let may_exclude = excluded.iter().any(|entry| match parse_rule(entry) {
        Some((tool, pattern)) => {
            GEMINI_SHELL_TOOLS.contains(&tool) && command.contains_start(pattern)
        }
        None => true,
    });
    let allows_shell = core
        .iter()
        .any(|entry| GEMINI_SHELL_TOOLS.contains(&entry.trim()));
    Some(may_exclude || !(core.is_empty() || allows_shell))
}

fn may_match_gemini_policy(text: &str, command: &Command) -> Option<bool> {
    let policy: toml::Table = text.parse().ok()?;
    let Some(rules) = policy.get("rule") else {
        return Some(false);
    };
    let may_match = |rule: &toml::Value| {
        let rule = rule.as_table()?;
        Some(may_match_gemini_policy_rule(rule, command))
    };
    Some(
        rules
            .as_array()?
            .iter()
            .any(|rule| may_match(rule).unwrap_or(true)),
    )
}

fn may_match_gemini_policy_rule(rule: &toml::Table, command: &Command) -> bool {
    if rule.get("decision").and_then(toml::Value::as_str) == Some("allow") {
        return false;
    }
    let is_for_shell = |name: &str| matches_wildcards(name, "run_shell_command");
    if !rule
        .get("toolName")
        .is_none_or(|names| any_text(names, is_for_shell))
    {
        return false;
    }
    let prefix = rule.get("commandPrefix");
    let regex = rule.get("commandRegex");
    let arguments = rule.get("argsPattern");
    if prefix.is_none() && regex.is_none() && arguments.is_none() {
        return true;
    }
    let serialized = json!({"command": command.original}).to_string();
    prefix.is_some_and(|value| any_text(value, |prefix| command.contains_start(prefix)))
        || regex.is_some_and(|value| matches_regex(value, &[command.original]))
        || arguments.is_some_and(|value| matches_regex(value, &[command.original, &serialized]))
}

/// Apply `check` to a text, or to each text of a list. Anything else may match.
fn any_text(value: &toml::Value, check: impl Fn(&str) -> bool) -> bool {
    match value {
        toml::Value::String(text) => check(text),
        toml::Value::Array(items) if !items.is_empty() => {
            items.iter().any(|item| item.as_str().is_none_or(&check))
        }
        _ => true,
    }
}

/// A pattern that we cannot read may match.
fn matches_regex(pattern: &toml::Value, texts: &[&str]) -> bool {
    let regex = pattern
        .as_str()
        .and_then(|pattern| Regex::new(pattern).ok());
    regex.is_none_or(|regex| texts.iter().any(|text| regex.is_match(text)))
}

/// Match `*` and `?`. A pattern with other wildcards may match.
fn matches_wildcards(pattern: &str, text: &str) -> bool {
    if pattern.contains('[') {
        return true;
    }
    let pattern = regex::escape(pattern)
        .replace(r"\*", ".*")
        .replace(r"\?", ".");
    Regex::new(&format!("^(?:{pattern})$")).is_ok_and(|regex| regex.is_match(text))
}

/// A command as rules see it.
struct Command<'a> {
    original: &'a str,
    normal: String,
}

impl<'a> Command<'a> {
    fn new(original: &'a str) -> Self {
        let normal = normalize(original);
        Self { original, normal }
    }

    fn contains(&self, piece: &str) -> bool {
        self.normal.contains(&normalize(piece))
    }

    /// Whether a word of the command starts with `piece`. A rule about `rm` must not
    /// match `form.test.ts`.
    fn contains_start(&self, piece: &str) -> bool {
        let piece = normalize(piece);
        self.normal
            .match_indices(&piece)
            .any(|(index, _)| !self.normal[..index].ends_with(is_word_character))
    }
}

/// Drop quotes, escapes and repeated spaces, which rules see through.
fn normalize(text: &str) -> String {
    let text = text.replace(['"', '\'', '`', '\\', '^'], "").to_lowercase();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
