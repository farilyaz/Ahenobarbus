# Ahenobarbus

**Run many AI agents without freezing your Mac.**

[![CI](https://github.com/farilyaz/Ahenobarbus/actions/workflows/ci.yml/badge.svg)](https://github.com/farilyaz/Ahenobarbus/actions/workflows/ci.yml)
[![MIT license](https://img.shields.io/badge/license-MIT-lightgrey)](LICENSE)

![The live dashboard as a Mac heats up: the newest jobs are slowed, one is paused, and everything resumes when it cools down](assets/demo.gif)

<sub>Recorded with `aheno demo`, which uses made-up data.</sub>

Five agents start five test suites at once. Memory runs out, the Mac gets hot, and everything stops responding. Ahenobarbus slows the newest jobs when your Mac gets hot, and pauses them when memory runs out. The oldest job always runs at full speed.

> Early version. It is tested, but nobody has yet shown that it prevents a real freeze. If you try it on a Mac that often freezes, [tell me what happened](https://github.com/farilyaz/Ahenobarbus/issues).

## Install

Download it, for Apple silicon and Intel:

```sh
mkdir -p ~/.local/bin
curl -fsSL https://github.com/farilyaz/Ahenobarbus/releases/latest/download/aheno-macos.tar.gz | tar xz -C ~/.local/bin aheno
```

If your shell then cannot find `aheno`, add `~/.local/bin` to your `PATH`.

Or build it yourself with [Rust](https://rustup.rs):

```sh
cargo install --git https://github.com/farilyaz/Ahenobarbus
```

The command is `aheno`. It needs no admin password or account, and never connects to the internet.

**Start here:** run `aheno setup` in your terminal. It asks whether to protect your Mac or only watch it, and whether to tell your agents about it. `aheno uninstall` undoes both.

> `aheno setup` and `aheno check` are newer than the download above. Until the next release, build it yourself to get them.

## For agents

An agent can ask whether there is room before it starts something heavy:

```console
$ aheno check
go: fine. Start heavy work with: aheno run <command>
```

| Answer | When | Exit code |
| --- | --- | --- |
| `go` | the Mac is fine | 0 |
| `careful` | it is hot, or memory is getting low | 0 |
| `wait` | memory is almost out | 75 |

`aheno check --json` gives the same answer with the reason, free memory, heat, and every process being held back.

If a job started with `aheno run` is paused, the agent sees `aheno: paused to protect this Mac` and is told not to kill or restart it. A paused job that was started any other way gets no message.

`aheno setup` can add these rules to the instruction files of Claude Code, Codex, Gemini CLI and OpenCode. It shows you which files first. `aheno help agents` prints them.

**You decide what runs in the background.** `aheno setup` and `aheno install` refuse to run without a terminal, which is how agents normally run commands. An agent can recommend them, but you turn them on. This prevents accidents; it is not a security barrier.

## Use

**See how your Mac is doing**

```sh
aheno          # once
aheno top      # live
```

The part of the CPU bar over your cap turns red, water rises as memory fills, and the fuse burns towards the bomb as your Mac heats up. Every job is a train: more CPU makes it longer, slowed ones crawl, and paused ones stand still. A job's CPU is its share of the whole Mac. Jobs with the same name are joined, as in `runner.py ×5`.

**Protect it while agents work**

```sh
aheno guard             # only says what it would do
aheno guard --enforce   # really does it
aheno log               # what it did, and why
```

**Get a notification when it matters**

You hear about four things: CPU over your cap for about 10 seconds, overheating, low memory, and a paused job. Each kind comes at most once every 5 minutes. The CPU cap only notifies, because a healthy build may use the whole CPU.

```sh
aheno notify                  # try one
aheno install --cpu-cap 85    # the default is 75
aheno install --no-notify     # stay silent
```

**Keep it on after every login**

```sh
aheno install           # add --watch to only log, never act
aheno uninstall
```

**Make heavy commands take turns**

```sh
aheno run cargo test
```

By default one heavy job runs at a time for every 8 GB of memory.

**Find forgotten processes**, including background services your agents installed

```sh
aheno leftovers         # lists them, never kills them
```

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

`src/policy.rs` holds the decisions, `src/jobs.rs` finds the work, `src/guard.rs` acts on them, `src/login.rs` starts it at login, `src/alert.rs` notifies, `src/ui.rs` and `src/bars.rs` draw the dashboard, `src/keeper.rs` is the safety net, `src/queue.rs` handles turns, `src/check.rs` answers agents, `src/setup.rs` asks you what to turn on, and `src/mac.rs` talks to macOS.

## The name

Ahenobarbus means "bronze beard". It was the family name of the emperor Nero, who is said to have played music while Rome burned. This one watches the heat.

## License

[MIT](LICENSE)
