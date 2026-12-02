from wingate.core.shell import Shell
from wingate.hook.classify import is_heavy


def test_is_heavy_when_command_runs_a_test_or_build(
    heavy_command: str, shell: Shell
) -> None:
    assert is_heavy(heavy_command, shell)


def test_is_light_when_command_only_mentions_a_tool(
    light_command: str, shell: Shell
) -> None:
    assert not is_heavy(light_command, shell)


def test_is_heavy_when_bash_syntax_surrounds_the_program(
    heavy_bash_command: str,
) -> None:
    assert is_heavy(heavy_bash_command, Shell.BASH)


def test_is_heavy_when_powershell_syntax_surrounds_the_program(
    heavy_powershell_command: str,
) -> None:
    assert is_heavy(heavy_powershell_command, Shell.POWERSHELL)


def test_is_light_when_bash_quotes_the_text(light_bash_command: str) -> None:
    assert not is_heavy(light_bash_command, Shell.BASH)


def test_is_light_when_powershell_quotes_the_text(
    light_powershell_command: str,
) -> None:
    assert not is_heavy(light_powershell_command, Shell.POWERSHELL)
