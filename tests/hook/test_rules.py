import json
from pathlib import Path

import pytest

from wingate.hook.answers import answer_claude, answer_codex

from .helpers import (
    build_event,
)

pytestmark = pytest.mark.usefixtures(
    "_put_wingate_on_path", "claude_home", "codex_home"
)


def test_command_is_unchanged_when_rule_is_in_the_opened_project(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    project = tmp_path / "project"
    (project / ".claude").mkdir(parents=True)
    settings = {"permissions": {"deny": ["Bash(npx jest:*)"]}}
    (project / ".claude" / "settings.json").write_text(json.dumps(settings), "utf-8")
    monkeypatch.setenv("CLAUDE_PROJECT_DIR", str(project))
    assert answer_claude(build_event("npx jest", tmp_path / "other")) is None


def test_command_is_unchanged_when_claude_rule_may_match(
    claude_home: Path, tmp_path: Path, matching_claude_permissions: dict[str, object]
) -> None:
    settings = {"permissions": matching_claude_permissions}
    (claude_home / "settings.json").write_text(json.dumps(settings), "utf-8")
    event = build_event("cat secrets/a; npx  'jest'", tmp_path)
    assert answer_claude(event) is None


def test_command_is_unchanged_when_project_rule_may_match(tmp_path: Path) -> None:
    (tmp_path / ".claude").mkdir()
    settings = {"permissions": {"deny": ["Bash(npx jest:*)"]}}
    path = tmp_path / ".claude" / "settings.local.json"
    path.write_text(json.dumps(settings), "utf-8")
    assert answer_claude(build_event("npx jest", tmp_path / "a")) is None


def test_command_is_unchanged_when_claude_settings_are_broken(
    claude_home: Path, tmp_path: Path
) -> None:
    (claude_home / "settings.json").write_text("{", "utf-8")
    assert answer_claude(build_event("npx jest", tmp_path)) is None


def test_command_is_unchanged_when_any_powershell_rule_exists(
    claude_home: Path, tmp_path: Path
) -> None:
    settings = {"permissions": {"deny": ["PowerShell(Remove-Item:*)"]}}
    (claude_home / "settings.json").write_text(json.dumps(settings), "utf-8")
    event = build_event("npx jest", tmp_path, "PowerShell")
    assert answer_claude(event) is None


def test_command_is_rewritten_when_claude_rules_cannot_match(
    claude_home: Path, tmp_path: Path
) -> None:
    permissions = {
        "deny": [
            "Bash(rm -rf:*)",
            "WebFetch",
            "Read(./.env)",
            "PowerShell(x)",
            "mcp__a-b__c",
        ],
        "allow": ["Bash(npx jest:*)"],
    }
    settings = {"permissions": permissions}
    (claude_home / "settings.json").write_text(json.dumps(settings), "utf-8")
    assert answer_claude(build_event("npx jest", tmp_path)) is not None


def test_command_is_unchanged_when_codex_rule_may_match(
    codex_home: Path, tmp_path: Path, matching_codex_rule: str
) -> None:
    (codex_home / "rules" / "default.rules").write_text(matching_codex_rule, "utf-8")
    assert answer_codex(build_event("npx jest", tmp_path)) is None


def test_command_is_rewritten_when_codex_rules_cannot_match(
    codex_home: Path, tmp_path: Path
) -> None:
    rules = (
        'prefix_rule(pattern=["git", "push"], decision="forbidden")\n'
        'prefix_rule(pattern=["npx", "jest"])\n'
        'prefix_rule(pattern=["npx"], decision="allow")\n'
    )
    (codex_home / "rules" / "default.rules").write_text(rules, "utf-8")
    assert answer_codex(build_event("npx jest", tmp_path)) is not None
