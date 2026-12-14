from pathlib import Path

import pytest

from wingate.core.shell import Shell

from . import commands


@pytest.fixture(params=Shell)
def shell(request: pytest.FixtureRequest) -> Shell:
    assert isinstance(request.param, Shell)
    return request.param


@pytest.fixture(params=commands.HEAVY_IN_BOTH)
def heavy_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.HEAVY_IN_BASH)
def heavy_bash_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.HEAVY_IN_POWERSHELL)
def heavy_powershell_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.LIGHT_IN_BOTH)
def light_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.LIGHT_IN_BASH)
def light_bash_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.LIGHT_IN_POWERSHELL)
def light_powershell_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture
def claude_home(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    folder = tmp_path / "claude"
    folder.mkdir()
    monkeypatch.setenv("CLAUDE_CONFIG_DIR", str(folder))
    return folder


@pytest.fixture
def codex_home(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    folder = tmp_path / "codex"
    (folder / "rules").mkdir(parents=True)
    monkeypatch.setenv("CODEX_HOME", str(folder))
    return folder


@pytest.fixture
def gemini_home(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    root = tmp_path / "gemini"
    folder = root / ".gemini"
    (folder / "policies").mkdir(parents=True)
    monkeypatch.setenv("GEMINI_CLI_HOME", str(root))
    return folder


@pytest.fixture
def _put_wingate_on_path(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    (tmp_path / "bin").mkdir()
    (tmp_path / "bin" / "wingate.exe").touch()
    monkeypatch.setenv("PATH", str(tmp_path / "bin"))


@pytest.fixture(
    params=[
        {"deny": ["Bash(npx jest:*)"]},
        {"deny": ["Bash(npx jest)"]},
        {"ask": ["Bash(*jest*)"]},
        {"deny": ["Bash"]},
        {"deny": ["Read(./secrets/**)"]},
        {"deny": ["Edit(**)"]},
        {"deny": 1},
        {"deny": ["*"]},
        {"deny": ["Read(.en[v])"]},
    ]
)
def matching_claude_permissions(request: pytest.FixtureRequest) -> dict[str, object]:
    assert isinstance(request.param, dict)
    return request.param


@pytest.fixture(
    params=[
        'prefix_rule(pattern=["npx", "jest"], decision="forbidden")',
        'prefix_rule(pattern=["npx", ["tsc", "jest"]], decision="prompt")',
        'prefix_rule(["npx", "jest"], "forbidden")',
        'prefix_rule(pattern=words, decision="prompt")',
        'prefix_rule(pattern=["npx", word], decision=choice)',
        "not a rule (",
    ]
)
def matching_codex_rule(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(
    params=[
        (
            '[[rule]]\ntoolName = "run_shell_command"\n'
            'commandPrefix = "npx jest"\ndecision = "deny"\n'
        ),
        (
            '[[rule]]\ntoolName = "run_shell_command"\n'
            'commandPrefix = ["git push", "npx jest"]\ndecision = "ask_user"\n'
        ),
        (
            '[[rule]]\ntoolName = "run_shell_command"\n'
            'commandRegex = "npx\\s+jest"\ndecision = "deny"\n'
        ),
        (
            '[[rule]]\ntoolName = "run_shell_command"\n'
            'argsPattern = "jest"\ndecision = "ask_user"\n'
        ),
        '[[rule]]\ntoolName = "*"\ndecision = "deny"\n',
        '[[rule]]\ndecision = "ask_user"\n',
        '[[rule]]\ntoolName = ["read_file", "run_shell_command"]\ndecision = "deny"\n',
        (
            '[[rule]]\ntoolName = "run_shell_command"\n'
            'commandRegex = "["\ndecision = "deny"\n'
        ),
        "[[rule]\n",
    ]
)
def matching_gemini_policy(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(
    params=[
        {"tools": {"exclude": ["run_shell_command(npx jest)"]}},
        {"tools": {"exclude": ["run_shell_command"]}},
        {"excludeTools": ["ShellTool(npx jest)"]},
        {"tools": {"core": ["run_shell_command(git)"]}},
        {"tools": {"core": ["read_file"]}},
        {"tools": {"exclude": [1]}},
    ]
)
def matching_gemini_settings(request: pytest.FixtureRequest) -> dict[str, object]:
    assert isinstance(request.param, dict)
    return request.param


@pytest.fixture(
    params=[
        "WINGATE_BYPASS=1",
        "$env:WINGATE_BYPASS='1';",
        '$env:WINGATE_BYPASS = "1";',
    ]
)
def bypass(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.UNSURE)
def unsure_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(params=commands.JOINED_IN_BOTH)
def joined_command(request: pytest.FixtureRequest) -> str:
    return str(request.param)
