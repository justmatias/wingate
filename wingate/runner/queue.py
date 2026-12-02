# Based on bin/heavy in https://github.com/LautaroAcosta/heavy-gate
# Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

import contextlib
import json
import os
import sys
import time
from collections.abc import Callable, Generator
from dataclasses import dataclass
from pathlib import Path
from typing import IO

from wingate.core import win32
from wingate.core.state import Settings, append_log, read_json, read_settings

# Slots are locked far past their text, so `wingate status` can still read it.
_SLOT_LOCK_OFFSET = 2**40
_NOTE_INTERVAL_S = 30


class QueueUnavailableError(Exception):
    """The queue's files cannot be opened."""


@dataclass(frozen=True)
class HeldSlot:
    index: int
    waited_s: float


@dataclass(frozen=True)
class JobDescription:
    command: str
    folder: str
    since: float

    @classmethod
    def read(cls, path: Path) -> "JobDescription":
        data = read_json(path)
        since = data.get("since")
        return cls(
            command=str(data.get("command", "?")),
            folder=str(data.get("folder", "?")),
            since=since if isinstance(since, (int, float)) else time.time(),
        )

    def format(self) -> str:
        age_s = int(time.time() - self.since)
        return f"{age_s:>6}s  {self.folder}  $ {self.command[:120]}"


class Queue:
    """Each waiting command locks one byte of the `line` file.

    The byte's position is the arrival time, so a command is first when no byte
    before its own is locked. A lock needs no write access and vanishes when its
    process dies: a sandboxed command can wait, and a dead one cannot block.
    """

    def __init__(self, home: Path) -> None:
        self._home = home
        self._slots = home / "slots"
        self._waiting = home / "waiting"
        self._line = home / "line"
        # A sandbox may forbid this. The files usually exist already.
        with contextlib.suppress(OSError):
            self._slots.mkdir(parents=True, exist_ok=True)
            self._waiting.mkdir(exist_ok=True)
            self._line.touch(exist_ok=True)
            for index in range(read_settings(home).slots):
                self._find_slot(index).touch(exist_ok=True)

    def _find_slot(self, index: int) -> Path:
        return self._slots / f"slot{index}"

    @contextlib.contextmanager
    def hold_slot(
        self,
        command: str,
        read_memory: Callable[[], win32.Memory] = win32.read_memory,
    ) -> Generator[HeldSlot, None, None]:
        """Wait in line, then hold a slot until the block ends."""
        started = time.monotonic()
        index, file = self._wait_for_slot(command, read_memory)
        with file:
            slot = self._find_slot(index)
            _write_description(slot, command)
            try:
                yield HeldSlot(index, time.monotonic() - started)
            finally:
                with contextlib.suppress(OSError):
                    slot.write_bytes(b"")

    def _wait_for_slot(
        self, command: str, read_memory: Callable[[], win32.Memory]
    ) -> tuple[int, IO[bytes]]:
        notes = _WaitNotes(self._home, command)
        with self._stand_in_line(command) as is_first:
            while True:
                settings = read_settings(self._home)
                memory = read_memory()
                # Ask this first: only the first in line can start after the count.
                first = is_first()
                taken = sum(
                    self._is_slot_taken(index) for index in range(settings.slots)
                )
                # With nothing running, waiting for memory could last forever.
                has_memory = taken == 0 or _has_enough_memory(memory, settings)
                if first and has_memory:
                    slot = self._lock_free_slot(settings.slots)
                    if slot is not None:
                        return slot
                reason = "other commands are first" if has_memory else "memory is low"
                notes.report(f"{reason}; {taken} of {settings.slots} slots busy")
                time.sleep(settings.poll_s)

    @contextlib.contextmanager
    def _stand_in_line(self, command: str) -> Generator[Callable[[], bool], None, None]:
        with _open_for_locking(self._line) as line:
            ticket = time.time_ns() // 1000
            while not win32.lock_bytes(line, ticket):
                ticket = time.time_ns() // 1000

            def is_first() -> bool:
                with _open_for_locking(self._line) as probe:
                    return win32.lock_bytes(probe, 0, ticket)

            description = self._waiting / f"{ticket}.json"
            _write_description(description, command)
            try:
                yield is_first
            finally:
                with contextlib.suppress(OSError):
                    description.unlink(missing_ok=True)

    def _is_slot_taken(self, index: int) -> bool:
        try:
            with _open_for_locking(self._find_slot(index)) as file:
                return not win32.lock_bytes(file, _SLOT_LOCK_OFFSET)
        except QueueUnavailableError:
            return False

    def _lock_free_slot(self, slots: int) -> tuple[int, IO[bytes]] | None:
        missing = 0
        for index in range(slots):
            try:
                file = _open_for_locking(self._find_slot(index))
            except QueueUnavailableError:
                missing += 1
                continue
            if win32.lock_bytes(file, _SLOT_LOCK_OFFSET):
                return index, file
            file.close()
        if missing == slots:
            raise QueueUnavailableError(f"cannot open any slot in {self._slots}")
        return None

    def describe(self) -> str:
        """Say which slots are busy, who is waiting and how much memory is free."""
        settings = read_settings(self._home)
        memory = win32.read_memory()
        lines = [
            f"free RAM: {memory.free_percent}% (needs {settings.min_free}%)",
            f"free commit: {memory.free_commit_mb} MB (needs {settings.min_commit_mb})",
            f"slots: {settings.slots}",
        ]
        existing = len(list(self._slots.glob("slot*")))
        for index in range(max(settings.slots, existing)):
            if self._is_slot_taken(index):
                job = JobDescription.read(self._find_slot(index))
                lines.append(f"  [{index}] busy {job.format()}")
            elif index < settings.slots:
                lines.append(f"  [{index}] free")
        waiting = self._list_waiting()
        lines.append(f"waiting: {len(waiting)}")
        lines.extend(f"  {job.format()}" for job in waiting)
        return "\n".join(lines)

    def _list_waiting(self) -> list[JobDescription]:
        waiting = []
        for path in sorted(self._waiting.glob("*.json")):
            with _open_for_locking(self._line) as probe:
                has_left = win32.lock_bytes(probe, int(path.stem))
            if has_left:
                with contextlib.suppress(OSError):
                    path.unlink(missing_ok=True)
            else:
                waiting.append(JobDescription.read(path))
        return waiting


