# Based on bin/heavy-guard in https://github.com/LautaroAcosta/heavy-gate
# Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

import re
from dataclasses import dataclass
from pathlib import Path

from wingate.core import win32
from wingate.core.kills import CUT_SHORT_EXIT_CODE, name_job
from wingate.core.state import append_log

_NODE_TOOLS = (
    r"(jest|jest-cli|jest-worker|vitest|typescript|tsc|eslint|mocha|stryker"
    r"|@stryker-mutator|lerna|nx|pyright)"
)
_NODE_TOOL = re.compile(
    rf"[\\/]node_modules[\\/](\.bin[\\/])?{_NODE_TOOLS}([\\/.\s\"]|$)"
    r"|\b(jest|vitest|tsc)(\.js)?\"?(\s|$)",
    re.IGNORECASE,
)
# Python's first argument after its flags: `-m tool`, or the tool's own script.
# A later `pytest`, as in `wingate python -m pytest`, belongs to another program.
_PYTHON_TOOLS = r"(pytest|mypy|pylint)"
_PYTHON_TOOL = re.compile(
    r"^\s*(\"[^\"]*\"|\S+)(\s+-[bBdEiIOqsSuvR]+)*\s+"
    rf"(-m\s+{_PYTHON_TOOLS}|\"[^\"]*[\\/]{_PYTHON_TOOLS}(\.exe)?\""
    rf"|(\S*[\\/])?{_PYTHON_TOOLS}(\.exe)?)(\s|$)",
    re.IGNORECASE,
)
# Only programs that run tests and builds. This alone protects browsers, editors,
# Docker, agents and `wingate`, except for parts of them that run on Node or Python.
_STOPPABLE = {
    "node.exe": _NODE_TOOL,
    "bun.exe": _NODE_TOOL,
    "deno.exe": _NODE_TOOL,
    "python.exe": _PYTHON_TOOL,
}
_PROTECTED = re.compile(
    r"tsserver|typingsInstaller|eslintServer|language-?server|langserver|mcp-server"
    r"|@anthropic-ai[\\/]|@openai[\\/]codex|@google[\\/]gemini-cli"
    r"|[\\/]\.vscode[\\/]|Microsoft VS Code|[\\/]\.cursor[\\/]|JetBrains",
    re.IGNORECASE,
)


@dataclass(frozen=True)
class Candidate:
    process_id: int
    creation_time: int
    commit_mb: int
    command_line: str


def is_stoppable(program: str, command_line: str) -> bool:
    tool = _STOPPABLE.get(program.lower())
    return (
        tool is not None
        and tool.search(command_line) is not None
        and _PROTECTED.search(command_line) is None
    )


def list_candidates() -> list[Candidate]:
    """This user's test and build processes, biggest first."""
    candidates = []
    for entry in win32.list_processes():
        if entry.name.lower() not in _STOPPABLE:
            continue
        try:
            with win32.open_process(entry.process_id) as process:
                command_line = process.read_command_line()
                if not is_stoppable(entry.name, command_line):
                    continue
                if not process.has_current_user():
                    continue
                candidates.append(
                    Candidate(
                        process_id=entry.process_id,
                        creation_time=process.read_creation_time(),
                        commit_mb=process.read_commit_mb(),
                        command_line=command_line,
                    )
                )
        except OSError:
            continue  # It ended, or belongs to another user.
    return sorted(candidates, key=lambda candidate: candidate.commit_mb, reverse=True)


def stop_candidate(
    candidate: Candidate, memory: win32.Memory, log: Path, *, dry_run: bool
) -> bool:
    """Stop the candidate, unless Windows gave its ID to another process."""
    try:
        with win32.open_process(candidate.process_id, for_stopping=True) as process:
            if process.read_creation_time() != candidate.creation_time:
                return False
            append_log(
                log,
                "dry_run" if dry_run else "kill",
                process_id=candidate.process_id,
                job=_find_job(process),
                commit_mb=candidate.commit_mb,
                command=candidate.command_line[:300],
                free_percent=memory.free_percent,
                free_commit_mb=memory.free_commit_mb,
            )
            if not dry_run:
                process.stop(CUT_SHORT_EXIT_CODE)
    except OSError as error:
        append_log(
            log, "kill_failed", process_id=candidate.process_id, error=str(error)
        )
        return False
    return True


def _find_job(process: win32.OpenedProcess) -> str | None:
    # A job is named after its `wingate` process, so try every running process.
    for entry in win32.list_processes():
        job = name_job(entry.process_id)
        if process.is_in_job(job):
            return job
    return None
