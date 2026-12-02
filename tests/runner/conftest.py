from collections.abc import Callable
from pathlib import Path

import pytest

from tests.helpers import build_python_command


@pytest.fixture
def _use_one_slot(write_settings: Callable[..., None]) -> None:
    write_settings(slots=1, poll_s=0.05, min_free=0, min_commit_mb=0)


@pytest.fixture
def _require_impossible_memory(write_settings: Callable[..., None]) -> None:
    write_settings(poll_s=0.05, min_free=0, min_commit_mb=10**9)


@pytest.fixture
def print_arguments_batch_file(tmp_path: Path) -> Path:
    """A .cmd file like npx.cmd: it hands its arguments to a program."""
    program, script = build_python_command("")[0], tmp_path / "print.py"
    script.write_text("import json, sys; print(json.dumps(sys.argv[1:]))", "utf-8")
    path = tmp_path / "print arguments.cmd"
    path.write_text(f'@"{program}" "{script}" %*\n@exit /b 7\n', encoding="utf-8")
    return path


@pytest.fixture(params=["50%", 'say "hi"', "a\nb"])
def unsafe_argument(request: pytest.FixtureRequest) -> str:
    return str(request.param)
