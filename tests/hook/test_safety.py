import json
from pathlib import Path

import pytest

from wingate.hook.answers import answer_claude, answer_codex

from .helpers import (
    build_event,
    decode_rewritten_command,
)

pytestmark = pytest.mark.usefixtures(
    "_put_wingate_on_path", "claude_home", "codex_home"
)


def test_command_is_not_rewritten_when_it_may_hide_something(
    tmp_path: Path, unsure_command: str
) -> None:
    answers = [
        answer_claude(build_event(unsure_command, tmp_path)),
        answer_claude(build_event(unsure_command, tmp_path, "PowerShell")),
        answer_codex(build_event(unsure_command, tmp_path)),
    ]
    assert "updatedInput" not in json.dumps(answers)
    assert "permissionDecision" not in json.dumps(answers)


def test_command_is_rewritten_when_other_parts_are_harmless(
    tmp_path: Path, joined_command: str
) -> None:
    for answer in (answer_claude, answer_codex):
        rewritten = answer(build_event(joined_command, tmp_path))
        assert decode_rewritten_command(rewritten) == joined_command
