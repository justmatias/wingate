from pathlib import Path

import pytest

from wingate.hook.answers import answer_claude, answer_codex, answer_gemini

from .helpers import (
    build_event,
    build_gemini_event,
    decode_rewritten_command,
    read_hook_output,
    read_rewritten_command,
)

pytestmark = pytest.mark.usefixtures(
    "_put_wingate_on_path", "claude_home", "codex_home", "gemini_home"
)


def test_claude_command_is_rewritten_when_heavy(tmp_path: Path) -> None:
    answer = answer_claude(build_event("npx jest", tmp_path))
    assert read_rewritten_command(answer) == (
        "wingate --shell bash --encoded bnB4IGplc3Q= # npx jest [queued]"
    )


def test_claude_approvals_are_kept_when_command_is_rewritten(tmp_path: Path) -> None:
    answer = answer_claude(build_event("npx jest", tmp_path))
    assert "permissionDecision" not in read_hook_output(answer)


def test_other_tool_settings_are_kept_when_command_is_rewritten(
    tmp_path: Path,
) -> None:
    answer = answer_claude(build_event("npx jest", tmp_path))
    tool_input = read_hook_output(answer)["updatedInput"]
    assert isinstance(tool_input, dict)
    assert tool_input["timeout"] == 5


def test_powershell_is_used_when_claude_uses_it(tmp_path: Path) -> None:
    answer = answer_claude(build_event("npx jest", tmp_path, "PowerShell"))
    assert read_rewritten_command(answer).startswith("wingate --shell powershell ")


def test_command_survives_when_encoded(tmp_path: Path) -> None:
    command = "cd '/c/a b'\r\nnpx jest \"é 'x'\" 'say \u2713 %PATH% $HOME\\'"
    answer = answer_claude(build_event(command, tmp_path))
    assert decode_rewritten_command(answer) == command


def test_rewritten_command_is_one_line_when_original_has_several(
    tmp_path: Path,
) -> None:
    answer = answer_claude(build_event("cd a\r\nnpx jest", tmp_path))
    assert read_rewritten_command(answer).endswith(" # cd a\\nnpx jest [queued]")


def test_codex_command_is_rewritten_when_heavy(tmp_path: Path) -> None:
    answer = answer_codex(build_event("npx jest", tmp_path))
    assert read_rewritten_command(answer) == (
        "wingate --shell auto --encoded bnB4IGplc3Q=; exit $LASTEXITCODE "
        "# npx jest [queued]"
    )
    assert read_hook_output(answer)["permissionDecision"] == "allow"


def test_light_command_is_unchanged_when_hook_runs(tmp_path: Path) -> None:
    event = build_event("grep jest package.json", tmp_path)
    assert answer_claude(event) is None
    assert answer_codex(event) is None


def test_command_is_unchanged_when_tool_is_not_a_shell(tmp_path: Path) -> None:
    event = build_event("npx jest", tmp_path, "Read")
    assert answer_claude(event) is None
    assert answer_codex(event) is None


def test_command_is_unchanged_when_it_bypasses_the_queue(
    tmp_path: Path, bypass: str
) -> None:
    event = build_event(f"{bypass} npx jest", tmp_path)
    assert answer_claude(event) is None


def test_agent_is_advised_when_command_has_other_parts(tmp_path: Path) -> None:
    event = build_event("rm -rf dist && npm run build", tmp_path)
    for answer in (answer_claude(event), answer_codex(event)):
        assert "Next time" in str(read_hook_output(answer)["additionalContext"])


def test_command_is_unchanged_when_session_disables_wingate(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("WINGATE_DISABLE", "1")
    assert answer_claude(build_event("npx jest", tmp_path)) is None


def test_command_is_unchanged_when_wingate_is_not_on_path(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("PATH", "")
    assert answer_claude(build_event("npx jest", tmp_path)) is None


def test_command_is_unchanged_when_result_is_too_long(tmp_path: Path) -> None:
    event = build_event(f"npx jest {'x' * 20_000}", tmp_path)
    assert answer_claude(event) is None


def test_gemini_command_is_rewritten_when_heavy(tmp_path: Path) -> None:
    answer = answer_gemini(build_gemini_event("npx jest", tmp_path))
    output = read_hook_output(answer)
    assert output["hookEventName"] == "BeforeTool"
    assert read_rewritten_command(answer) == (
        "wingate --shell powershell --encoded bnB4IGplc3Q=; exit $LASTEXITCODE "
        "# npx jest [queued]"
    )


def test_gemini_tool_input_fields_are_kept_when_rewritten(tmp_path: Path) -> None:
    event = build_gemini_event(
        "npx jest", tmp_path, dir_path="packages/app", is_background=True
    )
    answer = answer_gemini(event)
    tool_input = read_hook_output(answer)["tool_input"]
    assert isinstance(tool_input, dict)
    assert tool_input["dir_path"] == "packages/app"
    assert tool_input["description"] == "run tests"
    assert tool_input["is_background"] is True


def test_gemini_command_is_unchanged_when_light_or_not_shell(tmp_path: Path) -> None:
    assert answer_gemini(build_gemini_event("grep jest package.json", tmp_path)) is None
    assert (
        answer_gemini(build_gemini_event("npx jest", tmp_path, tool="read_file"))
        is None
    )


def test_gemini_advises_after_tool_when_command_has_other_parts(tmp_path: Path) -> None:
    command = "rm -rf dist && npm run build"
    assert answer_gemini(build_gemini_event(command, tmp_path)) is None
    after = answer_gemini(build_gemini_event(command, tmp_path, event_name="AfterTool"))
    output = read_hook_output(after)
    assert output["hookEventName"] == "AfterTool"
    assert "Next time" in str(output["additionalContext"])


def test_gemini_adds_context_after_tool_when_command_was_queued(tmp_path: Path) -> None:
    rewritten = read_rewritten_command(
        answer_gemini(build_gemini_event("npx jest", tmp_path))
    )
    after = answer_gemini(
        build_gemini_event(rewritten, tmp_path, event_name="AfterTool")
    )
    output = read_hook_output(after)
    assert output["hookEventName"] == "AfterTool"
    assert "exit code 75" in str(output["additionalContext"])
    assert (
        answer_gemini(
            build_gemini_event(
                "grep jest package.json", tmp_path, event_name="AfterTool"
            )
        )
        is None
    )


def test_gemini_command_is_unchanged_when_result_is_too_long(tmp_path: Path) -> None:
    event = build_gemini_event(f"npx jest {'x' * 20_000}", tmp_path)
    assert answer_gemini(event) is None
