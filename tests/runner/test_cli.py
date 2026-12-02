import json
import subprocess
from pathlib import Path

from tests.helpers import (
    JEST,
    build_command_that_waits,
    build_python_command,
    copy_fake_node,
    is_running,
    run_wingate,
    start_wingate,
    wait_until,
)
from wingate.core import win32
from wingate.core.kills import CUT_SHORT_EXIT_CODE, name_job
from wingate.guard.processes import Candidate, list_candidates, stop_candidate


def test_output_and_exit_code_are_kept_when_command_fails() -> None:
    code = "import sys; print(sys.stdin.read()); sys.exit(7)"
    result = subprocess.run(
        [*build_python_command("from wingate.runner.cli import main; main()")]
        + build_python_command(code),
        input="typed",
        capture_output=True,
        text=True,
        check=False,
        timeout=60,
    )
    assert (result.returncode, result.stdout) == (7, "typed\n")


def test_large_exit_code_is_kept_when_command_crashes() -> None:
    code = "import os; os._exit(0xC0000005 - 2**32)"
    assert run_wingate(*build_python_command(code)).returncode == 0xC000_0005


def test_usage_is_shown_when_no_command_is_given() -> None:
    assert "wingate status" in run_wingate().stdout


def test_exit_code_is_127_when_command_is_missing() -> None:
    assert run_wingate("no-such-command").returncode == 127


def test_exit_code_is_2_when_option_is_unknown() -> None:
    assert run_wingate("--wrong").returncode == 2


def test_exit_code_is_2_when_encoded_text_is_broken() -> None:
    assert run_wingate("--shell", "bash", "--encoded", "é").returncode == 2


def test_leftover_children_stop_when_command_ends(tmp_path: Path) -> None:
    started = tmp_path / "started"
    waiting = build_command_that_waits(started)
    code = (
        f"import subprocess, pathlib; subprocess.Popen({waiting!r});"
        f"\nwhile not pathlib.Path({str(started)!r}).exists(): pass"
    )
    assert run_wingate(*build_python_command(code)).returncode == 0
    wait_until(lambda: not is_running(int(started.read_text())))


def test_exit_code_is_75_when_guard_stops_the_command(
    home: Path, tmp_path: Path
) -> None:
    process = start_wingate(str(copy_fake_node(tmp_path)), "/d", "/c", "pause", JEST)
    assert process.stdout is not None
    assert process.stdout.read(1)
    candidates: list[Candidate] = []

    def find_own_candidate() -> bool:
        candidates.extend(
            candidate
            for candidate in list_candidates()
            if str(tmp_path).lower() in candidate.command_line.lower()
        )
        return bool(candidates)

    wait_until(find_own_candidate)
    memory = win32.Memory(free_percent=5, free_commit_mb=100)
    log = home / "guard.jsonl"
    assert stop_candidate(candidates[0], memory, log, dry_run=False)
    _, errors = process.communicate(timeout=60)
    assert process.returncode == CUT_SHORT_EXIT_CODE
    assert b"not a test failure" in errors


def test_exit_code_stays_0_when_command_survives_the_guard(
    home: Path, tmp_path: Path
) -> None:
    started = tmp_path / "started"
    code = f"import os, pathlib; pathlib.Path({str(started)!r}).touch(); input();"
    process = start_wingate(*build_python_command(code))
    wait_until(started.exists)
    entry = {
        "event": "kill",
        "job": name_job(process.pid),
        "process_id": 1,
        "commit_mb": 2,
    }
    # The venv's python.exe starts the real one, so name every possible job.
    jobs = [name_job(item.process_id) for item in win32.list_processes()]
    lines = [json.dumps({**entry, "job": job}) for job in jobs]
    (home / "guard.jsonl").write_text("\n".join(lines), encoding="utf-8")
    _, errors = process.communicate(b"\n", timeout=60)
    assert process.returncode == 0
    assert b"output may be missing" in errors
