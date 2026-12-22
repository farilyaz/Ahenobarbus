# How Ahenobarbus works

The short version is in the [README](../README.md). Every setting is in `aheno help options`.

## When it steps in

On a small Mac, macOS can report a memory "warning" while everything feels fine, so that warning alone is ignored. Ahenobarbus waits for a real sign:

| Sign | What it does |
| --- | --- |
| macOS reports warm or hot | Moves the newest busy jobs to the slower, cooler cores |
| Still hot after that | Pauses the newest one |
| 15% or less of memory is free | Pauses the newest job |
| Swap grows by 768 MB in about 10 seconds | Pauses the newest job |
| macOS reports critical memory pressure | Pauses the newest job |

It takes one step at a time, and undoes it once things have been calm for 10 seconds.

## What it will and won't touch

It slows or pauses only heavy work that an agent started through a shell or installed as a background service, or that you started with `aheno run`.

It never touches:

- the agents themselves, so their connections stay open
- your own apps, or commands you ran yourself
- MCP servers, dev servers and databases it recognizes
- jobs that another tool has already paused
- the oldest heavy job, so work always moves forward

Nothing is ever killed. A paused job continues exactly where it stopped. No job is held back for more than 90 seconds at once, unless you change that.

**If Ahenobarbus crashes, your jobs resume.** A small helper process watches the guard. If the guard dies, even from `kill -9`, the helper undoes everything. The tests check this.

## Reading the dashboard

The part of the CPU bar over your cap turns red, water rises as memory fills, and the fuse burns towards the bomb as your Mac heats up. Every job is a train: more CPU makes it longer, slowed ones crawl, and paused ones stand still. A job's CPU is its share of the whole Mac. Jobs with the same name are joined, as in `runner.py ×5`.

## Agents

`aheno check` answers `go`, `careful` (it is hot, or memory is getting low) or `wait` (memory is almost out). The exit code is 0 for the first two and 75 for `wait`. With `--json` it also gives the reason, free memory, heat, and every process being held back.

If a job started with `aheno run` is paused, the agent sees `aheno: paused to protect this Mac` and is told not to kill or restart it. A paused job that was started any other way gets no message.

`aheno setup` can add the rules to the instruction files of Gemini CLI and OpenCode. It always shows you which files it will change. `aheno help agents` prints them.

**You decide what runs in the background.** `aheno setup` and `aheno install` refuse to run without a terminal, which is how agents normally run commands. An agent can recommend them, but you turn them on. This prevents accidents; it is not a security barrier.

## Taking turns

`aheno setup` adds a hook to Claude Code (`~/.claude/settings.json`) and Codex (`~/.codex/hooks.json`). The agent then runs `aheno hook` before each shell command:

- Light commands go straight through.
- Builds, tests, linters, type checks and training scripts wait until there is room. The command itself is never changed, and your permission rules still apply.
- Waiting does not use up the command's own time limit, and the agent is told why it waited.
- After 5 minutes the command starts anyway. If the hook ever fails, the command also just runs.

A calm Mac runs one heavy job per 8 GB of memory or per 4 cores, whichever is more. A strained one runs one per 8 GB. Waiting commands show up in `aheno top`.

Codex asks you to approve the hook once, with `/hooks`. Heavy commands are recognized by name, so an unusual build script is not held back at the start. The guard can still slow or pause it.

Waiting makes the whole batch take longer. `scripts/compare.py` measures both sides with four small real jobs.

By default `aheno run` allows one heavy job at a time for every 8 GB of memory. Change it with `--slots`.

## Notifications

You hear about four things: CPU over your cap for about 10 seconds, overheating, low memory, and a paused job. Each kind comes at most once every 5 minutes. The CPU cap only notifies, because a healthy build may use the whole CPU.

```sh
aheno notify                  # try one
aheno install --cpu-cap 85    # the default is 75
aheno install --no-notify     # stay silent
```

## Limits

- Pausing stops a job from growing. It does not hand its memory back at once; macOS moves it out as needed.
- On a very busy Mac, a slowed job can almost stop.
- An agent may give up on a command that is held back past the agent's own time limit.
- It cannot help when apps outside its reach, such as a browser, use all the memory.
- It recognizes Claude Code, Codex, Cursor's CLI, Gemini CLI, OpenCode, Aider, Goose and Amp by process name. An agent that runs under another name is missed.
- macOS only for now.

## Develop

```sh
cargo test
```

The tests rehearse emergencies with made-up readings and `sleep` commands, so they never strain your Mac. To try the guard on real memory with small, capped dummy jobs:

```sh
cargo build --release && scripts/trial.py
```

To watch the real guard hold back three small real jobs, and nothing else, for about a minute:

```sh
cargo build --release && scripts/live.py
```

`src/policy.rs` holds the decisions, `src/jobs.rs` finds the work, `src/guard.rs` acts on them, `src/login.rs` starts it at login, `src/alert.rs` notifies, `src/ui.rs` and `src/bars.rs` draw the dashboard, `src/keeper.rs` is the safety net, `src/balance.rs` makes agents' heavy commands wait for room, `src/connect.rs` connects it to agents, `src/queue.rs` handles `aheno run`, `src/check.rs` answers agents, `src/setup.rs` asks you what to turn on, and `src/mac.rs` talks to macOS.
