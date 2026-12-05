# Based on bin/heavy-hook in https://github.com/LautaroAcosta/heavy-gate
# Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

import re
from itertools import dropwhile

from wingate.core.shell import Shell

_HEAVY_PROGRAMS = {
    "jest", "vitest", "tsc", "eslint", "mocha", "stryker",
    "pytest", "mypy", "pylint", "pyright",
}  # fmt: skip
_HEAVY_PYTHON_MODULES = {"pytest", "mypy", "pylint", "pyright"}
_PYTHON = re.compile(r"python(\d+(\.\d+)?)?|py")
# Python options that take no value, and the `py` launcher's version, such as -3.12.
_PYTHON_FLAGS = re.compile(r"-([bBdEiIOqsSuvR]+|\d+(\.\d+)?(-\d+)?)")
_HEAVY_SCRIPT = re.compile(
    r"(test|build|lint|typecheck|type-check|tsc|check|e2e|ci|mutation|stryker)([:\-].*)?"
)
_HEAVY_NODE_FILE = re.compile(
    r"(^|/)(jest|vitest|tsc|lerna|nx|eslint)(\.js)?$|jest-cli|/bin/jest"
)
_LIGHT_NX = {"graph", "show", "report", "list", "reset", "daemon"}
_ASSIGNMENT = re.compile(r"[A-Za-z_][A-Za-z0-9_]*=")
_EXTENSION = re.compile(r"\.(cmd|exe|bat|ps1)$", re.IGNORECASE)
_WRAPPERS = {"env", "time", "exec", "nice", "command", "nohup", "timeout"}
_SHELL_KEYWORDS = {"if", "then", "else", "elif", "while", "until", "do", "!", "{"}
_HEREDOC = re.compile(r"<<-?\s*(['\"]?)(\w+)\1")
_HERE_STRING = re.compile(r"@(['\"])[ \t]*\r?\n")
# Options that may come before the program of uv or uvx, or the task of poe. Any
# other option, such as `uv run --script`, may change what runs, so it is not read.
_UV_OPTIONS_WITH_VALUE = {
    "--with", "-w", "--with-editable", "--with-requirements", "--from", "--package",
    "--extra", "--group", "--only-group", "--no-group", "--python", "-p",
    "--directory", "--project", "--env-file", "--index", "--default-index",
}  # fmt: skip
_UV_SWITCHES = {
    "--frozen", "--locked", "--no-sync", "--isolated", "--no-project", "--active",
    "--all-packages", "--all-extras", "--no-dev", "--dev", "--exact", "--offline",
    "--no-cache", "-n", "--quiet", "-q", "--verbose", "-v",
}  # fmt: skip
_POE_OPTIONS_WITH_VALUE = {"--directory", "-C", "--executor", "-e", "--root"}
_POE_SWITCHES = {"--quiet", "-q", "--verbose", "-v", "--ansi", "--no-ansi"}
# Options of npm and pnpm whose value is the next word.
_OPTIONS_WITH_VALUE = {
    "--filter", "-F", "--prefix", "--dir", "-C", "--cwd", "--workspace",
    "--package", "-p",
}  # fmt: skip


def is_heavy(command: str, shell: Shell) -> bool:
    return any(is_heavy_command(words) for words in split_commands(command, shell))


def split_commands(text: str, shell: Shell) -> list[list[str]]:
    """Split shell code into simple commands, each a list of words.

    Quoted text stays whole: `grep 'a|jest' x` is one command, not two.
    """
    return _Splitter(text, shell).split()


