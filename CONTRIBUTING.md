# Contributing

## Set up

You need Windows, Git, [Rust](https://rustup.rs) and [uv](https://docs.astral.sh/uv/), which runs pre-commit.

```bash
uvx pre-commit install
```

This turns on the checks that run at each commit.

## Make a change

1. Create a branch. The commit checks refuse commits to `main`.
2. Make the change and add tests.
3. Run the checks:

    ```bash
    uvx pre-commit run --all-files
    cargo clippy --all-targets
    cargo test
    ```

4. Open a pull request to `main`. Its title must follow [Conventional Commits](https://www.conventionalcommits.org/), such as `fix: handle empty input`.

## Where the code is

| Folder | What it holds |
|---|---|
| `src/shared` | What the programs share: settings, logs and every call to Windows |
| `src/runner` | `wingate`: the queue, and running a command |
| `src/hook` | `wingate-hook`: deciding which commands to queue |
| `src/guard` | `wingate-guard`: watching memory |
| `src/installer.rs` | `wingate-setup`: what the install scripts use to edit settings files |
| `src/bin` | One small file for each program |

The other folders may use `shared`, but not each other. `tests` has one file for each folder. `wingate-guardw` is the guard without a window, for the login task.

## Versions

Merging to `main` sets the new version, updates the changelog and publishes a release. Never change the version by hand.

| Type of change | While the version is 0.x |
|---|---|
| `feat`, or a breaking change (`!`) | 0.1.2 becomes 0.2.0 |
| Anything else | 0.1.2 becomes 0.1.3 |
