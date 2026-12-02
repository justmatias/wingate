import io
import json
import sys
from pathlib import Path

import pytest

from wingate import hook

from .helpers import (
    build_event,
    decode_rewritten_command,
    read_hook_output,
    read_rewritten_command,
)

pytestmark = pytest.mark.usefixtures(
    "_put_wingate_on_path", "claude_home", "codex_home"
)


def test_claude_command_is_rewritten_when_heavy(tmp_path: Path) -> None:
    answer = hook.answer_claude(build_event("npx jest", tmp_path))
    assert read_rewritten_command(answer) == (
        "wingate --shell bash --encoded bnB4IGplc3Q= # npx jest [queued]"
    )


def test_claude_approvals_are_kept_when_command_is_rewritten(tmp_path: Path) -> None:
    answer = hook.answer_claude(build_event("npx jest", tmp_path))
    assert "permissionDecision" not in read_hook_output(answer)


def test_other_tool_settings_are_kept_when_command_is_rewritten(
    tmp_path: Path,
) -> None:
    answer = hook.answer_claude(build_event("npx jest", tmp_path))
    tool_input = read_hook_output(answer)["updatedInput"]
    assert isinstance(tool_input, dict)
    assert tool_input["timeout"] == 5


def test_powershell_is_used_when_claude_uses_it(tmp_path: Path) -> None:
    answer = hook.answer_claude(build_event("npx jest", tmp_path, "PowerShell"))
    assert read_rewritten_command(answer).startswith("wingate --shell powershell ")


def test_command_survives_when_encoded(tmp_path: Path) -> None:
    command = "cd '/c/a b'\r\nnpx jest \"é 'x'\" # \u2713 %PATH% \\\\"
    answer = hook.answer_claude(build_event(command, tmp_path))
    assert decode_rewritten_command(answer) == command


def test_rewritten_command_is_one_line_when_original_has_several(
    tmp_path: Path,
) -> None:
    answer = hook.answer_claude(build_event("cd a\r\nnpx jest", tmp_path))
    assert read_rewritten_command(answer).endswith(" # cd a\\nnpx jest [queued]")


def test_codex_command_is_rewritten_when_heavy(tmp_path: Path) -> None:
    answer = hook.answer_codex(build_event("npx jest", tmp_path))
    assert read_rewritten_command(answer) == (
        "wingate --shell auto --encoded bnB4IGplc3Q=; exit $LASTEXITCODE "
        "# npx jest [queued]"
    )
    assert read_hook_output(answer)["permissionDecision"] == "allow"


def test_light_command_is_unchanged_when_hook_runs(tmp_path: Path) -> None:
    event = build_event("grep jest package.json", tmp_path)
    assert hook.answer_claude(event) is None
    assert hook.answer_codex(event) is None


def test_command_is_unchanged_when_tool_is_not_a_shell(tmp_path: Path) -> None:
    event = build_event("npx jest", tmp_path, "Read")
    assert hook.answer_claude(event) is None
    assert hook.answer_codex(event) is None


def test_command_is_unchanged_when_it_bypasses_the_queue(
    tmp_path: Path, bypass: str
) -> None:
    event = build_event(f"{bypass} npx jest", tmp_path)
    assert hook.answer_claude(event) is None


def test_bash_command_is_not_rewritten_when_it_has_other_parts(
    tmp_path: Path, unsure_bash_command: str
) -> None:
    event = build_event(unsure_bash_command, tmp_path)
    for answer in (hook.answer_claude(event), hook.answer_codex(event)):
        assert "updatedInput" not in json.dumps(answer)
        assert "permissionDecision" not in json.dumps(answer)


def test_powershell_command_is_not_rewritten_when_it_has_other_parts(
    tmp_path: Path, unsure_powershell_command: str
) -> None:
    event = build_event(unsure_powershell_command, tmp_path, "PowerShell")
    assert "updatedInput" not in json.dumps(hook.answer_claude(event))
    event = build_event(unsure_powershell_command, tmp_path)
    assert "updatedInput" not in json.dumps(hook.answer_codex(event))


def test_agent_is_advised_when_command_has_other_parts(tmp_path: Path) -> None:
    event = build_event("rm -rf dist && npm run build", tmp_path)
    for answer in (hook.answer_claude(event), hook.answer_codex(event)):
        assert "Next time" in str(read_hook_output(answer)["additionalContext"])


def test_command_is_rewritten_when_other_parts_are_harmless(
    tmp_path: Path, joined_command: str
) -> None:
    for answer in (hook.answer_claude, hook.answer_codex):
        rewritten = answer(build_event(joined_command, tmp_path))
        assert decode_rewritten_command(rewritten) == joined_command


