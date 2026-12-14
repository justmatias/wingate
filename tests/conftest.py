import json
from collections.abc import Callable
from pathlib import Path

import pytest


@pytest.fixture(autouse=True)
def home(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    folder = tmp_path / "wingate home"
    folder.mkdir()
    monkeypatch.setenv("WINGATE_HOME", str(folder))
    # The tests themselves may run inside `wingate`.
    for name in ("WINGATE_HELD", "WINGATE_DISABLE"):
        monkeypatch.delenv(name, raising=False)
    return folder


@pytest.fixture
def write_settings(home: Path) -> Callable[..., None]:
    def write(**settings: object) -> None:
        path = home / "config.json"
        path.write_text(json.dumps(settings), encoding="utf-8")

    return write


@pytest.fixture(params=["claude", "codex", "gemini"])
def agent(request: pytest.FixtureRequest) -> str:
    return str(request.param)
