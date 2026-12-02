# Based on bin/heavy-guard in https://github.com/LautaroAcosta/heavy-gate
# Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

import time
from collections.abc import Callable
from pathlib import Path

from wingate.core import win32
from wingate.core.state import Settings, append_log, read_settings

from .processes import Candidate, list_candidates, stop_candidate

_RECOVERY_S = 5
_WARN_INTERVAL_S = 300
_NO_CANDIDATE_INTERVAL_S = 60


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
