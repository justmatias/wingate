# Based on bin/heavy-hook in https://github.com/LautaroAcosta/heavy-gate
# Copyright (c) 2026 Lautaro Acosta. MIT License: see LICENSE.

import json
import sys

from wingate.core.state import append_log, find_home

from .answers import answer_claude, answer_codex, answer_gemini

_ANSWERS = {
    "claude": answer_claude,
    "codex": answer_codex,
    "gemini": answer_gemini,
}


def main() -> None:
    try:
        event = json.loads(sys.stdin.buffer.read().decode("utf-8-sig"))
        answer = _ANSWERS[sys.argv[1]](event)
        if answer is not None:
            # JSON escapes keep this readable whatever the console's encoding.
            sys.stdout.write(json.dumps(answer))
    except Exception as error:  # noqa: BLE001  # pylint: disable=broad-exception-caught
        append_log(find_home() / "log.jsonl", "hook_failed", error=repr(error))


if __name__ == "__main__":
    main()
