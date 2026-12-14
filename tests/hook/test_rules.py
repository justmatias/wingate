import json
from pathlib import Path

import pytest

from wingate.hook.answers import answer_claude, answer_codex, answer_gemini

from .helpers import (
    build_event,
    build_gemini_event,
)

pytestmark = pytest.mark.usefixtures(
    "_put_wingate_on_path", "claude_home", "codex_home", "gemini_home"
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


def test_command_is_unchanged_when_gemini_policy_may_match(
    gemini_home: Path, tmp_path: Path, matching_gemini_policy: str
) -> None:
    (gemini_home / "policies" / "default.toml").write_text(
        matching_gemini_policy, "utf-8"
    )
    assert answer_gemini(build_gemini_event("npx jest", tmp_path)) is None


def test_command_is_unchanged_when_gemini_settings_may_match(
    gemini_home: Path, tmp_path: Path, matching_gemini_settings: dict[str, object]
) -> None:
    (gemini_home / "settings.json").write_text(
        json.dumps(matching_gemini_settings), "utf-8"
    )
    assert answer_gemini(build_gemini_event("npx jest", tmp_path)) is None


def test_command_is_unchanged_when_gemini_policy_is_in_dir_path(tmp_path: Path) -> None:
    target = tmp_path / "sub"
    (target / ".gemini" / "policies").mkdir(parents=True)
    policy = (
        '[[rule]]\ntoolName = "run_shell_command"\n'
        'commandPrefix = "npx jest"\ndecision = "deny"\n'
    )
    (target / ".gemini" / "policies" / "local.toml").write_text(policy, "utf-8")
    event = build_gemini_event("npx jest", tmp_path, dir_path="sub")
    assert answer_gemini(event) is None


def test_command_is_unchanged_when_gemini_rule_is_in_project_dir(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    project = tmp_path / "project"
    (project / ".gemini").mkdir(parents=True)
    settings = {"tools": {"exclude": ["run_shell_command(npx jest)"]}}
    (project / ".gemini" / "settings.json").write_text(json.dumps(settings), "utf-8")
    monkeypatch.setenv("GEMINI_PROJECT_DIR", str(project))
    assert answer_gemini(build_gemini_event("npx jest", tmp_path / "other")) is None


def test_command_is_unchanged_when_gemini_settings_are_broken(
    gemini_home: Path, tmp_path: Path
) -> None:
    (gemini_home / "settings.json").write_text("{", "utf-8")
    assert answer_gemini(build_gemini_event("npx jest", tmp_path)) is None


def test_command_is_rewritten_when_gemini_rules_cannot_match(
    gemini_home: Path, tmp_path: Path
) -> None:
    policy = (
        '[[rule]]\ntoolName = "run_shell_command"\n'
        'commandPrefix = "git push"\ndecision = "deny"\n'
        '[[rule]]\ntoolName = "run_shell_command"\n'
        'commandPrefix = "npx jest"\ndecision = "allow"\n'
        '[[rule]]\ntoolName = "write_file"\ndecision = "deny"\n'
    )
    (gemini_home / "policies" / "default.toml").write_text(policy, "utf-8")
    settings = {
        "tools": {
            "exclude": ["run_shell_command(rm)", "write_file"],
            "core": ["read_file", "run_shell_command"],
        }
    }
    (gemini_home / "settings.json").write_text(json.dumps(settings), "utf-8")
    assert answer_gemini(build_gemini_event("npx jest", tmp_path)) is not None
