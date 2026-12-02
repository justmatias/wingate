import dataclasses
import json
import subprocess
from collections.abc import Callable
from pathlib import Path

from wingate.core import win32
from wingate.core.kills import CUT_SHORT_EXIT_CODE
from wingate.guard.processes import (
    Candidate,
)
from wingate.guard.watch import Guard

from .helpers import find_candidate

LOW_COMMIT = win32.Memory(free_percent=90, free_commit_mb=100)
LOW_RAM = win32.Memory(free_percent=5, free_commit_mb=90_000)
PLENTY = win32.Memory(free_percent=90, free_commit_mb=90_000)


def test_only_the_target_stops_when_commit_is_low(
    home: Path,
    tmp_path: Path,
    fake_test: Callable[[Path], subprocess.Popen[bytes]],
) -> None:
    target, other = fake_test(tmp_path), fake_test(tmp_path)
    candidates = [find_candidate(process.pid) for process in (target, other)]
    present = [candidate for candidate in candidates if candidate is not None]
    checker = Guard(home, lambda: LOW_COMMIT, lambda: present)
    assert checker.check() == 5
    assert target.wait(timeout=20) == CUT_SHORT_EXIT_CODE
    assert other.poll() is None


def test_process_stops_when_ram_is_low(
    home: Path,
    tmp_path: Path,
    fake_test: Callable[[Path], subprocess.Popen[bytes]],
) -> None:
    target = fake_test(tmp_path)
    candidate = find_candidate(target.pid)
    assert candidate is not None
    Guard(home, lambda: LOW_RAM, lambda: [candidate]).check()
    assert target.wait(timeout=20) == CUT_SHORT_EXIT_CODE


def test_nothing_is_looked_for_when_there_is_plenty_of_memory(home: Path) -> None:
    def fail() -> list[Candidate]:
        raise AssertionError("looked for processes")

    assert Guard(home, lambda: PLENTY, fail).check() == 2


def test_process_is_spared_when_its_id_was_reused(
    home: Path,
    tmp_path: Path,
    fake_test: Callable[[Path], subprocess.Popen[bytes]],
) -> None:
    process = fake_test(tmp_path)
    candidate = find_candidate(process.pid)
    assert candidate is not None
    ended = dataclasses.replace(candidate, creation_time=candidate.creation_time - 1)
    Guard(home, lambda: LOW_RAM, lambda: [ended]).check()
    assert process.poll() is None
    events = (home / "guard.jsonl").read_text(encoding="utf-8")
    assert "kill" not in events


def test_process_is_spared_when_dry_run_is_on(
    home: Path,
    tmp_path: Path,
    write_settings: Callable[..., None],
    fake_test: Callable[[Path], subprocess.Popen[bytes]],
) -> None:
    write_settings(guard_dry_run=True)
    process = fake_test(tmp_path)
    candidate = find_candidate(process.pid)
    assert candidate is not None
    Guard(home, lambda: LOW_RAM, lambda: [candidate]).check()
    assert process.poll() is None
    assert '"dry_run"' in (home / "guard.jsonl").read_text(encoding="utf-8")


def test_warning_is_logged_once_when_memory_stays_low(home: Path) -> None:
    checker = Guard(home, lambda: LOW_RAM, list)
    checker.check()
    checker.check()
    lines = (home / "guard.jsonl").read_text(encoding="utf-8").splitlines()
    events = [json.loads(line)["event"] for line in lines]
    assert events == ["warn", "no_candidate"]
