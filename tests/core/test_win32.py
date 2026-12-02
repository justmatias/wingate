import os
import subprocess
import sys
from pathlib import Path

import pytest

from tests.helpers import JOB_NAME, build_python_command, wait_until
from wingate.core import win32


def test_lock_is_refused_when_another_handle_holds_the_byte(lock_file: Path) -> None:
    with lock_file.open("rb") as first, lock_file.open("rb") as second:
        assert win32.lock_bytes(first, 2**40)
        assert not win32.lock_bytes(second, 2**40)


def test_lock_is_free_when_its_holder_is_force_stopped(lock_file: Path) -> None:
    code = (
        "import sys; from wingate.core import win32; file = open(sys.argv[1], 'rb');"
        "print(win32.lock_bytes(file, 5), flush=True); sys.stdin.read()"
    )
    with (
        subprocess.Popen(
            [*build_python_command(code), str(lock_file)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
        ) as holder,
        lock_file.open("rb") as file,
    ):
        assert holder.stdout is not None
        assert holder.stdout.readline().strip() == b"True"
        assert not win32.lock_bytes(file, 5)
        holder.kill()
        wait_until(lambda: win32.lock_bytes(file, 5))


def test_memory_is_in_range_when_read() -> None:
    memory = win32.read_memory()
    assert 0 <= memory.free_percent <= 100
    assert memory.free_commit_mb >= 0


def test_process_is_in_job_when_started_in_it(
    sleeper: subprocess.Popen[bytes],
) -> None:
    with sleeper, win32.open_process(sleeper.pid) as process:
        assert process.is_in_job(JOB_NAME)
        sleeper.kill()


def test_process_is_not_in_job_when_job_does_not_exist() -> None:
    with win32.open_process(os.getpid()) as process:
        assert not process.is_in_job("wingate-test-missing")


def test_process_ends_with_code_when_job_stops_it(
    job: win32.Job, sleeper: subprocess.Popen[bytes]
) -> None:
    with sleeper:
        job.stop_processes(9)
        assert sleeper.wait(timeout=20) == 9


def test_process_ends_when_job_closes(
    job: win32.Job, sleeper: subprocess.Popen[bytes]
) -> None:
    with sleeper:
        job.close()
        sleeper.wait(timeout=20)


def test_command_never_runs_when_it_cannot_join_the_job(
    job: win32.Job, tmp_path: Path
) -> None:
    marker = tmp_path / "ran"
    command = build_python_command(f"open({str(marker)!r}, 'w')")
    job.close()
    with pytest.raises(OSError, match="handle"):
        win32.start_in_job(command, job, os.environ)
    assert not marker.exists()


def test_process_details_are_read_when_it_belongs_to_the_user() -> None:
    with win32.open_process(os.getpid()) as process:
        assert process.has_current_user()
        assert process.read_commit_mb() > 0
        assert "python" in process.read_command_line().lower()
        assert process.read_path().name.lower() == Path(sys.executable).name.lower()


def test_opening_fails_when_process_does_not_exist() -> None:
    with pytest.raises(OSError, match="parameter"), win32.open_process(0x7FFF_FFFC):
        pass
