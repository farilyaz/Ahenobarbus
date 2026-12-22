<div align="center">

# Ahenobarbus

**A load balancer for AI agents on your Mac.**

It helps keep a swarm of local agents from hanging or crashing your Mac.

[![CI](https://github.com/farilyaz/Ahenobarbus/actions/workflows/ci.yml/badge.svg)](https://github.com/farilyaz/Ahenobarbus/actions/workflows/ci.yml)
[![MIT license](https://img.shields.io/badge/license-MIT-lightgrey)](LICENSE)

![The live dashboard: as the Mac heats up, the newest jobs are slowed, one is paused, and everything resumes when it cools down](assets/demo.gif)

<sub>`aheno demo`, with made-up data</sub>

</div>

Every agent starts its own builds, tests and scripts, and none of them knows about the others. Together they can overheat your Mac, fill its memory and hang it.

Ahenobarbus shares the machine between them. Before an agent starts a build or a test run, the command waits until there is room. If your Mac still struggles, the newest jobs give way:

| Your Mac is | Ahenobarbus |
| --- | --- |
| fine | lets a few heavy jobs run together |
| busy or warm | starts them one at a time |
| getting hot | **slows** the newest jobs |
| running out of memory | **pauses** the newest jobs |
| calm again | brings everything back to full speed |

The oldest job always keeps going. Nothing is ever killed. Your own apps and the agents themselves are never touched.

## Does it work?

Four agents each start a 200 MB job at the same moment, on a hot 8 GB MacBook Air:

| | At once | Peak memory | All done in |
| --- | --- | --- | --- |
| without | 4 jobs | 835 MB | 11 to 16 s |
| with | 1 job | 214 MB | 25 to 30 s |

You trade some speed for a Mac that keeps room to breathe. Measure yours with `scripts/compare.py`.

## Install

```sh
cargo install --git https://github.com/farilyaz/Ahenobarbus
aheno setup
```

Setup asks whether to protect your Mac or only watch it, and connects Claude Code and Codex. `aheno uninstall` undoes it. There is no account, no admin password and no network access.

<sub>Needs [Rust](https://rustup.rs). The [ready-made download](https://github.com/farilyaz/Ahenobarbus/releases) is still 0.1.0, which has no `setup` or `check`.</sub>

## For you

```sh
aheno              # how your Mac is doing
aheno top          # the live dashboard
aheno log          # what it slowed or paused, and why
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

Early, and macOS only. Slowing, pausing and recovery are tested, even when the guard itself crashes. That it prevents a real crash is not proven yet. If your Mac often hangs, [try it and tell me what happens](https://github.com/farilyaz/Ahenobarbus/issues).

[How it works, and its limits](docs/details.md) · [Changelog](CHANGELOG.md) · [MIT license](LICENSE)

<sub>Ahenobarbus, "bronze beard", was the family name of Nero, who is said to have played music while Rome burned. This one watches the heat.</sub>
