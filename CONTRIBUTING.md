# Contributing

## Set up

You need Windows, Git and [uv](https://docs.astral.sh/uv/).

```bash
uv sync --all-groups
uv run pre-commit install
```

The second command turns on the checks that run at each commit.

## Make a change

1. Create a branch. The commit checks refuse commits to `main`.
2. Make the change and add tests.
3. Run the checks:

    ```bash
    uv run poe lint
    uv run poe test
    ```

4. Open a pull request to `main`. Its title must follow [Conventional Commits](https://www.conventionalcommits.org/), such as `fix: handle empty input`.

## Where the code is

| Folder | What it holds |
|---|---|
| `wingate/core` | What the programs share: settings, logs and every call to Windows |
| `wingate/runner` | `wingate`: the queue, and running a command |
| `wingate/hook` | `wingate-hook`: deciding which commands to queue |
| `wingate/guard` | `wingate-guard`: watching memory |
| `wingate/installer` | What `install.ps1` uses to edit an agent's settings |

The other folders may import from `core`, but not from each other. `tests` has the same folders.

## Versions

Merging to `main` sets the new version and updates the changelog. Never change the version by hand.

| Type of change | While the version is 0.x |
|---|---|
| `feat`, or a breaking change (`!`) | 0.1.2 becomes 0.2.0 |
| Anything else | 0.1.2 becomes 0.1.3 |
