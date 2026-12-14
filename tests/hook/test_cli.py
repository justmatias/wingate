import io
import json
import sys
from pathlib import Path

import pytest

from wingate.hook.cli import main

from .helpers import build_event, build_gemini_event, decode_rewritten_command

pytestmark = pytest.mark.usefixtures(
    "_put_wingate_on_path", "claude_home", "codex_home", "gemini_home"
)


def test_answer_is_printed_when_agent_sends_an_event(
    tmp_path: Path,
    agent: str,
    monkeypatch: pytest.MonkeyPatch,
    capsys: pytest.CaptureFixture[str],
) -> None:
    event = (
        build_gemini_event("npx jest 'é'", tmp_path)
        if agent == "gemini"
        else build_event("npx jest 'é'", tmp_path)
    )
    text = json.dumps(event).encode()
    monkeypatch.setattr(sys, "argv", ["wingate-hook", agent])
    monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(io.BytesIO(text)))
    main()
    answer = json.loads(capsys.readouterr().out)
    assert decode_rewritten_command(answer) == "npx jest 'é'"


def test_nothing_is_printed_when_event_is_broken(
    agent: str, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr(sys, "argv", ["wingate-hook", agent])
    monkeypatch.setattr(sys, "stdin", io.TextIOWrapper(io.BytesIO(b"[")))
    main()
    assert not capsys.readouterr().out
