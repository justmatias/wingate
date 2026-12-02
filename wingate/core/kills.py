# Based on bin/heavy in https://github.com/LautaroAcosta/heavy-gate
# Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

import json
from dataclasses import dataclass
from pathlib import Path

# EX_TEMPFAIL in Unix: try again later.
CUT_SHORT_EXIT_CODE = 75


@dataclass(frozen=True)
class Kill:
    process_id: int
    commit_mb: int


def name_job(wingate_process_id: int) -> str:
    return f"wingate-job-{wingate_process_id}"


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
