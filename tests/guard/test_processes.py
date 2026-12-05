import json
import subprocess
from collections.abc import Callable
from pathlib import Path

from tests.helpers import JEST
from wingate.core import win32
from wingate.guard.processes import is_stoppable, stop_candidate

from .helpers import RuntimeCommand, find_candidate


def test_is_stoppable_when_runtime_runs_a_test_or_lint(
    stoppable_command: RuntimeCommand,
) -> None:
    assert is_stoppable(*stoppable_command)


def test_is_protected_when_runtime_runs_something_else(
    protected_command: RuntimeCommand,
) -> None:
    assert not is_stoppable(*protected_command)


def test_is_protected_when_program_is_not_a_runtime(protected_program: str) -> None:
    assert not is_stoppable(protected_program, JEST)


def test_process_outside_the_queue_has_no_job_when_stopped(
    home: Path,
    tmp_path: Path,
    fake_test: Callable[[Path], subprocess.Popen[bytes]],
) -> None:
    process = fake_test(tmp_path)
    candidate = find_candidate(process.pid)
    assert candidate is not None
    memory = win32.Memory(free_percent=5, free_commit_mb=100)
    stop_candidate(candidate, memory, home / "guard.jsonl", dry_run=False)
    entry = json.loads((home / "guard.jsonl").read_text(encoding="utf-8"))
    assert (entry["event"], entry["job"]) == ("kill", None)