class _Splitter:  # pylint: disable=too-many-instance-attributes
    def __init__(self, text: str, shell: Shell) -> None:
        self._text = text
        self._is_bash = shell is Shell.BASH
        self._escape = "\\" if self._is_bash else "`"
        self._separators = ";&|()\n`" if self._is_bash else ";&|(){}\n"
        self._position = 0
        self._commands: list[list[str]] = []
        self._words: list[str] = []
        self._word: str | None = None
        self._heredoc_ends: list[str] = []

    def split(self) -> list[list[str]]:
        while self._position < len(self._text):
            self._read_next()
        self._end_command()
        return self._commands

    def _read_next(self) -> None:
        character = self._text[self._position]
        if self._skip_block() or self._skip_comment():
            return
        self._position += 1
        if character == self._escape:
            self._read_escaped()
        elif character in "'\"":
            self._read_quoted(character)
        elif character in self._separators:
            self._end_command()
            if character == "\n":
                self._skip_heredocs()
        elif character.isspace() or character in "<>":
            self._end_word()
        else:
            self._append(character)

    def _append(self, text: str) -> None:
        self._word = (self._word or "") + text

    def _end_word(self) -> None:
        if self._word is not None:
            self._words.append(self._word)
            self._word = None

    def _end_command(self) -> None:
        self._end_word()
        if self._words:
            self._commands.append(self._words)
            self._words = []

    def _skip_block(self) -> bool:
        """Skip the start of a Bash heredoc, or a whole PowerShell here-string."""
        rest = self._text[self._position :]
        if self._is_bash:
            heredoc = _HEREDOC.match(rest)
            before = self._text[max(self._position - 1, 0) : self._position]
            if heredoc is None or before == "<":
                return False
            self._heredoc_ends.append(heredoc[2])
            self._position += heredoc.end()
            return True
        here_string = _HERE_STRING.match(rest)
        if here_string is None:
            return False
        end = self._text.find(f"\n{here_string[1]}@", self._position)
        self._append("(text)")
        self._position = len(self._text) if end < 0 else end + 3
        return True

    def _skip_heredocs(self) -> None:
        for end_marker in self._heredoc_ends:
            while self._position < len(self._text):
                line, _, _ = self._text[self._position :].partition("\n")
                self._position += len(line) + 1
                if line.strip() == end_marker:
                    break
        self._heredoc_ends.clear()

    def _skip_comment(self) -> bool:
        rest = self._text[self._position :]
        if not self._is_bash and rest.startswith("<#"):
            end = rest.find("#>")
            self._position += len(rest) if end < 0 else end + 2
            return True
        if self._word is not None or not rest.startswith("#"):
            return False
        end = rest.find("\n")
        self._position += len(rest) if end < 0 else end
        return True

    def _read_escaped(self) -> None:
        escaped = self._text[self._position : self._position + 1]
        self._position += 1
        if escaped == "\r":
            self._position += 1
        elif escaped != "\n":
            self._append(escaped)

    def _read_quoted(self, quote: str) -> None:
        self._append("")
        while self._position < len(self._text):
            character = self._text[self._position]
            self._position += 1
            if character == quote:
                is_doubled = self._text.startswith(quote, self._position)
                if self._is_bash or not is_doubled:
                    return
                self._position += 1
            elif character == self._escape and quote == '"':
                character = self._text[self._position : self._position + 1]
                if self._is_bash and character not in ('"', "\\", "$", "`", "\n"):
                    character = f"\\{character}"
                self._position += 1
            self._append(character)


def read_program_name(word: str) -> str:
    return _EXTENSION.sub("", re.split(r"[\\/]", word)[-1]).lower()


def strip_prefixes(words: list[str]) -> list[str]:
    """Drop what may come before the program, such as `VAR=x` or `time`."""
    while words:
        if len(words) > 1 and words[0].startswith("$") and words[1] == "=":
            words = words[2:]
            continue
        wrapper = read_program_name(words[0])
        if _ASSIGNMENT.match(words[0]) or words[0] in _SHELL_KEYWORDS | {"."}:
            words = words[1:]
        elif wrapper in _WRAPPERS:
            words = words[1:]
            while words and (words[0].startswith("-") or words[0][:1].isdigit()):
                words = words[1:]
        else:
            break
    return words


