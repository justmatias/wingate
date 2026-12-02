import json
import os
from pathlib import Path

import pytest

from tests.helpers import build_python_command, run_wingate
from wingate.core.encoding import encode_command


def test_decoded_command_is_logged_when_encoded(home: Path) -> None:
    run_wingate("--shell", "bash", "--encoded", encode_command("echo /c/é"))
    log = (home / "log.jsonl").read_text(encoding="utf-8").splitlines()
    assert json.loads(log[0])["command"] == "echo /c/é"


def test_text_survives_when_bash_runs_it() -> None:
    command = (
        """printf '%s|' /c/x "a  'b'" é '%PATH%' 'x&y^z' '$HOME' 'x\\\\.y\\'; exit 7"""
    )
    result = run_wingate("--shell", "bash", "--encoded", encode_command(command))
    assert result.stdout == "/c/x|a  'b'|é|%PATH%|x&y^z|$HOME|x\\\\.y\\|"
    assert result.returncode == 7


def test_text_survives_when_powershell_runs_it() -> None:
    command = (
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8\n"
        "Write-Output '/c/x' \"a  'b'\" 'é' '%PATH%' 'x&y^z' 'say \"hi\"'\n"
        "cmd /c exit 7 # done"
    )
    result = run_wingate("--shell", "powershell", "--encoded", encode_command(command))
    lines = result.stdout.removeprefix("\ufeff").splitlines()
    assert lines == ["/c/x", "a  'b'", "é", "%PATH%", "x&y^z", 'say "hi"']
    assert result.returncode == 7


def test_exit_code_is_1_when_powershell_command_fails_by_itself() -> None:
    encoded = encode_command("Get-Item no-such-item")
    assert run_wingate("--shell", "powershell", "--encoded", encoded).returncode == 1


def test_same_shell_is_used_when_shell_is_automatic() -> None:
    encoded = encode_command("$PSVersionTable.PSEdition; cmd /c exit 7")
    python = build_python_command("")[0]
    line = f"& '{python}' -m wingate.runner.cli --shell auto --encoded {encoded}"
    result = run_wingate(
        f"{line}; exit $LASTEXITCODE",
        program=("powershell", "-NoProfile", "-Command"),
    )
    assert (result.returncode, result.stdout.strip()) == (7, "Desktop")


def test_arguments_survive_when_program_is_a_batch_file(
    print_arguments_batch_file: Path,
) -> None:
    arguments = ["a b", "x&y", "x^y", "a b\\", "C:\\d\\", "!PATH!", "(x)", "é", ""]
    result = run_wingate(str(print_arguments_batch_file), *arguments)
    assert json.loads(result.stdout) == arguments
    assert result.returncode == 7


def test_argument_is_refused_when_batch_file_would_change_it(
    print_arguments_batch_file: Path, unsafe_argument: str
) -> None:
    result = run_wingate(str(print_arguments_batch_file), unsafe_argument)
    assert (result.returncode, result.stdout) == (2, "")


def test_batch_file_is_found_when_extension_is_left_out(
    print_arguments_batch_file: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    folder = print_arguments_batch_file.parent
    monkeypatch.setenv("PATH", f"{folder};{os.environ['PATH']}")
    assert run_wingate("print arguments", "x").stdout.strip() == '["x"]'
