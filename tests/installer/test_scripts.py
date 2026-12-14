import json
from collections.abc import Callable
from pathlib import Path

from tests.helpers import (
    build_command_that_waits,
    is_running,
    run_wingate,
    start_wingate,
    wait_until,
)

from .helpers import Installation


def test_command_queues_when_run_through_launcher(installation: Installation) -> None:
    result = run_wingate("cmd", "/c", "exit 7", program=[str(installation.launcher)])
    assert result.returncode == 7
    assert "cmd /c exit 7" in (installation.state / "log.jsonl").read_text("utf-8")


def test_children_stop_when_launcher_is_force_stopped(
    installation: Installation, tmp_path: Path
) -> None:
    started, program = tmp_path / "started", [str(installation.launcher)]
    process = start_wingate(*build_command_that_waits(started), program=program)
    wait_until(lambda: started.exists() and started.read_text())
    assert "[0] busy" in run_wingate("status", program=program).stdout
    process.kill()
    process.communicate(timeout=60)
    wait_until(lambda: not is_running(int(started.read_text())))
    wait_until(lambda: "[0] free" in run_wingate("status", program=program).stdout)


def test_nothing_is_duplicated_when_installed_twice(
    installation: Installation, run_installer: Callable[..., None]
) -> None:
    before = installation.read_everything()
    run_installer("install.ps1", "-NoGuard", "-ClaudeHook", "-CodexHook", "-GeminiHook")
    assert installation.read_everything() == before
    assert installation.claude.read_text("utf-8").count("wingate-hook.exe") == 1
    assert installation.codex.read_text("utf-8").count("wingate-hook.exe") == 1
    assert installation.gemini.read_text("utf-8").count("wingate-hook.exe") == 2


def test_user_settings_are_kept_when_installed_twice(
    installation: Installation, run_installer: Callable[..., None]
) -> None:
    config = installation.state / "config.json"
    config.write_text('{"slots": 1}', "utf-8")
    run_installer("install.ps1", "-NoGuard")
    assert config.read_text("utf-8") == '{"slots": 1}'


def test_only_our_changes_go_when_uninstalled(
    installation: Installation, run_installer: Callable[..., None]
) -> None:
    run_installer("uninstall.ps1")
    assert json.loads(installation.claude.read_text("utf-8")) == {
        "hooks": {"PreToolUse": [{"hooks": [{"command": "other.exe"}]}]}
    }
    assert json.loads(installation.gemini.read_text("utf-8")) == {
        "hooks": {"BeforeTool": [{"hooks": [{"command": "other.exe"}]}]}
    }
    assert installation.read_path() == r"%USERPROFILE%\other"
    assert not installation.program.exists()
    assert (installation.state / "config.json").exists()


def test_settings_and_logs_go_when_uninstalled_with_purge(
    installation: Installation, run_installer: Callable[..., None]
) -> None:
    run_installer("uninstall.ps1", "-Purge")
    assert not installation.state.exists()


def test_other_files_stay_when_uninstalled_with_purge(
    installation: Installation, run_installer: Callable[..., None]
) -> None:
    other = installation.state / "mine.txt"
    other.touch()
    run_installer("uninstall.ps1", "-Purge")
    assert list(installation.state.iterdir()) == [other]


def test_guard_runs_at_once_when_installed_with_it(
    installation: Installation, run_installer: Callable[..., None]
) -> None:
    # This guard sees the real processes of the PC, so it must not stop any.
    config = installation.state / "config.json"
    config.write_text('{"guard_dry_run": true}', "utf-8")
    run_installer("install.ps1")
    wait_until((installation.state / "guard.lock").exists)
    assert installation.has_login_task()


def test_login_task_goes_when_installed_again_without_guard(
    installation: Installation, run_installer: Callable[..., None]
) -> None:
    config = installation.state / "config.json"
    config.write_text('{"guard_dry_run": true}', "utf-8")
    run_installer("install.ps1")
    run_installer("install.ps1", "-NoGuard")
    assert not installation.has_login_task()