def test_command_is_unchanged_when_rule_is_in_the_opened_project(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    project = tmp_path / "project"
    (project / ".claude").mkdir(parents=True)
    settings = {"permissions": {"deny": ["Bash(npx jest:*)"]}}
    (project / ".claude" / "settings.json").write_text(json.dumps(settings), "utf-8")
    monkeypatch.setenv("CLAUDE_PROJECT_DIR", str(project))
    assert hook.answer_claude(build_event("npx jest", tmp_path / "other")) is None


def test_command_is_unchanged_when_session_disables_wingate(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("WINGATE_DISABLE", "1")
    assert hook.answer_claude(build_event("npx jest", tmp_path)) is None


def test_command_is_unchanged_when_wingate_is_not_on_path(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("PATH", "")
    assert hook.answer_claude(build_event("npx jest", tmp_path)) is None


def test_command_is_unchanged_when_result_is_too_long(tmp_path: Path) -> None:
    event = build_event(f"npx jest {'x' * 20_000}", tmp_path)
    assert hook.answer_claude(event) is None


def test_command_is_unchanged_when_claude_rule_may_match(
    claude_home: Path, tmp_path: Path, matching_claude_permissions: dict[str, object]
) -> None:
    settings = {"permissions": matching_claude_permissions}
    (claude_home / "settings.json").write_text(json.dumps(settings), "utf-8")
    event = build_event("cat secrets/a; npx  'jest'", tmp_path)
    assert hook.answer_claude(event) is None


def test_command_is_unchanged_when_project_rule_may_match(tmp_path: Path) -> None:
    (tmp_path / ".claude").mkdir()
    settings = {"permissions": {"deny": ["Bash(npx jest:*)"]}}
    path = tmp_path / ".claude" / "settings.local.json"
    path.write_text(json.dumps(settings), "utf-8")
    assert hook.answer_claude(build_event("npx jest", tmp_path / "a")) is None


def test_command_is_unchanged_when_claude_settings_are_broken(
    claude_home: Path, tmp_path: Path
) -> None:
    (claude_home / "settings.json").write_text("{", "utf-8")
    assert hook.answer_claude(build_event("npx jest", tmp_path)) is None


def test_command_is_unchanged_when_any_powershell_rule_exists(
    claude_home: Path, tmp_path: Path
) -> None:
    settings = {"permissions": {"deny": ["PowerShell(Remove-Item:*)"]}}
    (claude_home / "settings.json").write_text(json.dumps(settings), "utf-8")
    event = build_event("npx jest", tmp_path, "PowerShell")
    assert hook.answer_claude(event) is None


def test_command_is_rewritten_when_claude_rules_cannot_match(
    claude_home: Path, tmp_path: Path
) -> None:
    permissions = {
        "deny": ["Bash(rm -rf:*)", "WebFetch", "Read(./.env)", "PowerShell(x)"],
        "allow": ["Bash(npx jest:*)"],
    }
    settings = {"permissions": permissions}
    (claude_home / "settings.json").write_text(json.dumps(settings), "utf-8")
    assert hook.answer_claude(build_event("npx jest", tmp_path)) is not None


def test_command_is_unchanged_when_codex_rule_may_match(
    codex_home: Path, tmp_path: Path, matching_codex_rule: str
) -> None:
    (codex_home / "rules" / "default.rules").write_text(matching_codex_rule, "utf-8")
    assert hook.answer_codex(build_event("npx jest", tmp_path)) is None


def test_command_is_rewritten_when_codex_rules_cannot_match(
    codex_home: Path, tmp_path: Path
) -> None:
    rules = (
        'prefix_rule(pattern=["git", "push"], decision="forbidden")\n'
        'prefix_rule(pattern=["npx", "jest"])\n'
        'prefix_rule(pattern=["npx"], decision="allow")\n'
    )
    (codex_home / "rules" / "default.rules").write_text(rules, "utf-8")
    assert hook.answer_codex(build_event("npx jest", tmp_path)) is not None


def test_answer_is_printed_when_agent_sends_an_event(
    tmp_path: Path,
    agent: str,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    text = json.dumps(build_event("npx jest é", tmp_path)).encode()
    monkeypatch.setattr(sys, "argv", ["wingate-hook", agent])
    monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(io.BytesIO(text)))
    hook.main()
    answer = json.loads(capsys.readouterr().out)
    assert decode_rewritten_command(answer) == "npx jest é"


def test_nothing_is_printed_when_event_is_broken(
    agent: str, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr(sys, "argv", ["wingate-hook", agent])
    monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(io.BytesIO(b"[")))
    hook.main()
    assert not capsys.readouterr().out
