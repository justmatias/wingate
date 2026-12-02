# Based on bin/heavy-guard in https://github.com/LautaroAcosta/heavy-gate
# Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

import sys
import time
from pathlib import Path

from wingate.core import win32
from wingate.core.state import find_home

from .processes import list_candidates
from .watch import Guard

_USAGE = """\
Stops the biggest test or build process when memory is almost gone.

wingate-guard [--home <folder>]   keep checking
wingate-guard --once              show the free memory and what would be stopped first
"""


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
