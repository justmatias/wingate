import ast
import json
import os
import re
from collections.abc import Iterator
from pathlib import Path

from wingate.core.shell import Shell

# Agents check their rules against the command the hook returns, not the one the
# agent sent. A rewritten command would slip past a rule, so a command that a rule
# may match must not be rewritten. When unsure, these functions say it may match.
_CLAUDE_RULE = re.compile(r"(\w+)(?:\((.*)\))?", re.DOTALL)
_FILE_TOOLS = {"Read", "Edit", "Write", "MultiEdit", "NotebookEdit", "Glob", "Grep"}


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


def _contains_all(command: str, pieces: list[str]) -> bool:
    text = _normalize(command)
    return all(_normalize(piece) in text for piece in pieces)


def _normalize(text: str) -> str:
    """Drop quotes, escapes and repeated spaces, which rules see through."""
    return " ".join(re.sub(r"[\"'`\\^]", "", text).lower().split())
