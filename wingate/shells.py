import base64
import os
import re
import shutil
import subprocess
from dataclasses import dataclass
from pathlib import Path

from . import win32
from .classify import Shell

AUTOMATIC_SHELL = "auto"
LONGEST_COMMAND_LINE = 32_767

_SHELL_OF_PROGRAM = {
    "bash.exe": Shell.BASH,
    "sh.exe": Shell.BASH,
    "powershell.exe": Shell.POWERSHELL,
    "pwsh.exe": Shell.POWERSHELL,
}
_PLAIN_BATCH_ARGUMENT = re.compile(r"[\w.:/\\@+-]+")
_UNSAFE_IN_BATCH = re.compile(r'["%\r\n\0]')
# PowerShell itself would turn exit code 7 into 1.
_KEEP_EXIT_CODE = (
    "\n$wingateSucceeded = $?"
    "\nif ($null -ne $LASTEXITCODE) { exit $LASTEXITCODE }"
    "\nif (-not $wingateSucceeded) { exit 1 }"
)


class CommandError(Exception):
    """The command cannot be started as written."""

    def __init__(self, message: str, exit_code: int) -> None:
        super().__init__(message)
        self.exit_code = exit_code


@dataclass(frozen=True)
class StartableCommand:
    label: str
    executable: str
    command_line: str


def encode_command(command: str) -> str:
    """Encode a command so that no shell on the way can change it."""
    return base64.urlsafe_b64encode(command.encode()).decode()


def decode_command(encoded: str) -> str:
    try:
        return base64.b64decode(encoded, altchars=b"-_", validate=True).decode()
    except ValueError as error:
        raise CommandError("--encoded needs text made by wingate-hook", 2) from error


def prepare_program(arguments: list[str]) -> StartableCommand:
    program = shutil.which(arguments[0])
    if program is None:
        raise CommandError(f"command not found: {arguments[0]}", 127)
    if program.lower().endswith((".cmd", ".bat")):
        return _prepare_batch_file(program, arguments)
    return StartableCommand(
        label=" ".join(arguments),
        executable=program,
        command_line=subprocess.list2cmdline([program, *arguments[1:]]),
    )


def _prepare_batch_file(program: str, arguments: list[str]) -> StartableCommand:
    words = [
        f'"{program}"',
        *(_quote_for_batch(argument) for argument in arguments[1:]),
    ]
    command_processor = os.environ.get("COMSPEC") or r"C:\Windows\System32\cmd.exe"
    return StartableCommand(
        label=" ".join(arguments),
        executable=command_processor,
        command_line=f'cmd.exe /d /v:off /s /c "{" ".join(words)}"',
    )


def _quote_for_batch(argument: str) -> str:
    if _UNSAFE_IN_BATCH.search(argument):
        raise CommandError(
            f"cannot pass this argument to a .cmd file safely: {argument!r}. "
            'It has a quote ("), a percent sign (%) or a line break',
            2,
        )
    if _PLAIN_BATCH_ARGUMENT.fullmatch(argument):
        return argument
    # A backslash before the closing quote would escape it, so double it.
    trailing_backslashes = argument[len(argument.rstrip("\\")) :]
    return f'"{argument}{trailing_backslashes}"'


def prepare_shell_command(shell_name: str, command: str) -> StartableCommand:
    shell, program = _choose_shell(shell_name)
    if shell is Shell.BASH:
        command_line = f'"{program}" -c {_quote_for_bash(command)}'
    else:
        options = ["-NoProfile", "-NonInteractive", "-Command"]
        command_line = subprocess.list2cmdline([
            str(program),
            *options,
            command + _KEEP_EXIT_CODE,
        ])
    if len(command_line) >= LONGEST_COMMAND_LINE:
        raise CommandError("the command is too long for Windows", 2)
    return StartableCommand(command, str(program), command_line)


def _quote_for_bash(text: str) -> str:
    # Git Bash halves every pair of backslashes, not only those before a quote.
    escaped = text.replace("\\", "\\\\").replace('"', '\\"')
    return f'"{escaped}"'


def _choose_shell(shell_name: str) -> tuple[Shell, Path]:
    """Use the very shell that called us. Otherwise, find one of the same kind."""
    system_folder = Path(os.environ.get("SYSTEMROOT", r"C:\Windows")) / "System32"
    for path in win32.list_ancestor_paths():
        shell = _SHELL_OF_PROGRAM.get(path.name.lower())
        # The bash.exe in System32 opens WSL.
        if shell is None or path == system_folder / "bash.exe":
            continue
        if shell_name in {AUTOMATIC_SHELL, shell.value}:
            return shell, path
    if shell_name == Shell.BASH.value:
        return Shell.BASH, _find_git_bash()
    if shell_name == Shell.POWERSHELL.value:
        folder = system_folder / "WindowsPowerShell" / "v1.0"
        return Shell.POWERSHELL, folder / "powershell.exe"
    raise CommandError(f"cannot tell which shell to use for --shell {shell_name}", 2)


def _find_git_bash() -> Path:
    candidates = []
    if configured := os.environ.get("CLAUDE_CODE_GIT_BASH_PATH"):
        candidates.append(Path(configured))
    if git := shutil.which("git"):
        git_folder = Path(git).resolve().parent
        candidates += [
            folder / "bin" / "bash.exe" for folder in (git_folder, *git_folder.parents)
        ]
    program_files = os.environ.get("PROGRAMFILES", r"C:\Program Files")
    candidates.append(Path(program_files) / "Git" / "bin" / "bash.exe")
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    raise CommandError("cannot find Git Bash", 127)
