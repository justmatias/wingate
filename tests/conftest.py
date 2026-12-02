import json
import os
import subprocess
import sys
import uuid
import winreg
from collections.abc import Callable, Iterator
from pathlib import Path

import pytest

from wingate import win32
from wingate.classify import Shell

from . import commands
from .helpers import (
    JEST,
    JOB_NAME,
    Installation,
    build_python_command,
    copy_fake_node,
    find_candidate,
    wait_until,
)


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


@pytest.fixture
def _use_one_slot(write_settings: Callable[..., None]) -> None:
    write_settings(slots=1, poll_s=0.05, min_free=0, min_commit_mb=0)


@pytest.fixture
def _require_impossible_memory(write_settings: Callable[..., None]) -> None:
    write_settings(poll_s=0.05, min_free=0, min_commit_mb=10**9)


@pytest.fixture(params=Shell)
def shell(request: pytest.FixtureRequest) -> Shell:
    assert isinstance(request.param, Shell)
    return request.param


@pytest.fixture(params=commands.HEAVY_IN_BOTH)
def heavy_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.HEAVY_IN_BASH)
def heavy_bash_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.HEAVY_IN_POWERSHELL)
def heavy_powershell_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.LIGHT_IN_BOTH)
def light_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.LIGHT_IN_BASH)
def light_bash_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.LIGHT_IN_POWERSHELL)
def light_powershell_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(
    params=[
        {"slots": 0},
        {"slots": True},
        {"slots": "3"},
        {"min_free": -1},
        {"poll_s": 0},
        {"guard_dry_run": 1},
    ]
)
def wrong_setting(request: pytest.FixtureRequest) -> dict[str, object]:
    assert isinstance(request.param, dict)
    return request.param


@pytest.fixture
def job() -> Iterator[win32.Job]:
    job = win32.Job(JOB_NAME)
    yield job
    job.close()


@pytest.fixture
def sleeper(job: win32.Job) -> subprocess.Popen[bytes]:
    command = build_python_command("import threading; threading.Event().wait(60)")
    return win32.start_in_job(command, job, os.environ)


@pytest.fixture
def lock_file(tmp_path: Path) -> Path:
    path = tmp_path / "lock"
    path.touch()
    return path


@pytest.fixture
def print_arguments_batch_file(tmp_path: Path) -> Path:
    """A .cmd file like npx.cmd: it hands its arguments to a program."""
    program, script = build_python_command("")[0], tmp_path / "print.py"
    script.write_text("import json, sys; print(json.dumps(sys.argv[1:]))", "utf-8")
    path = tmp_path / "print arguments.cmd"
    path.write_text(f'@"{program}" "{script}" %*\n@exit /b 7\n', encoding="utf-8")
    return path


@pytest.fixture
def fake_test() -> Iterator[Callable[[Path], subprocess.Popen[bytes]]]:
    """Starts a process that the guard takes for Jest."""
    started: list[subprocess.Popen[bytes]] = []

    def start(folder: Path) -> subprocess.Popen[bytes]:
        process = subprocess.Popen(  # pylint: disable=consider-using-with
            f'"{copy_fake_node(folder)}" /d /c pause {JEST}',
            stdin=subprocess.PIPE,
            stdout=subprocess.DEVNULL,
        )
        started.append(process)
        wait_until(lambda: find_candidate(process.pid))
        return process

    yield start
    for process in started:
        process.kill()
        process.communicate()


@pytest.fixture
def claude_home(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    folder = tmp_path / "claude"
    folder.mkdir()
    monkeypatch.setenv("CLAUDE_CONFIG_DIR", str(folder))
    return folder


@pytest.fixture
def codex_home(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    folder = tmp_path / "codex"
    (folder / "rules").mkdir(parents=True)
    monkeypatch.setenv("CODEX_HOME", str(folder))
    return folder


@pytest.fixture
def _put_wingate_on_path(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    (tmp_path / "bin").mkdir()
    (tmp_path / "bin" / "wingate.exe").touch()
    monkeypatch.setenv("PATH", str(tmp_path / "bin"))


@pytest.fixture(
    params=[
        {"deny": ["Bash(npx jest:*)"]},
        {"deny": ["Bash(npx jest)"]},
        {"ask": ["Bash(*jest*)"]},
        {"deny": ["Bash"]},
        {"deny": ["Read(./secrets/**)"]},
        {"deny": ["Edit(**)"]},
        {"deny": 1},
        {"deny": ["*"]},
        {"deny": ["Read(.en[v])"]},
    ]
)
def matching_claude_permissions(request: pytest.FixtureRequest) -> dict[str, object]:
    assert isinstance(request.param, dict)
    return request.param


@pytest.fixture(
    params=[
        'prefix_rule(pattern=["npx", "jest"], decision="forbidden")',
        'prefix_rule(pattern=["npx", ["tsc", "jest"]], decision="prompt")',
        'prefix_rule(["npx", "jest"], "forbidden")',
        'prefix_rule(pattern=words, decision="prompt")',
        'prefix_rule(pattern=["npx", word], decision=choice)',
        "not a rule (",
    ]
)
def matching_codex_rule(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=["claude", "codex"])
def agent(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=["50%", 'say "hi"', "a\nb"])
def unsafe_argument(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(
    params=[
        "WINGATE_BYPASS=1",
        "$env:WINGATE_BYPASS='1';",
        '$env:WINGATE_BYPASS = "1";',
    ]
)
def bypass(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(
    params=[
        JEST,
        r'node "C:\a b\node_modules\typescript\lib\tsc.js" --noEmit',
        "node /app/node_modules/.bin/vitest run",
        r"node C:\app\node_modules\jest-worker\build\processChild.js",
        r"node C:\app\node_modules\nx\dist\bin\run-executor.js",
        "node jest --watch",
    ]
)
def stoppable_command_line(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(
    params=[
        r"node C:\app\server.js",
        r"node C:\app\node_modules\typescript\lib\tsserver.js",
        r"node C:\Users\a\.vscode\extensions\eslint\node_modules\eslint\x.js",
        r"node C:\npm\node_modules\@anthropic-ai\claude-code\cli.js -p jest now",
        r"node C:\npm\node_modules\@openai\codex\bin\codex.js jest ",
        r"node C:\app\node_modules\jest-mcp-server\index.js",
    ]
)
def protected_command_line(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(
    params=["chrome.exe", "Code.exe", "docker.exe", "claude.exe", "wingate.exe"]
)
def protected_program(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture
def installation_place(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> Iterator[Installation]:
    name = f"WingateTest{uuid.uuid4().hex}"
    place = Installation(tmp_path / "install here", name, rf"Software\{name}")
    for folder in (place.claude.parent, place.codex.parent):
        folder.mkdir(parents=True)
    settings = {"hooks": {"PreToolUse": [{"hooks": [{"command": "other.exe"}]}]}}
    place.claude.write_text(json.dumps(settings), "utf-8")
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
                *("-File", str(Path(__file__).parent.parent / script)),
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
    options = ("-NoGuard", "-ClaudeHook", "-CodexHook", "-Python", python)
    run_installer("install.ps1", *options)
    return installation_place


@pytest.fixture(params=commands.UNSURE_IN_BASH)
def unsure_bash_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.UNSURE_IN_POWERSHELL)
def unsure_powershell_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.JOINED_IN_BOTH)
def joined_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)
