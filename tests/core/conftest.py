import os
import subprocess
from collections.abc import Iterator
from pathlib import Path

import pytest

from tests.helpers import JOB_NAME, build_python_command
from wingate.core import win32


@pytest.fixture(
    params=[
        {"slots": 0},
        {"slots": True},
        {"slots": "3"},
        {"min_free": -1},
        {"poll_s": 0},
        {"guard_dry_run": 1},
    ]
)
def wrong_setting(request: pytest.FixtureRequest) -> dict[str, object]:
    assert isinstance(request.param, dict)
    return request.param


@pytest.fixture
def job() -> Iterator[win32.Job]:
    job = win32.Job(JOB_NAME)
    yield job
    job.close()


@pytest.fixture
def sleeper(job: win32.Job) -> subprocess.Popen[bytes]:
    command = build_python_command("import threading; threading.Event().wait(60)")
    return win32.start_in_job(command, job, os.environ)


@pytest.fixture
def lock_file(tmp_path: Path) -> Path:
    path = tmp_path / "lock"
    path.touch()
    return path
