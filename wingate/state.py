import json
import os
import time
from dataclasses import dataclass, fields
from pathlib import Path


@dataclass(frozen=True)
class Settings:  # pylint: disable=too-many-instance-attributes
    slots: int = 2
    min_free: int = 20
    min_commit_mb: int = 1500
    warn_below: int = 18
    kill_below: int = 10
    kill_commit_mb: int = 512
    poll_s: float = 1
    guard_poll_s: float = 2
    guard_dry_run: bool = False


def find_home() -> Path:
    return Path(os.environ.get("WINGATE_HOME") or Path.home() / ".wingate")


def read_json(path: Path) -> dict[str, object]:
    """Read a JSON object. A missing or broken file reads as an empty one."""
    try:
        data = json.loads(path.read_text(encoding="utf-8-sig"))
    except (OSError, ValueError):
        return {}
    return data if isinstance(data, dict) else {}


def read_settings(home: Path) -> Settings:
    """Read the settings. A value that makes no sense falls back to its default."""
    data = read_json(home / "config.json")
    valid = {
        field.name: data[field.name]
        for field in fields(Settings)
        if field.name in data and _is_valid(field.name, data[field.name], field.default)
    }
    return Settings(**valid)  # type: ignore[arg-type]


def _is_valid(name: str, value: object, default: object) -> bool:
    if isinstance(default, bool) or isinstance(value, bool):
        return isinstance(default, bool) and isinstance(value, bool)
    if name.endswith("poll_s"):
        return isinstance(value, (int, float)) and 0 < value <= 3600
    lowest = 1 if name == "slots" else 0
    return isinstance(value, int) and value >= lowest


def append_log(path: Path, event: str, **details: object) -> None:
    """Add one line to a log. A sandbox may forbid that, which is not an error."""
    entry = {
        "ts": time.strftime("%Y-%m-%dT%H:%M:%S"),
        "event": event,
        "pid": os.getpid(),
        **details,
    }
    try:
        with path.open("a", encoding="utf-8", newline="\n") as file:
            file.write(json.dumps(entry) + "\n")
    except OSError:
        pass
