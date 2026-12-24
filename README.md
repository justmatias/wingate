# Wingate

Wingate lets many AI coding agents work on one Windows PC without using up its memory. Heavy commands, such as tests and builds, wait their turn. Editing files never waits.

| Part | Job |
|---|---|
| `wingate` | Makes a heavy command wait for a free slot, then runs it. |
| `wingate-hook` | Sends heavy commands from Claude Code, Codex and Gemini CLI to `wingate`. |
| `wingate-guard` | Stops the biggest test or build process when memory is almost gone. |

## Install

You need Windows on x64. Download `wingate-windows-x64.zip` from the [latest release](https://github.com/justmatias/wingate/releases/latest), extract it, and run this in its folder:

```powershell
powershell -ExecutionPolicy Bypass -File install.ps1 -ClaudeHook -CodexHook -GeminiHook
```

| Option | Effect |
|---|---|
| `-ClaudeHook` | Add the hook to Claude Code. A backup of its settings is made first. |
| `-CodexHook` | Add the hook to Codex. A backup of its settings is made first. |
| `-GeminiHook` | Add the hook to Gemini CLI. A backup of its settings is made first. |
| `-ClaudeConfigDir <folder>` | Add the hook to one more Claude folder, such as a profile. |
| `-CodexHome <folder>` | Add the hook to one more Codex folder. |
| `-GeminiConfigDir <folder>` | Add the hook to one more Gemini CLI `.gemini` folder. |
| `-NoGuard` | Do not start the guard at login. |
| `-ProgramFolder <folder>` | Install the programs that are in this folder. |

To build the programs yourself, install [Rust](https://rustup.rs), clone this repository and run the same command there.

Then open a new terminal. For Codex, also type `/hooks` in Codex, review the Wingate hook and trust it. Codex ignores the hook until you do.

Run the same command again to update. Remove Wingate with `uninstall.ps1`. It takes the same folder options, and `-Purge` also deletes your settings and logs.

## Use

The hook does the work for you. You can also start a command yourself:

```text
wingate npx jest
wingate status
```

- **To skip the queue once:** put `WINGATE_BYPASS=1` in the command (`$env:WINGATE_BYPASS='1'` in PowerShell).
- **To skip it for a whole session:** start the agent with `WINGATE_DISABLE=1` set.
- **If the guard stops a command** because memory ran out, the agent is told. It is not a test failure. Retry later. A command that you started with `wingate` ends with exit code 75.
- **To see what the guard would stop:** `wingate-guard --once`.
- **Watchers and servers never wait,** such as `jest --watch`, `nest start` or `cargo run`. They do not end by themselves, so they would keep their slot forever. A command that also starts one, such as `npm run build && npm start`, does not wait either: the agent is told to split it.

## Settings

They are in `%USERPROFILE%\.wingate\config.json` and apply at once. Set `WINGATE_HOME` before installing to use another folder.

| Setting | Default | Meaning |
|---|---:|---|
| `slots` | 2 | Heavy commands running at once |
| `min_free` | 20 | Free RAM % needed to start |
| `min_commit_mb` | 1500 | Free commit (MB) needed to start |
| `warn_below` | 18 | Log a warning below this RAM % |
| `kill_below` | 10 | The guard acts below this RAM % |
| `kill_commit_mb` | 128 | The guard acts if free commit stays below this (MB) for 10 seconds |
| `kill_min_mb` | 200 | The guard spares a process that uses less than this (MB), counting all the processes it started |
| `poll_s` | 1 | Seconds between queue checks |
| `guard_poll_s` | 2 | Seconds between guard checks |
| `guard_dry_run` | false | The guard only logs what it would stop |

*Commit* is the memory that Windows has promised to programs. When it runs out, programs fail, even if some RAM is free.

If nothing is running, a command starts even when memory is low. Otherwise it could wait forever.

### Where the defaults come from

Measured on a PC with 16 GB of RAM and 16 logical processors. At rest, it had 21–30% of its RAM and 2.8–4.4 GB of commit free. The projects were small, so measure your own too.

| Command | Most commit used | Biggest process |
|---|---:|---:|
| `tsc` on 3,000 types, checking or building | 0.25 GB | 0.25 GB |
| `jest`, 2 workers | 0.8 GB | 0.4 GB |
| `jest`, 8 workers | 2.6 GB | 0.35 GB |
| `jest`, default workers | 4.8 GB | 0.3 GB |

`kill_commit_mb` is low, and the guard waits, because Windows usually makes the page file larger by itself. It does so only when commit is almost gone: on this PC, it added 2.3 GB when 32 MB were free.

`kill_min_mb` is just below the smallest of these. Stopping a smaller process breaks its run and frees almost nothing.

`jest` with default workers left 117 MB of commit free on the whole PC. Set `maxWorkers: 2` in your Jest settings: it ran just as fast.

## Your agent's permissions

Wingate never approves a command for you. The hook only adds a first part, which waits for a slot and does nothing else:

```text
npm test                              what the agent sends
wingate hold 3f2a91c0; npm test       what runs
```

Agents check every part of a command against their rules, so your rules work as before. The slot is free again when the whole command ends.

For Claude Code, the installer also allows `wingate hold`, so that Claude does not ask about it. **Never allow every `wingate` command.** That would allow any command at all.

In Codex's sandbox, commands wait in line as usual. They are missing from the log, and `wingate status` shows `?` or leaves them out, because the sandbox forbids writing there.

## Known limits

- Memory can run out between two guard checks.
- While Windows makes the page file larger, it may refuse memory to some programs.
- The guard stops one process at a time. If a tool starts many, it may need several rounds.
- Work handed to a Windows service or a scheduled task is not stopped with its `wingate` command.
- The queue limits how many commands run, not how big each one is.
- A command keeps its slot until all of it ends, not only its heavy part.
- The guard stops only processes that run on Node or Python, so it cannot stop a Rust build.
- Version 1 does not cover WSL, commands inside Docker, other agents' hooks or Windows on ARM.

## License

MIT. See [LICENSE](LICENSE). Based on [heavy-gate](https://github.com/LautaroAcosta/heavy-gate) by Lautaro Acosta.

To work on Wingate, see [CONTRIBUTING.md](CONTRIBUTING.md).
