from tests.helpers import run_wingate, wait_until


def count_waiting() -> int:
    for line in run_wingate("status").stdout.splitlines():
        if line.startswith("waiting: "):
            return int(line.removeprefix("waiting: "))
    raise AssertionError("no waiting line")


def wait_for_line(length: int) -> None:
    wait_until(lambda: count_waiting() == length)
