# Based on bin/heavy-hook in https://github.com/LautaroAcosta/heavy-gate
# Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

import re
from enum import Enum


class Shell(Enum):
    BASH = "bash"
    POWERSHELL = "powershell"


_HEAVY_PROGRAMS = {"jest", "vitest", "tsc", "eslint", "mocha", "stryker"}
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
_REDIRECT_WITHOUT_FILE = re.compile(
    r">?\s*(&\d|(/dev/null|\$null|nul)(?=[\s;&|)]|$))", re.IGNORECASE
)
# Options of npm and pnpm whose value is the next word.
_OPTIONS_WITH_VALUE = {
    "--filter", "-F", "--prefix", "--dir", "-C", "--cwd", "--workspace", "-w",
    "--package", "-p",
}  # fmt: skip
# Syntax that can hide a command from the splitter.
_HIDING_SYNTAX = {
    Shell.BASH: re.compile(r"\$[('{]|`|<<|[<>]\("),
    Shell.POWERSHELL: re.compile("\\$\\(|@['\"]|[\u2018-\u201f]"),
}
_HARMLESS_PROGRAMS = {
    "cd", "chdir", "pushd", "popd", "set-location", "sl", "pwd", "get-location",
    "echo", "printf", "write-output", "write-host", "export", "true", "false", ":",
    "exit", "ls", "dir", "get-childitem", "cat", "get-content", "head", "tail",
    "grep", "findstr", "select-string", "select-object", "select", "out-string",
    "out-null", "out-host", "measure-object", "wc", "sleep", "start-sleep", "date",
    "get-date", "test", "[", "}", "fi", "done", "$?", "$lastexitcode", "$true",
}  # fmt: skip
_PACKAGE_MANAGERS = {"npm", "npx", "pnpm", "pnpx", "yarn", "bun", "bunx"}
_HARMLESS_PACKAGE_ACTIONS = {"ci", "install", "i", "run", "run-script"}


def is_heavy(command: str, shell: Shell) -> bool:
    return any(_is_heavy_command(words) for words in split_commands(command, shell))


def has_only_known_parts(command: str, shell: Shell) -> bool:
    """Tell whether every part of a command is heavy, or known to be harmless.

    Agents ask before some commands, such as a forced delete. A rewritten command
    hides its parts from them, so it must not have a part they might ask about.
    """
    if _HIDING_SYNTAX[shell].search(command):
        return False
    splitter = _Splitter(command, shell)
    commands = splitter.split()
    return not splitter.writes_file and all(
        _is_known_command(words) for words in commands
    )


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
        self.writes_file = False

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
        elif character == ">":
            self._end_word()
            self._read_redirect()
        elif character.isspace() or character == "<":
            self._end_word()
        else:
            self._append(character)

    def _read_redirect(self) -> None:
        target = _REDIRECT_WITHOUT_FILE.match(self._text, self._position)
        if target is None:
            self.writes_file = True
        else:
            self._position = target.end()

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


def _read_program_name(word: str) -> str:
    return _EXTENSION.sub("", re.split(r"[\\/]", word)[-1]).lower()


def _strip_prefixes(words: list[str]) -> list[str]:
    """Drop what may come before the program, such as `VAR=x` or `time`."""
    while words:
        if len(words) > 1 and words[0].startswith("$") and words[1] == "=":
            words = words[2:]
            continue
        wrapper = _read_program_name(words[0])
        if _ASSIGNMENT.match(words[0]) or words[0] in _SHELL_KEYWORDS | {"."}:
            words = words[1:]
        elif wrapper in _WRAPPERS:
            words = words[1:]
            while words and (words[0].startswith("-") or words[0][:1].isdigit()):
                words = words[1:]
        else:
            break
    return words


def _drop_options(words: list[str]) -> list[str]:
    return [
        word
        for before, word in zip(["", *words], words, strict=False)
        if not word.startswith("-") and before not in _OPTIONS_WITH_VALUE
    ]


def _is_known_command(words: list[str]) -> bool:
    command = _strip_prefixes(words)
    prefixes = words[: len(words) - len(command)]
    # An option of a wrapper could take the next word, so the program is unsure.
    if any(word.startswith("-") for word in prefixes):
        return False
    if not command:
        return True
    program, arguments = _read_program_name(command[0]), command[1:]
    if program in _PACKAGE_MANAGERS:
        # npx and npm can run any text as a command.
        if any(word == "-c" or word.startswith("--call") for word in arguments):
            return False
        action = next(iter(_drop_options(arguments)), "")
        if program not in {"npx", "pnpx", "bunx"}:
            return action in _HARMLESS_PACKAGE_ACTIONS or _is_heavy_command(command)
    return program in _HARMLESS_PROGRAMS or _is_heavy_command(command)


def _is_heavy_command(  # pylint: disable=too-many-return-statements
    words: list[str],
) -> bool:
    words = _strip_prefixes(words)
    if not words:
        return False
    program, arguments = _read_program_name(words[0]), words[1:]
    first = arguments[0] if arguments else ""
    match program:
        case "npx" | "bunx" | "pnpx":
            return _is_heavy_command(_drop_options(arguments))
        case "node":
            script = next(iter(_drop_options(arguments)), "").replace("\\", "/")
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
            return program in _HEAVY_PROGRAMS


def _is_heavy_package_command(program: str, arguments: list[str]) -> bool:
    words = _drop_options(arguments)
    if not words:
        return False
    action, rest = words[0], words[1:]
    if action in {"exec", "dlx"}:
        return _is_heavy_command(rest)
    if action in {"test", "t", "tst"}:
        return True
    if action in {"run", "run-script"}:
        return bool(rest) and _HEAVY_SCRIPT.fullmatch(rest[0]) is not None
    is_script = program != "npm" and _HEAVY_SCRIPT.fullmatch(action) is not None
    return is_script or (program != "npm" and action in _HEAVY_PROGRAMS)
