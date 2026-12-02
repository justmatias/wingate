import os
import shutil
import subprocess
import sys
import threading
import time
import winreg
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path

from wingate import guard
from wingate.shells import decode_command

JOB_NAME = f"wingate-test-{os.getpid()}"
JEST = r"C:\app\node_modules\jest\bin\jest.js"
WINGATE = (sys.executable, "-m", "wingate.cli")


def wait_until(condition: Callable[[], object], limit_s: float = 20) -> None:
    deadline = time.monotonic() + limit_s
    while not condition():
        if time.monotonic() > deadline:
            raise TimeoutError("the condition never became true")
        threading.Event().wait(0.02)


def run_wingate(
    *arguments: str, program: Sequence[str] = WINGATE
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [*program, *arguments],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
        timeout=60,
    )


def start_wingate(
    *arguments: str, program: Sequence[str] = WINGATE
) -> subprocess.Popen[bytes]:
    return subprocess.Popen(
        [*program, *arguments],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )


def build_python_command(code: str) -> list[str]:
    return [sys.executable, "-c", code]


def build_command_that_waits(started: Path) -> list[str]:
    """Build a command that starts a child, and whose child says it has started."""
    child = (
        "import os, threading; from pathlib import Path;"
        f"Path({str(started)!r}).write_text(str(os.getpid()));"
        "threading.Event().wait(60)"
    )
    return build_python_command(
        f"import subprocess, sys; subprocess.call([sys.executable, '-c', {child!r}])"
    )


def is_running(process_id: int) -> bool:
    listed = subprocess.run(
        ["tasklist", "/nh", "/fi", f"pid eq {process_id}"],
        capture_output=True,
        text=True,
        check=True,
    )
    return str(process_id) in listed.stdout


def count_waiting() -> int:
    for line in run_wingate("status").stdout.splitlines():
        if line.startswith("waiting: "):
            return int(line.removeprefix("waiting: "))
    raise AssertionError("no waiting line")


def wait_for_line(length: int) -> None:
    wait_until(lambda: count_waiting() == length)


def build_event(command: str, folder: Path, tool: str = "Bash") -> dict[str, object]:
    return {
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "cwd": str(folder),
        "tool_input": {"command": command, "timeout": 5},
    }


def read_hook_output(answer: dict[str, object] | None) -> dict[str, object]:
    assert answer is not None
    output = answer["hookSpecificOutput"]
    assert isinstance(output, dict)
    return output


def read_rewritten_command(answer: dict[str, object] | None) -> str:
    tool_input = read_hook_output(answer)["updatedInput"]
    assert isinstance(tool_input, dict)
    return str(tool_input["command"])


def decode_rewritten_command(answer: dict[str, object] | None) -> str:
    words = read_rewritten_command(answer).split()
    return decode_command(words[words.index("--encoded") + 1].rstrip(";"))


def copy_fake_node(folder: Path) -> Path:
    """Copy cmd.exe under a name that the guard takes for Node."""
    program = folder / "node.exe"
    if not program.exists():
        shutil.copy(os.environ["COMSPEC"], program)
    return program


def find_candidate(process_id: int) -> guard.Candidate | None:
    for candidate in guard.list_candidates():
        if candidate.process_id == process_id:
            return candidate
    return None


@dataclass(frozen=True)
class Installation:
    """An installation that shares nothing with the user's own."""

    folder: Path
    task: str
    environment_key: str

    @property
    def program(self) -> Path:
        return self.folder / "local" / "wingate"

    @property
    def launcher(self) -> Path:
        return self.program / "bin" / "wingate.exe"

    @property
    def state(self) -> Path:
        return self.folder / "wingate state"

    @property
    def claude(self) -> Path:
        return self.folder / "claude" / "settings.json"

    @property
    def codex(self) -> Path:
        return self.folder / "codex" / "hooks.json"

    @property
    def environment(self) -> dict[str, str]:
        return {
            "LOCALAPPDATA": str(self.folder / "local"),
            "WINGATE_HOME": str(self.state),
            "CLAUDE_CONFIG_DIR": str(self.claude.parent),
            "CODEX_HOME": str(self.codex.parent),
        }

    def read_path(self) -> str:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, self.environment_key) as key:
            return str(winreg.QueryValueEx(key, "Path")[0])

    def read_everything(self) -> dict[str, str]:
        files = (self.claude, self.codex, self.state / "config.json")
        texts = {path.name: path.read_text("utf-8") for path in files}
        backups = len(list(self.folder.rglob("*.bak-wingate-*")))
        return {**texts, "path": self.read_path(), "backups": str(backups)}

    def has_login_task(self) -> bool:
        query = ["schtasks", "/query", "/tn", self.task]
        return subprocess.run(query, capture_output=True, check=False).returncode == 0

    def remove_login_task(self) -> None:
        for action in (["/end"], ["/delete", "/f"]):
            command = ["schtasks", *action, "/tn", self.task]
            subprocess.run(command, capture_output=True, check=False)
