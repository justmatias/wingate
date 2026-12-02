import json
import os
import re
import shutil
import sys
import time
from pathlib import Path
from typing import Any

_USAGE = """\
Adds our hook to an agent's settings file, or removes it. Used by the installers.

python -m wingate.installer.agent_settings add <claude|codex> <file> <wingate-hook.exe>
python -m wingate.installer.agent_settings remove <file>
"""
_HOOK_PROGRAM = "wingate-hook.exe"
_TIMEOUT_S = 10


def _build_group(agent: str, program: str) -> dict[str, Any]:
    if agent == "claude":
        hook = {"type": "command", "command": program, "args": ["claude"]}
        matcher = "Bash|PowerShell"
    else:
        hook = {"type": "command", "command": _build_codex_command(program)}
        matcher = "Bash"
    return {"matcher": matcher, "hooks": [{**hook, "timeout": _TIMEOUT_S}]}


def _build_codex_command(program: str) -> str:
    # Codex runs hooks in PowerShell, where a quoted program needs `&`.
    if re.fullmatch(r"[\w:\\/.~-]+", program):
        return f"{program} codex"
    quoted = program.replace("'", "''")
    return f"& '{quoted}' codex"


def _is_ours(hook: Any) -> bool:
    return isinstance(hook, dict) and _HOOK_PROGRAM in str(hook.get("command"))


def _remove_ours(groups: list[Any]) -> list[Any]:
    kept = []
    for group in groups:
        hooks = group.get("hooks", []) if isinstance(group, dict) else []
        others = [hook for hook in hooks if not _is_ours(hook)]
        if len(others) == len(hooks):
            kept.append(group)
        elif others:
            kept.append({**group, "hooks": others})
    return kept


def add_hook(path: Path, agent: str, program: str) -> bool:
    """Add our hook, replacing an older one. Return whether the file changed."""
    settings = _read(path)
    groups = settings.get("hooks", {}).get("PreToolUse", [])
    group = _build_group(agent, program)
    ours = [item for item in groups if _remove_ours([item]) != [item]]
    if ours == [group]:
        return False
    settings.setdefault("hooks", {})["PreToolUse"] = [*_remove_ours(groups), group]
    _write(path, settings)
    return True


def remove_hook(path: Path) -> bool:
    """Remove our hook and nothing else. Return whether the file changed."""
    settings = _read(path)
    hooks = settings.get("hooks", {})
    groups = hooks.get("PreToolUse", [])
    kept = _remove_ours(groups)
    if kept == groups:
        return False
    if kept:
        hooks["PreToolUse"] = kept
    else:
        del hooks["PreToolUse"]
    if not hooks:
        del settings["hooks"]
    _write(path, settings)
    return True


def _read(path: Path) -> dict[str, Any]:
    if not path.exists():
        return {}
    settings = json.loads(path.read_text(encoding="utf-8-sig"))
    if not isinstance(settings, dict):
        raise TypeError(f"{path} is not a JSON object")
    return settings


def _write(path: Path, settings: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.exists():
        stamp = f"{time.strftime('%Y%m%d%H%M%S')}-{time.time_ns() % 1_000_000:06}"
        shutil.copy2(path, path.with_name(f"{path.name}.bak-wingate-{stamp}"))
    temporary = path.with_name(f"{path.name}.wingate-{os.getpid()}.tmp")
    text = json.dumps(settings, indent=2, ensure_ascii=False) + "\n"
    temporary.write_text(text, encoding="utf-8", newline="\n")
    temporary.replace(path)


def main() -> None:
    match sys.argv[1:]:
        case ["add", ("claude" | "codex") as agent, path, program]:
            changed = add_hook(Path(path), agent, program)
        case ["remove", path]:
            changed = remove_hook(Path(path))
        case _:
            sys.exit(_USAGE)
    sys.stdout.write(f"{'updated' if changed else 'already right'}: {path}\n")


if __name__ == "__main__":
    main()
