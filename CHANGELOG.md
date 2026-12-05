# CHANGELOG

<!-- version list -->

## v0.1.1 (2026-12-05)

### Chores

- **deps**: Bump https://github.com/gitleaks/gitleaks
  ([#6](https://github.com/justmatias/wingate/pull/6),
  [`b60855c`](https://github.com/justmatias/wingate/commit/b60855c4065ceb7901db226b7f9e9da18da35885))

- **deps**: Bump https://github.com/pylint-dev/pylint
  ([#5](https://github.com/justmatias/wingate/pull/5),
  [`4142806`](https://github.com/justmatias/wingate/commit/4142806c30dbdb0b039245ff8ae59a3bf049fce8))


## v0.1.0 (2026-12-02)

### Bug Fixes

- Keep the agent's safety prompts for commands with other parts
  ([#4](https://github.com/justmatias/wingate/pull/4),
  [`0b423c8`](https://github.com/justmatias/wingate/commit/0b423c852e23738dc546bd1290ecdbc99e5aab06))

- Queue commands with -c options and quoted Windows paths
  ([#4](https://github.com/justmatias/wingate/pull/4),
  [`0b423c8`](https://github.com/justmatias/wingate/commit/0b423c852e23738dc546bd1290ecdbc99e5aab06))

- Read npm's -w as an option with a value ([#4](https://github.com/justmatias/wingate/pull/4),
  [`0b423c8`](https://github.com/justmatias/wingate/commit/0b423c852e23738dc546bd1290ecdbc99e5aab06))

- Read npx's -w as an option with a value ([#4](https://github.com/justmatias/wingate/pull/4),
  [`0b423c8`](https://github.com/justmatias/wingate/commit/0b423c852e23738dc546bd1290ecdbc99e5aab06))

- Rewrite only commands that both shells read alike
  ([#4](https://github.com/justmatias/wingate/pull/4),
  [`0b423c8`](https://github.com/justmatias/wingate/commit/0b423c852e23738dc546bd1290ecdbc99e5aab06))

### Continuous Integration

- Let pylint run on Linux without the Windows modules
  ([#4](https://github.com/justmatias/wingate/pull/4),
  [`0b423c8`](https://github.com/justmatias/wingate/commit/0b423c852e23738dc546bd1290ecdbc99e5aab06))

### Documentation

- Explain how to install and use Wingate ([#4](https://github.com/justmatias/wingate/pull/4),
  [`0b423c8`](https://github.com/justmatias/wingate/commit/0b423c852e23738dc546bd1290ecdbc99e5aab06))

### Features

- Add installers that keep the user's other settings
  ([#4](https://github.com/justmatias/wingate/pull/4),
  [`0b423c8`](https://github.com/justmatias/wingate/commit/0b423c852e23738dc546bd1290ecdbc99e5aab06))

- Make agents' heavy commands wait their turn on Windows
  ([#4](https://github.com/justmatias/wingate/pull/4),
  [`0b423c8`](https://github.com/justmatias/wingate/commit/0b423c852e23738dc546bd1290ecdbc99e5aab06))

- Queue heavy commands and stop the biggest when memory is low
  ([#4](https://github.com/justmatias/wingate/pull/4),
  [`0b423c8`](https://github.com/justmatias/wingate/commit/0b423c852e23738dc546bd1290ecdbc99e5aab06))

- Route heavy commands of Claude Code and Codex to the queue
  ([#4](https://github.com/justmatias/wingate/pull/4),
  [`0b423c8`](https://github.com/justmatias/wingate/commit/0b423c852e23738dc546bd1290ecdbc99e5aab06))

### Refactoring

- Give each program its own package ([#4](https://github.com/justmatias/wingate/pull/4),
  [`0b423c8`](https://github.com/justmatias/wingate/commit/0b423c852e23738dc546bd1290ecdbc99e5aab06))


## v0.0.1 (2026-12-02)

- Initial Release
