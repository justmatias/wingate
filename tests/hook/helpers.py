from pathlib import Path

from wingate.core.encoding import decode_command


def build_event(command: str, folder: Path, tool: str = "Bash") -> dict[str, object]:
    return {
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "cwd": str(folder),
        "tool_input": {"command": command, "timeout": 5},
    }


def build_gemini_event(
    command: str,
    folder: Path,
    *,
    event_name: str = "BeforeTool",
    tool: str = "run_shell_command",
    **extra: object,
) -> dict[str, object]:
    tool_input: dict[str, object] = {
        "command": command,
        "description": "run tests",
        **extra,
    }
    return {
        "hook_event_name": event_name,
        "tool_name": tool,
        "cwd": str(folder),
        "tool_input": tool_input,
    }


def read_hook_output(answer: dict[str, object] | None) -> dict[str, object]:
    assert answer is not None
    output = answer["hookSpecificOutput"]
    assert isinstance(output, dict)
    return output


def read_rewritten_command(answer: dict[str, object] | None) -> str:
    output = read_hook_output(answer)
    tool_input = output.get("updatedInput") or output.get("tool_input")
    assert isinstance(tool_input, dict)
    return str(tool_input["command"])


def decode_rewritten_command(answer: dict[str, object] | None) -> str:
    words = read_rewritten_command(answer).split()
    return decode_command(words[words.index("--encoded") + 1].rstrip(";"))
