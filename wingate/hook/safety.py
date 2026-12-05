import re

from .classify import (
    drop_options,
    find_uv_program,
    is_heavy_command,
    read_program_name,
    strip_prefixes,
)

# Agents ask before some commands, such as a forced delete. A rewritten command hides
# its parts from them. So only a command written in this small grammar is rewritten.
# Bash and PowerShell read it alike, so nothing can hide in it. Do not try to list
# what is dangerous instead: shells have too many ways to write it.
_QUOTED = (
    r"'[^'\x00-\x1f\x7f-\x9f\u2018-\u201f\u2028\u2029]*'"
    r'|"(?:[^"$`\\\x00-\x1f\x7f-\x9f\u2018-\u201f\u2028\u2029]|\\(?=[\w.]))*"'
)
_PLAIN = r"(?:[A-Za-z0-9_./:=,+*?~-]|(?<=[\w./-])@|\\(?=[A-Za-z0-9_.]))+"
_END = r"(?=[ \t\r\n;|&]|\Z)"
_REDIRECT = re.compile(rf"(?:2>&1|[12]?>(?:/dev/null|\$null)){_END}")
_WORD = re.compile(rf"(?:{_PLAIN}(?:{_QUOTED})?|{_QUOTED}){_END}")
_SPACE = re.compile(r"[ \t]+")
_SEPARATOR = re.compile(r"&&|\|\||;|\||\r?\n")

_ASSIGNMENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*=")
_DURATION = re.compile(r"\d+[smh]?")
_HARMLESS_PROGRAMS = {
    "cd", "pushd", "popd", "set-location", "pwd", "get-location", "echo", "printf",
    "write-output", "write-host", "true", "false", "exit", "ls", "dir",
    "get-childitem", "cat", "get-content", "head", "tail", "grep", "findstr",
    "select-string", "select-object", "out-string", "out-null", "measure-object",
    "wc", "sleep", "start-sleep", "date", "get-date",
}  # fmt: skip
_RUNNERS = {"npx", "pnpx", "bunx"}
_PACKAGE_MANAGERS = {"npm", "pnpm", "yarn", "bun"}
# These make a package manager run any text as a command, or pylint run Python.
_OPTIONS_THAT_RUN_TEXT = ("--call", "--script-shell", "--shell-mode", "--init-hook")
_HARMLESS_NODE_OPTIONS = ("--max-old-space-size", "--experimental-vm-modules")


def has_only_known_parts(command: str) -> bool:
    """Tell whether every part of a command is heavy, or known to be harmless."""
    parts = _parse(command)
    return parts is not None and all(_is_known(words) for words in parts)


def _parse(command: str) -> list[list[str]] | None:
    """Split a command into parts. Return None if it does not fit the grammar."""
    text = command.strip(" \t\r\n")
    parts: list[list[str]] = [[]]
    position, after_space = 0, True
    while position < len(text):
        if space := _SPACE.match(text, position):
            position, after_space = space.end(), True
            continue
        if separator := _SEPARATOR.match(text, position):
            position, after_space = separator.end(), True
            parts.append([])
            continue
        word = _REDIRECT.match(text, position) or _WORD.match(text, position)
        if word is None or not after_space:
            return None
        position, after_space = word.end(), False
        if not _REDIRECT.fullmatch(word[0]):
            parts[-1].append(re.sub("['\"]", "", word[0]))
    return [part for part in parts if part]


def _is_known(words: list[str]) -> bool:
    words = _drop_prefixes(words)
    return not words or words[0].lower() in _HARMLESS_PROGRAMS or _is_known_tool(words)


def _drop_prefixes(words: list[str]) -> list[str]:
    while words:
        if _ASSIGNMENT.match(words[0]) or words[0] in {"env", "time"}:
            words = words[1:]
        elif words[0] == "timeout" and _DURATION.fullmatch("".join(words[1:2])):
            words = words[2:]
        else:
            break
    return words


def _is_known_tool(words: list[str]) -> bool:
    program, arguments = read_program_name(words[0]), words[1:]
    first = arguments[0] if arguments else ""
    # A wrapper such as `exec -a name` could run another program than it seems.
    is_wrapped = strip_prefixes(words) != words
    if is_wrapped or any(_may_run_text(word) for word in arguments):
        return False
    if program in _RUNNERS | _PACKAGE_MANAGERS:
        return _is_known_package_command(program, arguments)
    if program in {"uv", "uvx"}:
        tool = find_uv_program(program, arguments)
        return bool(tool) and _is_known_tool(tool)
    if program == "node":
        options = arguments[: arguments.index(drop_options([*arguments, "x"])[0])]
        if not all(option.startswith(_HARMLESS_NODE_OPTIONS) for option in options):
            return False
    if (program, first) in {
        ("lerna", "exec"),
        ("nx", "exec"),
        ("nx", "run-commands"),
    }:
        return False
    return is_heavy_command(words)


def _may_run_text(word: str) -> bool:
    # npm and pylint also accept a shortened option, such as `--init-h`.
    name = word.split("=", 1)[0]
    is_shortened = (
        name.startswith("--")
        and len(name) > 2
        and any(option.startswith(name) for option in _OPTIONS_THAT_RUN_TEXT)
    )
    return is_shortened or word.startswith(_OPTIONS_THAT_RUN_TEXT)


def _is_known_package_command(program: str, arguments: list[str]) -> bool:
    words = drop_options(arguments, program)
    if program in _RUNNERS:
        return _is_known_run(arguments, words)
    if words[:1] in (["exec"], ["dlx"]):
        return _is_known_run(arguments, words[1:])
    if words[:1] in (["ci"], ["install"], ["i"]):
        return True
    return is_heavy_command([program, *arguments])


def _is_known_run(arguments: list[str], tool: list[str]) -> bool:
    if not tool:
        return False
    # Before the tool's name, `-c` means "run this text". After it, it is the tool's.
    options = arguments[: arguments.index(tool[0])]
    return not any(word.startswith("-c") for word in options) and _is_known_tool(tool)