def drop_options(words: list[str], program: str = "") -> list[str]:
    # pnpm has `-w` too, but there it takes no value.
    with_value = _OPTIONS_WITH_VALUE | ({"-w"} if program in {"npm", "npx"} else set())
    return [
        word
        for before, word in zip(["", *words], words, strict=False)
        if not word.startswith("-") and before not in with_value
    ]


def is_heavy_command(  # pylint: disable=too-many-return-statements
    words: list[str],
) -> bool:
    words = strip_prefixes(words)
    if not words:
        return False
    program, arguments = read_program_name(words[0]), words[1:]
    first = arguments[0] if arguments else ""
    match program:
        case "npx" | "bunx" | "pnpx":
            return is_heavy_command(drop_options(arguments, program))
        case "node":
            script = next(iter(drop_options(arguments)), "").replace("\\", "/")
            return _HEAVY_NODE_FILE.search(script) is not None
        case "lerna":
            return first in {"run", "exec"}
        case "nx":
            return bool(first) and not first.startswith("-") and first not in _LIGHT_NX
        case "nest":
            return first in {"build", "start"}
        case "npm" | "pnpm" | "yarn" | "bun":
            return _is_heavy_package_command(program, arguments)
        case _:
            return program in _HEAVY_PROGRAMS or _is_heavy_python_tool(
                program, arguments
            )


def _is_heavy_package_command(program: str, arguments: list[str]) -> bool:
    words = drop_options(arguments, program)
    if not words:
        return False
    action, rest = words[0], words[1:]
    if action in {"exec", "dlx"}:
        return is_heavy_command(rest)
    if action in {"test", "t", "tst"}:
        return True
    if action in {"run", "run-script"}:
        return bool(rest) and _HEAVY_SCRIPT.fullmatch(rest[0]) is not None
    is_script = program != "npm" and _HEAVY_SCRIPT.fullmatch(action) is not None
    return is_script or (program != "npm" and action in _HEAVY_PROGRAMS)


def find_uv_program(program: str, arguments: list[str]) -> list[str]:
    """Find what `uv run`, `uv tool run` or `uvx` runs: the program and its words."""
    if program == "uv":
        if arguments[:2] == ["tool", "run"]:
            arguments = arguments[2:]
        elif arguments[:1] == ["run"]:
            arguments = arguments[1:]
        else:
            return []
    words = _drop_known_options(arguments, _UV_OPTIONS_WITH_VALUE, _UV_SWITCHES)
    # uv downloads and runs a script from a URL, whatever its name.
    return [] if words and "://" in words[0] else words


def _drop_known_options(
    arguments: list[str], with_value: set[str], switches: set[str]
) -> list[str]:
    """Drop the options before the first other word. Empty for an unknown option."""
    position = 0
    while position < len(arguments) and arguments[position].startswith("-"):
        word = arguments[position]
        name, has_value = word.split("=", 1)[0], "=" in word
        if word == "--":
            return arguments[position + 1 :]
        if name in with_value:
            position += 1 if has_value else 2
        elif word in switches:
            position += 1
        else:
            return []
    return arguments[position:]


def _is_heavy_python_tool(program: str, arguments: list[str]) -> bool:
    match program:
        case "uv" | "uvx":
            return is_heavy_command(find_uv_program(program, arguments))
        case "poe":
            words = _drop_known_options(
                arguments, _POE_OPTIONS_WITH_VALUE, _POE_SWITCHES
            )
            return bool(words) and _HEAVY_SCRIPT.fullmatch(words[0]) is not None
        case "pre-commit":
            return arguments[:1] == ["run"]
    if _PYTHON.fullmatch(program) is None:
        return False
    # Only `python [flags] -m tool`: other options, such as -c, run any text.
    words = list(dropwhile(_PYTHON_FLAGS.fullmatch, arguments))
    return len(words) > 1 and words[0] == "-m" and words[1] in _HEAVY_PYTHON_MODULES
