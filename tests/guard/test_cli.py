from pathlib import Path

import pytest

from wingate.core import win32
from wingate.guard.cli import main


def test_memory_is_shown_when_guard_checks_once(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr("sys.argv", ["wingate-guard", "--once"])
    main()
    assert "free commit" in capsys.readouterr().out


def test_second_guard_ends_when_one_is_running(
    home: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr("sys.argv", ["wingate-guard"])
    with (home / "guard.lock").open("ab") as lock:
        assert win32.lock_bytes(lock, 0)
        main()
