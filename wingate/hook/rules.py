import ast
import fnmatch
import json
import os
import re
import tomllib
from collections.abc import Iterator
from pathlib import Path

from wingate.core.shell import Shell

# Agents check their rules against the command the hook returns, not the one the
# agent sent. A rewritten command would slip past a rule, so a command that a rule
# may match must not be rewritten. When unsure, these functions say it may match.
_CLAUDE_RULE = re.compile(r"(\w+)(?:\((.*)\))?", re.DOTALL)
_FILE_TOOLS = {"Read", "Edit", "Write", "MultiEdit", "NotebookEdit", "Glob", "Grep"}
_GEMINI_SHELL_TOOLS = {"run_shell_command", "ShellTool"}


def may_match_claude_rule(command: str, shell: Shell, folder: Path) -> bool:
    for path in _list_claude_settings(folder):
        try:
            rules = list(_read_claude_rules(path))
        except FileNotFoundError:
            continue
        except (OSError, ValueError, AttributeError, TypeError):
            return True
        if any(_may_match_claude(rule, command, shell) for rule in rules):
            return True
    return False


def _list_claude_settings(folder: Path) -> Iterator[Path]:
    home = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude")
    program_files = Path(os.environ.get("PROGRAMFILES", r"C:\Program Files"))
    managed = program_files / "ClaudeCode"
    yield home / "settings.json"
    yield home / "remote-settings.json"
    yield managed / "managed-settings.json"
    yield from sorted((managed / "managed-settings.d").glob("*.json"))
    folders = [folder]
    # The agent may have changed folder since its project was opened.
    if project_folder := os.environ.get("CLAUDE_PROJECT_DIR"):
        folders.append(Path(project_folder))
    for project in (path for item in folders for path in (item, *item.parents)):
        yield project / ".claude" / "settings.json"
        yield project / ".claude" / "settings.local.json"


def _read_claude_rules(path: Path) -> Iterator[str]:
    settings = json.loads(path.read_text(encoding="utf-8-sig"))
    permissions = settings.get("permissions") or {}
    yield from permissions.get("deny") or []
    yield from permissions.get("ask") or []


def _may_match_claude(rule: str, command: str, shell: Shell) -> bool:
    if rule.startswith("mcp__"):
        return False
    parsed = _CLAUDE_RULE.fullmatch(rule.strip())
    if parsed is None:
        return True
    tool, pattern = parsed[1], parsed[2] or ""
    if tool in _FILE_TOOLS:
        # A shell command can read or write the file too.
        parts = re.split(r"[\\/*?]+", pattern)
        names = [
            part for part in parts if part not in {"", ".", "~"} and "[" not in part
        ]
        return not names or _contains_all(command, names[-1:])
    if tool == "PowerShell" and shell is Shell.POWERSHELL:
        # Claude also matches aliases of the rule's command, so any rule may match.
        return True
    if tool != "Bash" or shell is not Shell.BASH:
        return False
    # Each piece between wildcards must appear in a command that the rule matches.
    return _contains_all(command, pattern.removesuffix(":*").split("*"))


def may_match_codex_rule(command: str, folder: Path) -> bool:
    home = Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex")
    program_data = Path(os.environ.get("PROGRAMDATA", r"C:\ProgramData"))
    system = program_data / "OpenAI" / "Codex"
    try:
        requirements = system / "requirements.toml"
        if requirements.exists() and "prefix_rules" in requirements.read_text("utf-8"):
            return True
        rule_folders = [
            home,
            system,
            *(path / ".codex" for path in (folder, *folder.parents)),
        ]
        for rule_folder in rule_folders:
            for path in (rule_folder / "rules").glob("*.rules"):
                tree = ast.parse(path.read_text(encoding="utf-8-sig"))
                if any(_may_match_codex(node, command) for node in ast.walk(tree)):
                    return True
    except (OSError, ValueError, SyntaxError):
        return True
    return False


def _may_match_codex(node: ast.AST, command: str) -> bool:
    if not isinstance(node, ast.Call):
        return False
    if not isinstance(node.func, ast.Name) or node.func.id != "prefix_rule":
        return False
    if node.args:
        return True
    arguments = {keyword.arg: keyword.value for keyword in node.keywords}
    decision = arguments.get("decision", ast.Constant("allow"))
    if isinstance(decision, ast.Constant) and decision.value == "allow":
        return False
    pattern = arguments.get("pattern")
    if not isinstance(pattern, ast.List):
        return True
    return all(_may_match_codex_word(word, command) for word in pattern.elts)


def _may_match_codex_word(word: ast.expr, command: str) -> bool:
    choices = word.elts if isinstance(word, ast.List) else [word]
    return any(
        not isinstance(choice, ast.Constant)
        or _contains_all(command, [str(choice.value)])
        for choice in choices
    )


def may_match_gemini_rule(command: str, folder: Path) -> bool:
    return _may_match_gemini_settings_files(
        command, folder
    ) or _may_match_gemini_policy_files(command, folder)


def _may_match_gemini_settings_files(command: str, folder: Path) -> bool:
    for path in _list_gemini_settings(folder):
        try:
            if _may_match_gemini_settings(path, command):
                return True
        except FileNotFoundError:
            continue
        except (OSError, ValueError, AttributeError, TypeError):
            return True
    return False


def _may_match_gemini_policy_files(command: str, folder: Path) -> bool:
    for policy_folder in _list_gemini_policy_folders(folder):
        try:
            for path in sorted(policy_folder.glob("*.toml")):
                policy = tomllib.loads(path.read_text(encoding="utf-8-sig"))
                if _may_match_gemini_policy(policy, command):
                    return True
        except FileNotFoundError:
            continue
        except (OSError, ValueError, TypeError):
            return True
    return False


