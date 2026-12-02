import dataclasses
import json
import subprocess
from collections.abc import Callable
from pathlib import Path

import pytest

from wingate import guard, win32

from .helpers import JEST, find_candidate

LOW_COMMIT = win32.Memory(free_percent=90, free_commit_mb=100)
LOW_RAM = win32.Memory(free_percent=5, free_commit_mb=90_000)
PLENTY = win32.Memory(free_percent=90, free_commit_mb=90_000)


def test_is_stoppable_when_node_runs_a_test_or_build(
    stoppable_command_line: str,
) -> None:
    assert guard.is_stoppable("node.exe", stoppable_command_line)


def test_is_protected_when_node_runs_something_else(
    protected_command_line: str,
) -> None:
    assert not guard.is_stoppable("node.exe", protected_command_line)


def test_is_protected_when_program_is_not_a_runtime(protected_program: str) -> None:
    assert not guard.is_stoppable(protected_program, JEST)


def test_only_the_target_stops_when_commit_is_low(
    home: Path,
    tmp_path: Path,
    fake_test: Callable[[Path], subprocess.Popen[bytes]],
) -> None:
    target, other = fake_test(tmp_path), fake_test(tmp_path)
    candidates = [find_candidate(process.pid) for process in (target, other)]
    present = [candidate for candidate in candidates if candidate is not None]
    checker = guard.Guard(home, lambda: LOW_COMMIT, lambda: present)
    assert checker.check() == 5
    assert target.wait(timeout=20) == guard.CUT_SHORT_EXIT_CODE
    assert other.poll() is None


def test_process_stops_when_ram_is_low(
    home: Path,
    tmp_path: Path,
    fake_test: Callable[[Path], subprocess.Popen[bytes]],
) -> None:
    target = fake_test(tmp_path)
    candidate = find_candidate(target.pid)
    assert candidate is not None
    guard.Guard(home, lambda: LOW_RAM, lambda: [candidate]).check()
    assert target.wait(timeout=20) == guard.CUT_SHORT_EXIT_CODE


def test_nothing_is_looked_for_when_there_is_plenty_of_memory(home: Path) -> None:
    def fail() -> list[guard.Candidate]:
        raise AssertionError("looked for processes")

    assert guard.Guard(home, lambda: PLENTY, fail).check() == 2


def test_process_is_spared_when_its_id_was_reused(
    home: Path,
    tmp_path: Path,
    fake_test: Callable[[Path], subprocess.Popen[bytes]],
) -> None:
    process = fake_test(tmp_path)
    candidate = find_candidate(process.pid)
    assert candidate is not None
    ended = dataclasses.replace(candidate, creation_time=candidate.creation_time - 1)
    guard.Guard(home, lambda: LOW_RAM, lambda: [ended]).check()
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
    guard.Guard(home, lambda: LOW_RAM, lambda: [candidate]).check()
    assert process.poll() is None
    assert '"dry_run"' in (home / "guard.jsonl").read_text(encoding="utf-8")


def test_warning_is_logged_once_when_memory_stays_low(home: Path) -> None:
    checker = guard.Guard(home, lambda: LOW_RAM, list)
    checker.check()
    checker.check()
    lines = (home / "guard.jsonl").read_text(encoding="utf-8").splitlines()
    events = [json.loads(line)["event"] for line in lines]
    assert events == ["warn", "no_candidate"]


def test_kill_is_found_when_log_was_replaced(home: Path) -> None:
    log = home / "guard.jsonl"
    entry = {"event": "kill", "job": "j", "process_id": 1, "commit_mb": 2}
    log.write_text(f"broken\n{json.dumps(entry)}\n", encoding="utf-8")
    assert guard.find_kill(log, 10_000, "j") == guard.Kill(1, 2)


def test_kill_is_ignored_when_it_is_older_than_the_job(home: Path) -> None:
    log = home / "guard.jsonl"
    entry = {"event": "kill", "job": "j", "process_id": 1, "commit_mb": 2}
    log.write_text(f"{json.dumps(entry)}\n", encoding="utf-8")
    assert guard.find_kill(log, log.stat().st_size, "j") is None


def test_memory_is_shown_when_guard_checks_once(
    monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]
) -> None:
    monkeypatch.setattr("sys.argv", ["wingate-guard", "--once"])
    guard.main()
    assert "free commit" in capsys.readouterr().out


def test_second_guard_ends_when_one_is_running(
    home: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr("sys.argv", ["wingate-guard"])
    with (home / "guard.lock").open("ab") as lock:
        assert win32.lock_bytes(lock, 0)
        guard.main()
