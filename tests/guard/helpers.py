from wingate.guard.processes import Candidate, list_candidates


def find_candidate(process_id: int) -> Candidate | None:
    for candidate in list_candidates():
        if candidate.process_id == process_id:
            return candidate
    return None
