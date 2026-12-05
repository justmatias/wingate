from typing import NamedTuple

from wingate.guard.processes import Candidate, list_candidates


class RuntimeCommand(NamedTuple):
    program: str
    command_line: str


def find_candidate(process_id: int) -> Candidate | None:
    for candidate in list_candidates():
        if candidate.process_id == process_id:
            return candidate
    return None
