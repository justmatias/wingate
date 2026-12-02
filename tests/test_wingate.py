import json
import os
import subprocess
from collections.abc import Callable
from pathlib import Path

import pytest

from wingate import guard, win32
from wingate.shells import encode_command

from .helpers import (
    JEST,
    build_command_that_waits,
    build_python_command,
    copy_fake_node,
    find_candidate,
    is_running,
    run_wingate,
    start_wingate,
    wait_for_line,
    wait_until,
)


def test_output_and_exit_code_are_kept_when_command_fails() -> None:
    code = "import sys; print(sys.stdin.read()); sys.exit(7)"
    result = subprocess.run(
        [*build_python_command("from wingate.cli import main; main()")]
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


def test_leftover_children_stop_when_command_ends(tmp_path: Path) -> None:
    started = tmp_path / "started"
    waiting = build_command_that_waits(started)
    code = (
        f"import subprocess, pathlib; subprocess.Popen({waiting!r});"
        f"\nwhile not pathlib.Path({str(started)!r}).exists(): pass"
    )
    assert run_wingate(*build_python_command(code)).returncode == 0
    wait_until(lambda: not is_running(int(started.read_text())))


@pytest.mark.usefixtures("_use_one_slot")
def test_inner_wingate_runs_at_once_when_inside_another() -> None:
    code = (
        "import subprocess, sys; sys.exit(subprocess.call("
        "[sys.executable, '-m', 'wingate.cli', sys.executable, '-c', 'exit(7)']))"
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


def test_decoded_command_is_logged_when_encoded(home: Path) -> None:
    run_wingate("--shell", "bash", "--encoded", encode_command("echo /c/é"))
    log = (home / "log.jsonl").read_text(encoding="utf-8").splitlines()
    assert json.loads(log[0])["command"] == "echo /c/é"


def test_text_survives_when_bash_runs_it() -> None:
    command = (
        """printf '%s|' /c/x "a  'b'" é '%PATH%' 'x&y^z' '$HOME' 'x\\\\.y\\'; exit 7"""
    )
    result = run_wingate("--shell", "bash", "--encoded", encode_command(command))
    assert result.stdout == "/c/x|a  'b'|é|%PATH%|x&y^z|$HOME|x\\\\.y\\|"
    assert result.returncode == 7


def test_text_survives_when_powershell_runs_it() -> None:
    command = (
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8\n"
        "Write-Output '/c/x' \"a  'b'\" 'é' '%PATH%' 'x&y^z' 'say \"hi\"'\n"
        "cmd /c exit 7 # done"
    )
    result = run_wingate("--shell", "powershell", "--encoded", encode_command(command))
    lines = result.stdout.removeprefix("\ufeff").splitlines()
    assert lines == ["/c/x", "a  'b'", "é", "%PATH%", "x&y^z", 'say "hi"']
    assert result.returncode == 7


def test_exit_code_is_1_when_powershell_command_fails_by_itself() -> None:
    encoded = encode_command("Get-Item no-such-item")
    assert run_wingate("--shell", "powershell", "--encoded", encoded).returncode == 1


def test_same_shell_is_used_when_shell_is_automatic() -> None:
    encoded = encode_command("$PSVersionTable.PSEdition; cmd /c exit 7")
    python = build_python_command("")[0]
    line = f"& '{python}' -m wingate.cli --shell auto --encoded {encoded}"
    result = run_wingate(
        f"{line}; exit $LASTEXITCODE",
        program=("powershell", "-NoProfile", "-Command"),
    )
    assert (result.returncode, result.stdout.strip()) == (7, "Desktop")


def test_arguments_survive_when_program_is_a_batch_file(
    print_arguments_batch_file: Path,
) -> None:
    arguments = ["a b", "x&y", "x^y", "a b\\", "C:\\d\\", "!PATH!", "(x)", "é", ""]
    result = run_wingate(str(print_arguments_batch_file), *arguments)
    assert json.loads(result.stdout) == arguments
    assert result.returncode == 7


def test_argument_is_refused_when_batch_file_would_change_it(
    print_arguments_batch_file: Path, unsafe_argument: str
) -> None:
    result = run_wingate(str(print_arguments_batch_file), unsafe_argument)
    assert (result.returncode, result.stdout) == (2, "")


def test_batch_file_is_found_when_extension_is_left_out(
    print_arguments_batch_file: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    folder = print_arguments_batch_file.parent
    monkeypatch.setenv("PATH", f"{folder};{os.environ['PATH']}")
    assert run_wingate("print arguments", "x").stdout.strip() == '["x"]'


def test_exit_code_is_75_when_guard_stops_the_command(
    home: Path, tmp_path: Path
) -> None:
    process = start_wingate(str(copy_fake_node(tmp_path)), "/d", "/c", "pause", JEST)
    assert process.stdout is not None
    assert process.stdout.read(1)
    candidates: list[guard.Candidate] = []

    def find_own_candidate() -> bool:
        candidates.extend(
            candidate
            for candidate in guard.list_candidates()
            if str(tmp_path).lower() in candidate.command_line.lower()
        )
        return bool(candidates)

    wait_until(find_own_candidate)
    memory = win32.Memory(free_percent=5, free_commit_mb=100)
    log = home / "guard.jsonl"
    assert guard.stop_candidate(candidates[0], memory, log, dry_run=False)
    _, errors = process.communicate(timeout=60)
    assert process.returncode == guard.CUT_SHORT_EXIT_CODE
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
        "job": guard.name_job(process.pid),
        "process_id": 1,
        "commit_mb": 2,
    }
    # The venv's python.exe starts the real one, so name every possible job.
    jobs = [guard.name_job(item.process_id) for item in win32.list_processes()]
    lines = [json.dumps({**entry, "job": job}) for job in jobs]
    (home / "guard.jsonl").write_text("\n".join(lines), encoding="utf-8")
    _, errors = process.communicate(b"\n", timeout=60)
    assert process.returncode == 0
    assert b"output may be missing" in errors


def test_process_outside_the_queue_has_no_job_when_stopped(
    home: Path,
    tmp_path: Path,
    fake_test: Callable[[Path], subprocess.Popen[bytes]],
) -> None:
    process = fake_test(tmp_path)
    candidate = find_candidate(process.pid)
    assert candidate is not None
    memory = win32.Memory(free_percent=5, free_commit_mb=100)
    guard.stop_candidate(candidate, memory, home / "guard.jsonl", dry_run=False)
    entry = json.loads((home / "guard.jsonl").read_text(encoding="utf-8"))
    assert (entry["event"], entry["job"]) == ("kill", None)