def _find_gemini_home() -> Path:
    root = Path(os.environ.get("GEMINI_CLI_HOME") or Path.home())
    return root / ".gemini"


def _find_gemini_system() -> Path:
    program_data = Path(os.environ.get("PROGRAMDATA", r"C:\ProgramData"))
    return program_data / "gemini-cli"


def _list_gemini_projects(folder: Path) -> Iterator[Path]:
    folders = [folder]
    if project_folder := os.environ.get("GEMINI_PROJECT_DIR"):
        folders.append(Path(project_folder))
    for item in folders:
        for path in (item, *item.parents):
            yield path / ".gemini"


def _list_gemini_settings(folder: Path) -> Iterator[Path]:
    system = _find_gemini_system()
    yield _find_gemini_home() / "settings.json"
    yield Path(
        os.environ.get("GEMINI_CLI_SYSTEM_SETTINGS_PATH") or system / "settings.json"
    )
    yield Path(
        os.environ.get("GEMINI_CLI_SYSTEM_DEFAULTS_PATH")
        or system / "system-defaults.json"
    )
    for project in _list_gemini_projects(folder):
        yield project / "settings.json"


def _list_gemini_policy_folders(folder: Path) -> Iterator[Path]:
    yield _find_gemini_home() / "policies"
    yield _find_gemini_system() / "policies"
    for project in _list_gemini_projects(folder):
        yield project / "policies"


def _may_match_gemini_settings(path: Path, command: str) -> bool:
    settings = json.loads(path.read_text(encoding="utf-8-sig"))
    if not isinstance(settings, dict):
        return True
    tools = settings.get("tools") or {}
    if not isinstance(tools, dict):
        return True
    excluded = _read_rule_list(tools, "exclude") + _read_rule_list(
        settings, "excludeTools"
    )
    if any(_may_match_gemini_exclude(entry, command) for entry in excluded):
        return True
    core = _read_rule_list(tools, "core") + _read_rule_list(settings, "coreTools")
    if any(not isinstance(entry, str) for entry in core):
        return True
    return bool(core) and not any(
        entry.strip() in _GEMINI_SHELL_TOOLS for entry in core if isinstance(entry, str)
    )


def _read_rule_list(mapping: dict[str, object], key: str) -> list[object]:
    value = mapping.get(key)
    if value is None:
        return []
    if not isinstance(value, list):
        raise TypeError(f"{key} must be a list")
    return value


def _may_match_gemini_exclude(entry: object, command: str) -> bool:
    if not isinstance(entry, str):
        return True
    parsed = _CLAUDE_RULE.fullmatch(entry.strip())
    if parsed is None:
        return True
    tool, pattern = parsed[1], parsed[2] or ""
    if tool not in _GEMINI_SHELL_TOOLS:
        return False
    return not pattern or _contains_all(command, [pattern])


def _may_match_gemini_policy(policy: dict[str, object], command: str) -> bool:
    rules = policy.get("rule", [])
    if not isinstance(rules, list):
        return True
    return any(_may_match_gemini_policy_rule(rule, command) for rule in rules)


def _may_match_gemini_policy_rule(rule: object, command: str) -> bool:
    if not isinstance(rule, dict):
        return True
    if rule.get("decision") == "allow":
        return False
    if not _matches_gemini_tool(rule.get("toolName")):
        return False
    prefix = rule.get("commandPrefix")
    regex = rule.get("commandRegex")
    args_pattern = rule.get("argsPattern")
    if prefix is None and regex is None and args_pattern is None:
        return True
    return (
        (prefix is not None and _matches_gemini_prefix(prefix, command))
        or (regex is not None and _matches_gemini_regex(regex, command))
        or (args_pattern is not None and _matches_gemini_args(args_pattern, command))
    )


def _matches_gemini_tool(tool_name: object) -> bool:
    if tool_name is None:
        return True
    if isinstance(tool_name, str):
        return fnmatch.fnmatchcase("run_shell_command", tool_name)
    if isinstance(tool_name, list):
        return any(
            not isinstance(item, str) or fnmatch.fnmatchcase("run_shell_command", item)
            for item in tool_name
        )
    return True


def _matches_gemini_prefix(prefix: object, command: str) -> bool:
    prefixes = [prefix] if isinstance(prefix, str) else prefix
    if not isinstance(prefixes, list) or not prefixes:
        return True
    return any(
        not isinstance(item, str) or _contains_all(command, [item]) for item in prefixes
    )


def _matches_gemini_regex(pattern: object, command: str) -> bool:
    if not isinstance(pattern, str):
        return True
    try:
        return re.search(pattern, command) is not None
    except re.error:
        return True


def _matches_gemini_args(pattern: object, command: str) -> bool:
    if not isinstance(pattern, str):
        return True
    try:
        serialized = json.dumps({"command": command}, separators=(",", ":"))
        return (
            re.search(pattern, command) is not None
            or re.search(pattern, serialized) is not None
        )
    except re.error:
        return True


def _contains_all(command: str, pieces: list[str]) -> bool:
    text = _normalize(command)
    return all(_normalize(piece) in text for piece in pieces)


def _normalize(text: str) -> str:
    """Drop quotes, escapes and repeated spaces, which rules see through."""
    return " ".join(re.sub(r"[\"'`\\^]", "", text).lower().split())
