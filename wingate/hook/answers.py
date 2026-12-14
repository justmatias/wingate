# Based on bin/heavy-hook in https://github.com/LautaroAcosta/heavy-gate
# Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

import os
import re
import shutil
from pathlib import Path

from wingate.core.encoding import AUTOMATIC_SHELL, LONGEST_COMMAND_LINE, encode_command
from wingate.core.shell import Shell
from wingate.core.state import append_log, find_home

from .classify import is_heavy
from .rules import (
    may_match_claude_rule,
    may_match_codex_rule,
    may_match_gemini_rule,
)
from .safety import has_only_known_parts

_BYPASS = re.compile(r"\bWINGATE_BYPASS\s*=\s*(['\"]?)1\1")
_CLAUDE_SHELLS = {"Bash": Shell.BASH, "PowerShell": Shell.POWERSHELL}
_CONTEXT = (
    "This heavy command runs through the `wingate` queue. If it takes a while to "
    "start, it is waiting for its turn or for free memory: do not cancel or retry it "
    "(`wingate status` shows the line). If the output says that wingate-guard killed "
    "a process, the run was cut short: with exit code 75, retry it later instead of "
    "treating it as a test failure; with exit code 0, check that the output is "
    "complete."
)
_ADVICE = (
    "This command has a heavy part, but did not wait in the `wingate` queue, because "
    "it also does other things, or uses shell syntax such as variables or file "
    "redirection. Next time, run the heavy part as a simple command of its own, so "
    "that it waits its turn."
)


def answer_claude(event: dict[str, object]) -> dict[str, object] | None:
    shell = _CLAUDE_SHELLS.get(str(event.get("tool_name")))
    command = _read_command(event)
    if shell is None or command is None or not _should_queue(command, [shell]):
        return None
    if not has_only_known_parts(command):
        return _advise(command)
    if may_match_claude_rule(command, shell, _read_folder(event)):
        _log_rule_match(command)
        return None
    return _rewrite(event, _build_rewritten_command(command, shell.value))


def answer_codex(event: dict[str, object]) -> dict[str, object] | None:
    # Codex reports every shell as "Bash", so `wingate` finds out which one called it.
    command = _read_command(event)
    is_shell = event.get("tool_name") == "Bash"
    if not is_shell or command is None or not _should_queue(command, list(Shell)):
        return None
    if not has_only_known_parts(command):
        return _advise(command)
    if may_match_codex_rule(command, _read_folder(event)):
        _log_rule_match(command)
        return None
    # PowerShell turns exit code 7 into 1 unless told to exit with it. In Bash,
    # the variable is empty, and a bare `exit` keeps the last exit code.
    return _rewrite(
        event,
        _build_rewritten_command(command, AUTOMATIC_SHELL, "; exit $LASTEXITCODE"),
        # Codex rejects a rewrite without it. It does not skip Codex's approvals.
        permissionDecision="allow",
    )


def answer_gemini(event: dict[str, object]) -> dict[str, object] | None:
    command = _read_command(event)
    if event.get("tool_name") != "run_shell_command" or command is None:
        return None
    if event.get("hook_event_name") == "AfterTool":
        return _answer_gemini_after(command)
    if not _should_queue(command, [Shell.POWERSHELL]):
        return None
    if not has_only_known_parts(command):
        append_log(find_home() / "log.jsonl", "left_to_agent", command=command)
        return None
    if may_match_gemini_rule(command, _read_gemini_folder(event)):
        _log_rule_match(command)
        return None
    rewritten = _build_rewritten_command(
        command, Shell.POWERSHELL.value, "; exit $LASTEXITCODE"
    )
    return _rewrite_gemini(event, rewritten)


def _answer_gemini_after(command: str) -> dict[str, object] | None:
    if command.startswith("wingate --shell ") and command.endswith(" [queued]"):
        context = _CONTEXT
    elif _should_queue(command, [Shell.POWERSHELL]) and not has_only_known_parts(
        command
    ):
        context = _ADVICE
    else:
        return None
    return {
        "hookSpecificOutput": {
            "hookEventName": "AfterTool",
            "additionalContext": context,
        }
    }


def _read_command(event: dict[str, object]) -> str | None:
    tool_input = event.get("tool_input")
    command = tool_input.get("command") if isinstance(tool_input, dict) else None
    return command if isinstance(command, str) else None


def _read_folder(event: dict[str, object]) -> Path:
    return Path(str(event.get("cwd") or os.getcwd()))


def _read_gemini_folder(event: dict[str, object]) -> Path:
    folder = _read_folder(event)
    tool_input = event.get("tool_input")
    dir_path = tool_input.get("dir_path") if isinstance(tool_input, dict) else None
    if isinstance(dir_path, str) and dir_path:
        return Path(os.path.normpath(folder / dir_path))
    return folder


def _should_queue(command: str, shells: list[Shell]) -> bool:
    return (
        os.environ.get("WINGATE_DISABLE") != "1"
        and _BYPASS.search(command) is None
        and any(is_heavy(command, shell) for shell in shells)
        # Without `wingate` on PATH, the rewritten command would fail.
        and shutil.which("wingate") is not None
    )


def _build_rewritten_command(command: str, shell_name: str, ending: str = "") -> str:
    """Encode the command, and repeat it in a comment that people can read.

    The comment has its own ending, so that a rule such as `Bash(* --version)`
    does not match it.
    """
    readable = command.strip().replace("\r", "").replace("\n", "\\n")
    encoded = encode_command(command)
    return f"wingate --shell {shell_name} --encoded {encoded}{ending} # {readable} [queued]"


def _rewrite(
    event: dict[str, object], command: str, **decision: str
) -> dict[str, object] | None:
    if len(command) > LONGEST_COMMAND_LINE:
        return None
    tool_input = event["tool_input"]
    return {
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            **decision,
            "updatedInput": {
                **(tool_input if isinstance(tool_input, dict) else {}),
                "command": command,
            },
            "additionalContext": _CONTEXT,
        }
    }


def _rewrite_gemini(event: dict[str, object], command: str) -> dict[str, object] | None:
    if len(command) > LONGEST_COMMAND_LINE:
        return None
    tool_input = event["tool_input"]
    return {
        "hookSpecificOutput": {
            "hookEventName": "BeforeTool",
            "tool_input": {
                **(tool_input if isinstance(tool_input, dict) else {}),
                "command": command,
            },
        }
    }


def _advise(command: str) -> dict[str, object]:
    append_log(find_home() / "log.jsonl", "left_to_agent", command=command)
    return {
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "additionalContext": _ADVICE,
        }
    }


def _log_rule_match(command: str) -> None:
    append_log(find_home() / "log.jsonl", "left_to_agent_rules", command=command)
