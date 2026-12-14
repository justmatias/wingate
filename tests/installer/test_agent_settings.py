import json
from pathlib import Path

import pytest

from wingate.installer.agent_settings import add_hook, main, remove_hook

PROGRAM = r"C:\Users\a b\wingate\bin\wingate-hook.exe"
OTHER_HOOKS = {
    "theme": "oscuro ñ",
    "hooks": {
        "PreToolUse": [{"matcher": "*", "hooks": [{"command": "other.exe"}]}],
        "Stop": [{"hooks": [{"command": "stop.exe"}]}],
    },
}


def test_other_hooks_are_kept_when_hook_is_added(tmp_path: Path, agent: str) -> None:
    path = tmp_path / "settings.json"
    path.write_text(json.dumps(OTHER_HOOKS), encoding="utf-8")
    assert add_hook(path, agent, PROGRAM)
    settings = json.loads(path.read_text(encoding="utf-8"))
    if agent == "gemini":
        assert settings["hooks"]["PreToolUse"] == [
            {"matcher": "*", "hooks": [{"command": "other.exe"}]}
        ]
        for event_name in ("BeforeTool", "AfterTool"):
            (ours,) = settings["hooks"][event_name]
            assert PROGRAM in ours["hooks"][0]["command"]
            assert ours["hooks"][0]["timeout"] == 10_000
    else:
        first, ours = settings["hooks"]["PreToolUse"]
        assert first == {"matcher": "*", "hooks": [{"command": "other.exe"}]}
        assert PROGRAM in ours["hooks"][0]["command"]
    assert settings["theme"] == "oscuro ñ"
    assert settings["hooks"]["Stop"] == [{"hooks": [{"command": "stop.exe"}]}]


def test_backup_is_made_when_file_changes(tmp_path: Path, agent: str) -> None:
    path = tmp_path / "settings.json"
    path.write_text(json.dumps(OTHER_HOOKS), encoding="utf-8")
    add_hook(path, agent, PROGRAM)
    (backup,) = tmp_path.glob("*.bak-wingate-*")
    assert json.loads(backup.read_text(encoding="utf-8")) == OTHER_HOOKS


def test_nothing_changes_when_hook_is_added_twice(tmp_path: Path, agent: str) -> None:
    path = tmp_path / "new folder" / "settings.json"
    assert add_hook(path, agent, PROGRAM)
    assert not add_hook(path, agent, PROGRAM)
    assert [item.name for item in path.parent.iterdir()] == ["settings.json"]


def test_old_hook_is_replaced_when_program_moves(tmp_path: Path, agent: str) -> None:
    path = tmp_path / "settings.json"
    add_hook(path, agent, r"D:\old\wingate-hook.exe")
    add_hook(path, agent, PROGRAM)
    expected = 2 if agent == "gemini" else 1
    assert path.read_text(encoding="utf-8").count("wingate-hook.exe") == expected


def test_file_is_restored_when_hook_is_removed(tmp_path: Path, agent: str) -> None:
    path = tmp_path / "settings.json"
    path.write_text(json.dumps(OTHER_HOOKS), encoding="utf-8")
    add_hook(path, agent, PROGRAM)
    assert remove_hook(path)
    assert json.loads(path.read_text(encoding="utf-8")) == OTHER_HOOKS


def test_settings_are_empty_when_only_our_hook_is_removed(
    tmp_path: Path, agent: str
) -> None:
    path = tmp_path / "settings.json"
    add_hook(path, agent, PROGRAM)
    remove_hook(path)
    assert json.loads(path.read_text(encoding="utf-8")) == {}


def test_neighbor_is_kept_when_it_shares_our_group(tmp_path: Path) -> None:
    path = tmp_path / "settings.json"
    group = {"hooks": [{"command": PROGRAM}, {"command": "other.exe"}]}
    path.write_text(json.dumps({"hooks": {"PreToolUse": [group]}}), encoding="utf-8")
    remove_hook(path)
    settings = json.loads(path.read_text(encoding="utf-8"))
    assert settings["hooks"]["PreToolUse"] == [{"hooks": [{"command": "other.exe"}]}]


def test_file_is_not_created_when_there_is_nothing_to_remove(tmp_path: Path) -> None:
    assert not remove_hook(tmp_path / "settings.json")
    assert not (tmp_path / "settings.json").exists()


def test_codex_command_is_bare_when_path_is_simple(tmp_path: Path) -> None:
    path = tmp_path / "hooks.json"
    add_hook(path, "codex", r"C:\Users\a\wingate-hook.exe")
    group = json.loads(path.read_text(encoding="utf-8"))["hooks"]["PreToolUse"][0]
    assert group["hooks"][0]["command"] == r"C:\Users\a\wingate-hook.exe codex"


def test_codex_command_is_quoted_when_path_has_spaces(tmp_path: Path) -> None:
    path = tmp_path / "hooks.json"
    add_hook(path, "codex", PROGRAM)
    group = json.loads(path.read_text(encoding="utf-8"))["hooks"]["PreToolUse"][0]
    assert group["hooks"][0]["command"] == f"& '{PROGRAM}' codex"


def test_gemini_command_is_bare_when_path_is_simple(tmp_path: Path) -> None:
    path = tmp_path / "settings.json"
    add_hook(path, "gemini", r"C:\Users\a\wingate-hook.exe")
    hooks = json.loads(path.read_text(encoding="utf-8"))["hooks"]
    for event_name in ("BeforeTool", "AfterTool"):
        group = hooks[event_name][0]
        assert group["matcher"] == "run_shell_command"
        assert group["hooks"][0]["command"] == r"C:\Users\a\wingate-hook.exe gemini"
        assert group["hooks"][0]["timeout"] == 10_000


def test_gemini_command_is_quoted_when_path_has_spaces(tmp_path: Path) -> None:
    path = tmp_path / "settings.json"
    add_hook(path, "gemini", PROGRAM)
    group = json.loads(path.read_text(encoding="utf-8"))["hooks"]["BeforeTool"][0]
    assert group["hooks"][0]["command"] == f"& '{PROGRAM}' gemini"


def test_file_is_kept_when_it_is_broken(tmp_path: Path, agent: str) -> None:
    path = tmp_path / "settings.json"
    path.write_text("{", encoding="utf-8")
    with pytest.raises(json.JSONDecodeError):
        add_hook(path, agent, PROGRAM)
    assert path.read_text(encoding="utf-8") == "{"


def test_hook_is_added_then_removed_when_installers_ask(
    tmp_path: Path, agent: str, monkeypatch: pytest.MonkeyPatch
) -> None:
    path = tmp_path / "settings.json"
    monkeypatch.setattr("sys.argv", ["x", "add", agent, str(path), PROGRAM])
    main()
    assert "wingate-hook" in path.read_text(encoding="utf-8")
    monkeypatch.setattr("sys.argv", ["x", "remove", str(path)])
    main()
    assert "wingate-hook" not in path.read_text(encoding="utf-8")


def test_usage_is_shown_when_installer_call_is_wrong(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    monkeypatch.setattr("sys.argv", ["x", "wrong"])
    with pytest.raises(SystemExit, match="add <claude"):
        main()
