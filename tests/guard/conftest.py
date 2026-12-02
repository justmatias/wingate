import subprocess
from collections.abc import Callable, Iterator
from pathlib import Path

import pytest

from tests.helpers import (
    JEST,
    copy_fake_node,
    wait_until,
)

from .helpers import find_candidate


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
        JEST,
        r'node "C:\a b\node_modules\typescript\lib\tsc.js" --noEmit',
        "node /app/node_modules/.bin/vitest run",
        r"node C:\app\node_modules\jest-worker\build\processChild.js",
        r"node C:\app\node_modules\nx\dist\bin\run-executor.js",
        "node jest --watch",
    ]
)
def stoppable_command_line(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(
    params=[
        r"node C:\app\server.js",
        r"node C:\app\node_modules\typescript\lib\tsserver.js",
        r"node C:\Users\a\.vscode\extensions\eslint\node_modules\eslint\x.js",
        r"node C:\npm\node_modules\@anthropic-ai\claude-code\cli.js -p jest now",
        r"node C:\npm\node_modules\@openai\codex\bin\codex.js jest ",
        r"node C:\app\node_modules\jest-mcp-server\index.js",
    ]
)
def protected_command_line(request: pytest.FixtureRequest) -> str:
    return str(request.param)


@pytest.fixture(
    params=["chrome.exe", "Code.exe", "docker.exe", "claude.exe", "wingate.exe"]
)
def protected_program(request: pytest.FixtureRequest) -> str:
    return str(request.param)
