<div align="center">

# Ahenobarbus

**A load balancer for AI agents on your Mac.**

It helps keep a swarm of local agents from hanging or crashing your Mac.

[![CI](https://github.com/farilyaz/Ahenobarbus/actions/workflows/ci.yml/badge.svg)](https://github.com/farilyaz/Ahenobarbus/actions/workflows/ci.yml)
[![MIT license](https://img.shields.io/badge/license-MIT-lightgrey)](LICENSE)

![The live dashboard: three agents in the Claude app and two in the Codex app share a Mac. As it heats up, new jobs wait, the newest are slowed and one is paused](assets/demo.gif)

<sub>`aheno demo`, with made-up data</sub>

</div>

Does your Mac freeze, overheat or run out of memory when you run several Claude Code or Codex agents? Every agent starts its own builds, tests and scripts, and none of them knows about the others.

Ahenobarbus shares the machine between them, one step at a time:

1. **Wait.** A heavy command starts only when there is room. The others stand in line.
2. **Ease.** When the fast cores are busy for long, jobs move to the cooler, slower cores one at a time, before your Mac gets hot. They come back one at a time too.
3. **Pause.** If memory runs out, the newest agent jobs pause first. Your own builds, and apps you allow, come last.
4. **Tell you.** You get an alert when too many agents work at once, or when only you can help, with the app to close.

When things are calm, everything carries on where it stopped. The oldest agent job always keeps going. Nothing is ever killed.

## Two modes

| | Safe (default) | Strict |
| --- | --- | --- |
| **Steps in** | when a load lasts too long for your Mac. It learns how much that is | long before that |
| **New heavy commands** | wait for room, then start | one at a time, only while the Mac is calm. Otherwise refused, with a reason |
| **Agent jobs** | full speed in bursts, eased one by one when it lasts | always on the efficient cores |
| **CPU** | alerts you above 75% | pauses agent jobs from 85%, to bring it back under 90% |
| **Heat** | moves jobs to the cooler cores, then pauses all but one | pauses all of them as soon as it gets warm |

Switch any time with `aheno mode strict` or `aheno mode safe`. Strict is slower, and it can only hold back agents, builds and scripts: if your own apps use all of the CPU, it pauses every job and leaves your apps alone.

## Does it work?

We overloaded an 8 GB MacBook Air on purpose: a new agent every 2 seconds, each with a job growing to 400 MB, and all protection at its default settings.

| 14 agents | Longest hang | Least memory free |
| --- | --- | --- |
| without | **10.4 s**, then we stopped it | 10% |
| safe mode | **0.02 s** | 26% |
| strict mode | **0.04 s** | 26% |

A hang is how long the Mac took to start a tiny program, normally 7 ms. One run each, with pretend agents, real memory and real heat. Paused jobs can wait for a minute or more. Strict started with more memory free (58%). In another strict run, while other programs already kept the CPU full, the worst was 0.4 s. `scripts/crash.py` repeats it, at your own risk.

Then more than the Mac can hold: 24 agents that each want 500 MB, 12 GB in all. We never ran this one without protection, as it could take the Mac down.

| 24 agents, 12 GB wanted | Longest hang | Least memory free | Killed by macOS |
| --- | --- | --- | --- |
| safe mode, twice | **0.18 and 0.07 s** | 25 and 26% | nothing |
| strict mode, once | **0.04 s** | 27% | nothing |

Not every job finished: the test ends each one after 75 seconds.

Two agents with 8 busy workers each kept the CPU above 90% for 97% of the time. In strict mode it was 10 to 15%: mostly the first second, before the jobs are noticed, and short spikes from other programs.

Heat, with two agents running 4 busy workers each for 80 seconds on the same fanless Mac, which was already warm from other work:

| | Heat | Power of the workers | Work done |
| --- | --- | --- | --- |
| without | warm, then **hot** | 12.7 W, until macOS throttled it to 2.2 W | 1,212,026 |
| safe mode | hot, then **warm** | 0.5 W | 234,098 |

Cooling costs speed: a fifth of the work got done in that time. One run each, `scripts/ease.py` repeats it.

Four real Claude Code agents, each asked to build and test its own copy of this project at the same moment, on an 8 GB MacBook Air with default settings. Two rounds each:

| Four real agents | Compilers at once | Peak build memory | All done in |
| --- | --- | --- | --- |
| without | 19 and 31 | 1972 and 2723 MB | 28 and 105 s |
| with | **10 and 16** | **1174 and 1540 MB** | 51 and 51 s |

The Mac was busier with other work at the start of the 105 s round. All builds and tests passed.

And six pretend agents with jobs that keep growing, on the same Mac, with real memory and CPU use. To keep the test safe, "out of memory" was set just below what was free:

| Six agents, each with a growing job | Peak memory | Finished | Time |
| --- | --- | --- | --- |
| without | 1253 MB | 6 of 6 | 19 s |
| with | **424 to 900 MB** | 6 of 6 | 64 to 79 s |

Real Claude Code sessions, and real Codex programs, that ran `make` together took turns without overlapping. With five busy agents and memory getting tight, the alert came first, then the newest agent job was paused, then a local build, then an allowed app. All of them finished. You trade speed for a Mac that keeps room to breathe. Measure yours with `scripts/swarm.py` and `scripts/compare.py`.

## Install

```sh
cargo install --git https://github.com/farilyaz/Ahenobarbus
aheno setup
```

Press Enter in setup to turn protection on. It can also only watch, and it connects Claude Code and Codex. `aheno uninstall` undoes it. There is no account, no admin password and no network access.

<sub>Needs [Rust](https://rustup.rs). The [ready-made download](https://github.com/farilyaz/Ahenobarbus/releases) is still 0.1.0, which has no `setup` or `check`.</sub>

## For you

```sh
aheno              # how your Mac is doing
aheno top          # live: every app, its agents and their jobs
aheno log          # what it held back, and why
aheno mode strict  # hold back long before your Mac struggles
aheno apps         # let an app be paused as a last resort
aheno leftovers    # processes your agents forgot
```

## For your agents

Once connected, Claude Code and Codex need nothing else: their heavy commands take turns by themselves. Any agent or script can also ask:

```sh
aheno check        # is there room? go, careful or wait
aheno run <cmd>    # run something heavy when it is its turn
```

Setup can teach this to Gemini CLI and OpenCode. Turning protection on is always left to you.

## Status

Early, and macOS only. Waiting, slowing, pausing and recovery are tested, even when the guard itself crashes. In our overload test it prevented a 10-second hang. It also kept an 8 GB Mac usable while agents asked for 12 GB. We have not crashed a Mac without it to compare, so we cannot say it prevents every crash. If your Mac often hangs, [try it and tell me what happens](https://github.com/farilyaz/Ahenobarbus/issues).

[How it works, and its limits](docs/details.md) · [Changelog](CHANGELOG.md) · [MIT license](LICENSE)

<sub>Ahenobarbus, "bronze beard", was the family name of Nero, who is said to have played music while Rome burned. This one watches the heat.</sub>
