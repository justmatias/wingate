# Based on bin/heavy in https://github.com/LautaroAcosta/heavy-gate
# Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

import ctypes
import os
import subprocess
import sys
import time
from pathlib import Path

from wingate.core import win32
from wingate.core.encoding import CommandError, decode_command
from wingate.core.kills import CUT_SHORT_EXIT_CODE, find_kill, name_job
from wingate.core.state import append_log, find_home

from .commands import StartableCommand, prepare_program, prepare_shell_command
from .queue import Queue, QueueUnavailableError, tell

_USAGE = """\
Makes a heavy command wait its turn, then runs it.

wingate <command> [args...]   wait for a free slot, then run the command
wingate status                show the slots, the line and the free memory
"""
_CANCELLED_EXIT_CODE = 130
_CANNOT_START_EXIT_CODE = 126
_STOPPED_EXIT_CODE = 1
_CLEANUP_LIMIT_S = 5


def main() -> None:
    sys.exit(ctypes.c_int32(_run(sys.argv[1:])).value)


def _run(arguments: list[str]) -> int:
    if arguments[:1] == ["--"]:
        arguments = arguments[1:]
    if not arguments or arguments[0] in {"-h", "--help"}:
        sys.stdout.write(_USAGE)
        return 0
    home = find_home()
    if arguments == ["status"]:
        sys.stdout.reconfigure(errors="replace")  # type: ignore[union-attr]
        sys.stdout.write(Queue(home).describe() + "\n")
        return 0
    try:
        return _run_command(home, _prepare(arguments))
    except CommandError as error:
        tell(str(error))
        return error.exit_code
    except KeyboardInterrupt:
        return _CANCELLED_EXIT_CODE
    except OSError as error:
        tell(f"cannot start the command: {error}")
        return _CANNOT_START_EXIT_CODE


def _prepare(arguments: list[str]) -> StartableCommand:
    match arguments:
        case ["--shell", shell_name, "--encoded", encoded]:
            return prepare_shell_command(shell_name, decode_command(encoded))
        case [option, *_] if option.startswith("-"):
            raise CommandError(f"unknown option: {option}", 2)
    return prepare_program(arguments)


def _run_command(home: Path, command: StartableCommand) -> int:
    if os.environ.get("WINGATE_HELD") == "1":
        return subprocess.call(command.command_line, executable=command.executable)
    try:
        with Queue(home).hold_slot(command.label) as slot:
            if slot.waited_s >= 1:
                tell(f"starting after {int(slot.waited_s)}s in line")
            return _run_job(home, command, slot=slot.index, waited_s=slot.waited_s)
    except QueueUnavailableError as error:
        tell(f"running without waiting, because the queue cannot be used: {error}")
        return _run_job(home, command, slot=None, waited_s=0)


def _run_job(
    home: Path, command: StartableCommand, *, slot: int | None, waited_s: float
) -> int:
    log, guard_log = home / "log.jsonl", home / "guard.jsonl"
    guard_log_size = guard_log.stat().st_size if guard_log.exists() else 0
    started = time.monotonic()
    append_log(
        log,
        "start",
        command=command.label,
        folder=os.getcwd(),
        slot=slot,
        waited_s=round(waited_s, 1),
    )
    job = win32.Job(name_job(os.getpid()))
    try:
        exit_code = _wait_for_job(command, job)
    finally:
        _stop_leftovers(job)
        job.close()
    append_log(
        log,
        "end",
        command=command.label,
        slot=slot,
        exit_code=exit_code,
        duration_s=round(time.monotonic() - started, 1),
    )
    return _apply_guard_decision(guard_log, guard_log_size, exit_code)


def _wait_for_job(command: StartableCommand, job: win32.Job) -> int:
    process = win32.start_in_job(
        command.command_line,
        job,
        environment={**os.environ, "WINGATE_HELD": "1"},
        executable=command.executable,
    )
    with process:
        while True:
            try:
                # A wait without a limit would ignore Ctrl+C.
                return process.wait(timeout=0.2)
            except subprocess.TimeoutExpired:
                continue
            except KeyboardInterrupt:
                job.stop_processes(_CANCELLED_EXIT_CODE)
                raise


def _stop_leftovers(job: win32.Job) -> None:
    job.stop_processes(_STOPPED_EXIT_CODE)
    deadline = time.monotonic() + _CLEANUP_LIMIT_S
    while job.count_processes() and time.monotonic() < deadline:
        time.sleep(0.01)


def _apply_guard_decision(guard_log: Path, offset: int, exit_code: int) -> int:
    kill = find_kill(guard_log, offset, name_job(os.getpid()))
    if kill is None:
        return exit_code
    note = (
        f"wingate-guard killed process {kill.process_id} ({kill.commit_mb} MB) in "
        "this command, because the PC was almost out of memory."
    )
    if exit_code == 0:
        tell(
            f"{note} The command still returned 0, but some output may be missing: "
            "check that it is complete."
        )
        return 0
    tell(
        f"{note} This is not a test failure. Retry later, before changing any code "
        "or tests (see: wingate status). Using fewer workers also helps. If it fails "
        "again without this message, the failure is real. "
        f"Exit code {CUT_SHORT_EXIT_CODE} (the command returned {exit_code})."
    )
    return CUT_SHORT_EXIT_CODE


if __name__ == "__main__":
    main()
