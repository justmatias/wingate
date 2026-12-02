import json
from pathlib import Path

from wingate.core.kills import Kill, find_kill


def test_kill_is_found_when_log_was_replaced(home: Path) -> None:
    log = home / "guard.jsonl"
    entry = {"event": "kill", "job": "j", "process_id": 1, "commit_mb": 2}
    log.write_text(f"broken\n{json.dumps(entry)}\n", encoding="utf-8")
    assert find_kill(log, 10_000, "j") == Kill(1, 2)


def test_kill_is_ignored_when_it_is_older_than_the_job(home: Path) -> None:
    log = home / "guard.jsonl"
    entry = {"event": "kill", "job": "j", "process_id": 1, "commit_mb": 2}
    log.write_text(f"{json.dumps(entry)}\n", encoding="utf-8")
    assert find_kill(log, log.stat().st_size, "j") is None
