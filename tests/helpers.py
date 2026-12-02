import os
import shutil
import subprocess
import sys
import threading
import time
from collections.abc import Callable, Sequence
from pathlib import Path

JOB_NAME = f"wingate-test-{os.getpid()}"
JEST = r"C:\app\node_modules\jest\bin\jest.js"
WINGATE = (sys.executable, "-m", "wingate.runner.cli")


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


def copy_fake_node(folder: Path) -> Path:
    """Copy cmd.exe under a name that the guard takes for Node."""
    program = folder / "node.exe"
    if not program.exists():
        shutil.copy(os.environ["COMSPEC"], program)
    return program
