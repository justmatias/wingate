import json
import subprocess
import sys
import uuid
import winreg
from collections.abc import Callable, Iterator
from pathlib import Path

import pytest

from .helpers import Installation


@pytest.fixture
def installation_place(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> Iterator[Installation]:
    name = f"WingateTest{uuid.uuid4().hex}"
    place = Installation(tmp_path / "install here", name, rf"Software\{name}")
    for folder in (place.claude.parent, place.codex.parent, place.gemini.parent):
        folder.mkdir(parents=True)
    settings = {"hooks": {"PreToolUse": [{"hooks": [{"command": "other.exe"}]}]}}
    place.claude.write_text(json.dumps(settings), "utf-8")
    gemini_settings = {"hooks": {"BeforeTool": [{"hooks": [{"command": "other.exe"}]}]}}
    place.gemini.write_text(json.dumps(gemini_settings), "utf-8")
    other = r"%USERPROFILE%\other"
    with winreg.CreateKey(winreg.HKEY_CURRENT_USER, place.environment_key) as key:
        winreg.SetValueEx(key, "Path", 0, winreg.REG_EXPAND_SZ, other)
    for variable, value in place.environment.items():
        monkeypatch.setenv(variable, value)
    yield place
    place.remove_login_task()
    winreg.DeleteKey(winreg.HKEY_CURRENT_USER, place.environment_key)


@pytest.fixture
def run_installer(installation_place: Installation) -> Callable[..., None]:
    def run(script: str, *options: str) -> None:
        result = subprocess.run(
            [
                *("powershell", "-NoProfile", "-ExecutionPolicy", "Bypass"),
                *("-File", str(Path(__file__).parents[2] / script)),
                *("-TaskName", installation_place.task),
                *("-EnvironmentKey", rf"HKCU:\{installation_place.environment_key}"),
                *options,
            ],
            capture_output=True,
            text=True,
            errors="replace",
            check=False,
        )
        assert result.returncode == 0, result.stdout + result.stderr

    return run


@pytest.fixture
def installation(
    installation_place: Installation, run_installer: Callable[..., None]
) -> Installation:
    python = str(Path(sys.base_prefix) / "python.exe")
    options = (
        "-NoGuard",
        "-ClaudeHook",
        "-CodexHook",
        "-GeminiHook",
        "-Python",
        python,
    )
    run_installer("install.ps1", *options)
    return installation_place
