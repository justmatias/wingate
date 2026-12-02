from collections.abc import Callable
from pathlib import Path

from wingate.core.state import Settings, append_log, read_settings


def test_settings_are_defaults_when_file_is_missing(home: Path) -> None:
    assert read_settings(home) == Settings()


def test_settings_are_defaults_when_file_is_broken(home: Path) -> None:
    (home / "config.json").write_text("{", encoding="utf-8")
    assert read_settings(home) == Settings()


def test_settings_are_used_when_valid(
    home: Path, write_settings: Callable[..., None]
) -> None:
    write_settings(slots=3, poll_s=0.5, guard_dry_run=True, unknown=1)
    assert read_settings(home) == Settings(slots=3, poll_s=0.5, guard_dry_run=True)


def test_setting_is_default_when_value_is_wrong(
    home: Path, write_settings: Callable[..., None], wrong_setting: dict[str, object]
) -> None:
    write_settings(**wrong_setting)
    assert read_settings(home) == Settings()


def test_logging_is_skipped_when_file_cannot_be_written(home: Path) -> None:
    append_log(home / "missing" / "log.jsonl", "start")
    assert not (home / "missing").exists()
