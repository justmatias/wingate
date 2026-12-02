import base64

AUTOMATIC_SHELL = "auto"
LONGEST_COMMAND_LINE = 32_767


class CommandError(Exception):
    """The command cannot be started as written."""

    def __init__(self, message: str, exit_code: int) -> None:
        super().__init__(message)
        self.exit_code = exit_code


def encode_command(command: str) -> str:
    """Encode a command so that no shell on the way can change it."""
    return base64.urlsafe_b64encode(command.encode()).decode()


def decode_command(encoded: str) -> str:
    try:
        return base64.b64decode(encoded, altchars=b"-_", validate=True).decode()
    except ValueError as error:
        raise CommandError("--encoded needs text made by wingate-hook", 2) from error