class _WaitNotes:
    """Tells the agent why its command has not started yet."""

    def __init__(self, home: Path, command: str) -> None:
        self._home = home
        self._command = command
        self._started = time.monotonic()
        self._next_note_s = 0.0

    def report(self, reason: str) -> None:
        waited_s = time.monotonic() - self._started
        if waited_s < self._next_note_s:
            return
        if self._next_note_s == 0:
            log = self._home / "log.jsonl"
            append_log(log, "queued", command=self._command, folder=os.getcwd())
        self._next_note_s = waited_s + _NOTE_INTERVAL_S
        tell(
            f"waiting ({reason}), {int(waited_s)}s so far. "
            "Do not cancel or retry. See: wingate status"
        )


def tell(message: str) -> None:
    sys.stderr.write(f"[wingate] {message}\n")
    sys.stderr.flush()


def _has_enough_memory(memory: win32.Memory, settings: Settings) -> bool:
    return (
        memory.free_percent >= settings.min_free
        and memory.free_commit_mb >= settings.min_commit_mb
    )


def _open_for_locking(path: Path) -> IO[bytes]:
    try:
        return path.open("rb")
    except OSError as error:
        raise QueueUnavailableError(str(error)) from error


def _write_description(path: Path, command: str) -> None:
    description = {"command": command, "folder": os.getcwd(), "since": time.time()}
    with contextlib.suppress(OSError):
        path.write_text(json.dumps(description), encoding="utf-8", newline="\n")
