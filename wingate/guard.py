# Based on bin/heavy-guard in https://github.com/LautaroAcosta/heavy-gate
# Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

import json
import re
import sys
import time
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path

from . import win32
from .state import Settings, append_log, find_home, read_settings

_USAGE = """\
Stops the biggest test or build process when memory is almost gone.

wingate-guard [--home <folder>]   keep checking
wingate-guard --once              show the free memory and what would be stopped first
"""
# EX_TEMPFAIL in Unix: try again later.
CUT_SHORT_EXIT_CODE = 75

_RECOVERY_S = 5
_WARN_INTERVAL_S = 300
_NO_CANDIDATE_INTERVAL_S = 60

# Only programs that run tests and builds. This alone protects browsers, editors,
# Docker, agents and `wingate`, except for parts of them that run on Node.
_RUNTIMES = {"node.exe", "bun.exe", "deno.exe"}
_TOOLS = (
    r"(jest|jest-cli|jest-worker|vitest|typescript|tsc|eslint|mocha|stryker"
    r"|@stryker-mutator|lerna|nx)"
)
_STOPPABLE = re.compile(
    rf"[\\/]node_modules[\\/](\.bin[\\/])?{_TOOLS}([\\/.\s\"]|$)"
    r"|\b(jest|vitest|tsc)(\.js)?\"?(\s|$)",
    re.IGNORECASE,
)
_PROTECTED = re.compile(
    r"tsserver|typingsInstaller|eslintServer|language-?server|mcp-server"
    r"|@anthropic-ai[\\/]|@openai[\\/]codex"
    r"|[\\/]\.vscode[\\/]|Microsoft VS Code|[\\/]\.cursor[\\/]|JetBrains",
    re.IGNORECASE,
)


@dataclass(frozen=True)
class Candidate:
    process_id: int
    creation_time: int
    commit_mb: int
    command_line: str


@dataclass(frozen=True)
class Kill:
    process_id: int
    commit_mb: int


def name_job(wingate_process_id: int) -> str:
    return f"wingate-job-{wingate_process_id}"


def is_stoppable(program: str, command_line: str) -> bool:
    return (
        program.lower() in _RUNTIMES
        and _STOPPABLE.search(command_line) is not None
        and _PROTECTED.search(command_line) is None
    )


def list_candidates() -> list[Candidate]:
    """This user's test and build processes, biggest first."""
    candidates = []
    for entry in win32.list_processes():
        if entry.name.lower() not in _RUNTIMES:
            continue
        try:
            with win32.open_process(entry.process_id) as process:
                command_line = process.read_command_line()
                if not is_stoppable(entry.name, command_line):
                    continue
                if not process.has_current_user():
                    continue
                candidates.append(
                    Candidate(
                        process_id=entry.process_id,
                        creation_time=process.read_creation_time(),
                        commit_mb=process.read_commit_mb(),
                        command_line=command_line,
                    )
                )
        except OSError:
            continue  # It ended, or belongs to another user.
    return sorted(candidates, key=lambda candidate: candidate.commit_mb, reverse=True)


def stop_candidate(
    candidate: Candidate, memory: win32.Memory, log: Path, *, dry_run: bool
) -> bool:
    """Stop the candidate, unless Windows gave its ID to another process."""
    try:
        with win32.open_process(candidate.process_id, for_stopping=True) as process:
            if process.read_creation_time() != candidate.creation_time:
                return False
            append_log(
                log,
                "dry_run" if dry_run else "kill",
                process_id=candidate.process_id,
                job=_find_job(process),
                commit_mb=candidate.commit_mb,
                command=candidate.command_line[:300],
                free_percent=memory.free_percent,
                free_commit_mb=memory.free_commit_mb,
            )
            if not dry_run:
                process.stop(CUT_SHORT_EXIT_CODE)
    except OSError as error:
        append_log(
            log, "kill_failed", process_id=candidate.process_id, error=str(error)
        )
        return False
    return True


def _find_job(process: win32.OpenedProcess) -> str | None:
    # A job is named after its `wingate` process, so try every running process.
    for entry in win32.list_processes():
        job = name_job(entry.process_id)
        if process.is_in_job(job):
            return job
    return None


def find_kill(log: Path, offset: int, job: str) -> Kill | None:
    """Find the first kill in `job` logged after `offset`."""
    try:
        data = log.read_bytes()
    except OSError:
        return None
    # A log that shrank was replaced, so all of it is new.
    new_data = data[offset:] if len(data) >= offset else data
    for line in new_data.splitlines():
        try:
            entry = json.loads(line)
        except ValueError:
            continue
        if entry.get("event") == "kill" and entry.get("job") == job:
            return Kill(entry["process_id"], entry["commit_mb"])
    return None


def is_memory_critical(memory: win32.Memory, settings: Settings) -> bool:
    return (
        memory.free_percent < settings.kill_below
        or memory.free_commit_mb < settings.kill_commit_mb
    )


class Guard:
    def __init__(
        self,
        home: Path,
        read_memory: Callable[[], win32.Memory] = win32.read_memory,
        find_candidates: Callable[[], list[Candidate]] = list_candidates,
    ) -> None:
        self._home = home
        self._log = home / "guard.jsonl"
        self._read_memory = read_memory
        self._find_candidates = find_candidates
        self._next_log_s: dict[str, float] = {}

    def check(self) -> float:
        """Act if memory is too low. Return how long to wait before the next check."""
        settings = read_settings(self._home)
        memory = self._read_memory()
        if memory.free_percent < settings.warn_below:
            self._log_sometimes("warn", _WARN_INTERVAL_S, memory)
        if not is_memory_critical(memory, settings):
            return settings.guard_poll_s
        for candidate in self._find_candidates():
            if stop_candidate(
                candidate, memory, self._log, dry_run=settings.guard_dry_run
            ):
                return _RECOVERY_S
        self._log_sometimes("no_candidate", _NO_CANDIDATE_INTERVAL_S, memory)
        return settings.guard_poll_s

    def _log_sometimes(
        self, event: str, interval_s: float, memory: win32.Memory
    ) -> None:
        now = time.monotonic()
        if now < self._next_log_s.get(event, 0):
            return
        self._next_log_s[event] = now + interval_s
        append_log(
            self._log,
            event,
            free_percent=memory.free_percent,
            free_commit_mb=memory.free_commit_mb,
        )


def _describe() -> str:
    memory = win32.read_memory()
    lines = [
        f"free RAM: {memory.free_percent}%",
        f"free commit: {memory.free_commit_mb} MB",
        "would stop first:",
    ]
    lines.extend(
        f"  {candidate.process_id}  {candidate.commit_mb} MB  "
        f"{candidate.command_line[:100]}"
        for candidate in list_candidates()[:5]
    )
    return "\n".join(lines)


def main() -> None:
    match sys.argv[1:]:
        case []:
            _keep_checking(find_home())
        case ["--home", folder]:
            _keep_checking(Path(folder))
        case ["--once"]:
            sys.stdout.reconfigure(errors="replace")  # type: ignore[union-attr]
            sys.stdout.write(_describe() + "\n")
        case _:
            sys.stdout.write(_USAGE)


def _keep_checking(home: Path) -> None:
    home.mkdir(parents=True, exist_ok=True)
    with (home / "guard.lock").open("ab") as lock:
        if not win32.lock_bytes(lock, 0):
            return  # Another guard is already running.
        guard = Guard(home)
        while True:
            time.sleep(guard.check())


if __name__ == "__main__":
    main()
