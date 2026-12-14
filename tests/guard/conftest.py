import subprocess
from collections.abc import Callable, Iterator
from pathlib import Path

import pytest

from tests.helpers import (
    JEST,
    copy_fake_node,
    wait_until,
)

from .helpers import RuntimeCommand, find_candidate


@pytest.fixture
def fake_test() -> Iterator[Callable[[Path], subprocess.Popen[bytes]]]:
    """Starts a process that the guard takes for Jest."""
    started: list[subprocess.Popen[bytes]] = []

    def start(folder: Path) -> subprocess.Popen[bytes]:
        process = subprocess.Popen(  # pylint: disable=consider-using-with
            f'"{copy_fake_node(folder)}" /d /c pause {JEST}',
            stdin=subprocess.PIPE,
            stdout=subprocess.DEVNULL,
        )
        started.append(process)
        wait_until(lambda: find_candidate(process.pid))
        return process

    yield start
    for process in started:
        process.kill()
        process.communicate()


@pytest.fixture(
    params=[
        RuntimeCommand("node.exe", JEST),
        RuntimeCommand(
            "node.exe", r'node "C:\a b\node_modules\typescript\lib\tsc.js" --noEmit'
        ),
        RuntimeCommand("node.exe", "node /app/node_modules/.bin/vitest run"),
        RuntimeCommand(
            "node.exe", r"node C:\app\node_modules\jest-worker\build\processChild.js"
        ),
        RuntimeCommand(
            "node.exe", r"node C:\app\node_modules\nx\dist\bin\run-executor.js"
        ),
        RuntimeCommand("node.exe", "node jest --watch"),
        RuntimeCommand(
            "node.exe", r"node C:\cache\pyright\node_modules\pyright\index.js"
        ),
        RuntimeCommand(
            "python.exe", r'python.exe "C:\app\.venv\Scripts\pytest.exe" -q -x'
        ),
        RuntimeCommand(
            "python.exe", r"C:\app\.venv\Scripts\python.exe -m pytest tests"
        ),
        RuntimeCommand("python.exe", r'"C:\Python\python.exe" -I -m mypy wingate'),
        RuntimeCommand("python.exe", r'python.exe "C:\my app\Scripts\pytest.exe"'),
        RuntimeCommand(
            "python.exe", r"python.exe C:\app\.venv\Scripts\pylint.exe wingate"
        ),
    ],
    ids=str,
)
def stoppable_command(request: pytest.FixtureRequest) -> RuntimeCommand:
    assert isinstance(request.param, RuntimeCommand)
    return request.param


@pytest.fixture(
    params=[
        RuntimeCommand("node.exe", r"node C:\app\server.js"),
        RuntimeCommand(
            "node.exe", r"node C:\app\node_modules\typescript\lib\tsserver.js"
        ),
        RuntimeCommand(
            "node.exe",
            r"node C:\Users\a\.vscode\extensions\eslint\node_modules\eslint\x.js",
        ),
        RuntimeCommand(
            "node.exe",
            r"node C:\npm\node_modules\@anthropic-ai\claude-code\cli.js -p jest now",
        ),
        RuntimeCommand(
            "node.exe", r"node C:\npm\node_modules\@openai\codex\bin\codex.js jest "
        ),
        RuntimeCommand(
            "node.exe",
            r"node C:\npm\node_modules\@google\gemini-cli\dist\index.js jest",
        ),
        RuntimeCommand(
            "node.exe", r"node C:\app\node_modules\jest-mcp-server\index.js"
        ),
        RuntimeCommand(
            "node.exe", r"node C:\app\node_modules\pyright\langserver.index.js --stdio"
        ),
        RuntimeCommand(
            "python.exe",
            r"python.exe -I -m wingate.guard.cli --home C:\Users\a\.wingate",
        ),
        RuntimeCommand("python.exe", r"python.exe C:\app\manage.py runserver"),
        RuntimeCommand("python.exe", "python.exe -m pip install pytest"),
        RuntimeCommand(
            "python.exe",
            r"python.exe C:\Users\a\.vscode\extensions\ms-python.mypy\lsp_server.py",
        ),
        RuntimeCommand("python.exe", "python.exe -m dmypy run"),
        RuntimeCommand("python.exe", "python.exe -c pytest"),
        RuntimeCommand(
            "python.exe", r'python.exe "C:\wingate\bin\wingate.exe" npx jest'
        ),
        RuntimeCommand(
            "python.exe", r"python.exe -m wingate.runner.cli python -m pytest"
        ),
    ],
    ids=str,
)
def protected_command(request: pytest.FixtureRequest) -> RuntimeCommand:
    assert isinstance(request.param, RuntimeCommand)
    return request.param


@pytest.fixture(
    params=["chrome.exe", "Code.exe", "docker.exe", "claude.exe", "wingate.exe"]
)
def protected_program(request: pytest.FixtureRequest) -> str:
    return str(request.param)
