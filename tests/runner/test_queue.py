import os
import subprocess
from pathlib import Path

import pytest

from tests.helpers import (
    build_command_that_waits,
    build_python_command,
    is_running,
    run_wingate,
    start_wingate,
    wait_until,
)

from .helpers import wait_for_line


@pytest.mark.usefixtures("_use_one_slot")
def test_jobs_run_in_arrival_order_when_there_is_one_slot(tmp_path: Path) -> None:
    started, order = tmp_path / "started", tmp_path / "order"
    blocker = start_wingate(*build_command_that_waits(started))
    wait_until(started.exists)
    waiting = []
    for number in range(1, 4):
        code = f"open({str(order)!r}, 'a').write('{number}')"
        waiting.append(start_wingate(*build_python_command(code)))
        wait_for_line(number)
    blocker.kill()
    for process in (blocker, *waiting):
        process.communicate(timeout=60)
    assert order.read_text() == "123"


@pytest.mark.usefixtures("_use_one_slot")
def test_line_moves_on_when_waiter_is_force_stopped(tmp_path: Path) -> None:
    started = tmp_path / "started"
    blocker = start_wingate(*build_command_that_waits(started))
    wait_until(started.exists)
    dead = start_wingate(*build_python_command(""))
    wait_for_line(1)
    last = start_wingate(*build_python_command("print('ran')"))
    wait_for_line(2)
    dead.kill()
    dead.communicate(timeout=60)
    blocker.kill()
    blocker.communicate(timeout=60)
    assert last.communicate(timeout=60)[0].strip() == b"ran"


@pytest.mark.usefixtures("_use_one_slot")
def test_children_stop_and_slot_is_free_when_wingate_is_force_stopped(
    tmp_path: Path,
) -> None:
    started = tmp_path / "started"
    process = start_wingate(*build_command_that_waits(started))
    wait_until(lambda: started.exists() and started.read_text())
    child = int(started.read_text())
    assert "[0] busy" in run_wingate("status").stdout
    process.kill()
    process.communicate(timeout=60)
    wait_until(lambda: not is_running(child))
    assert "[0] free" in run_wingate("status").stdout


@pytest.mark.usefixtures("_use_one_slot")
def test_inner_wingate_runs_at_once_when_inside_another() -> None:
    code = (
        "import subprocess, sys; sys.exit(subprocess.call("
        "[sys.executable, '-m', 'wingate.runner.cli', sys.executable, '-c', 'exit(7)']))"
    )
    assert run_wingate(*build_python_command(code)).returncode == 7


@pytest.mark.usefixtures("_require_impossible_memory")
def test_job_starts_when_memory_is_low_and_nothing_runs() -> None:
    assert run_wingate(*build_python_command("exit(7)")).returncode == 7


@pytest.mark.usefixtures("_require_impossible_memory")
def test_second_job_waits_when_commit_is_low(tmp_path: Path) -> None:
    started = tmp_path / "started"
    first = start_wingate(*build_command_that_waits(started))
    wait_until(started.exists)
    second = start_wingate(*build_python_command(""))
    wait_for_line(1)
    first.kill()
    first.communicate(timeout=60)
    assert b"memory is low" in second.communicate(timeout=60)[1]


def test_command_runs_when_queue_cannot_be_used(
    home: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    blocked = home / "file"
    blocked.touch()
    monkeypatch.setenv("WINGATE_HOME", str(blocked))
    result = run_wingate(*build_python_command("exit(7)"))
    assert result.returncode == 7
    assert "running without waiting" in result.stderr


def test_queue_works_when_its_folder_is_read_only(home: Path) -> None:
    run_wingate(*build_python_command(""))
    user = os.environ["USERNAME"]
    subprocess.run(["icacls", home, "/deny", f"{user}:(OI)(CI)(WD,AD)"], check=True)
    result = run_wingate(*build_python_command("exit(7)"))
    subprocess.run(["icacls", home, "/remove:d", user, "/t"], check=True)
    assert result.returncode == 7
    assert "running without waiting" not in result.stderr
