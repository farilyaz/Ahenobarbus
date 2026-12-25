<div align="center">

# ahenobarbus

**A load balancer for AI agents on your Mac.**

Does your Mac lag, freeze or overheat with several Claude Code or Codex agents? This command-line tool puts what you are using first.

[aheno.xyz](https://aheno.xyz) · Now in the [Claude plugin directory](https://claude.com/plugins)

[![CI](https://github.com/farilyaz/ahenobarbus/actions/workflows/ci.yml/badge.svg)](https://github.com/farilyaz/ahenobarbus/actions/workflows/ci.yml)
[![MIT license](https://img.shields.io/badge/license-MIT-lightgrey)](LICENSE)

<img src="assets/load-balancer.webp" width="640" alt="An animation of the idea: six agents send all their jobs to the CPU cores at once, and the Mac freezes. Then aheno collects the jobs in a ring and sends them out one by one, and two cores stay free for you">

</div>

Every agent starts its own builds, tests and scripts, and none of them knows about the others. ahenobarbus is a free macOS CLI that makes them share. The command is `aheno`:

- **You first.** When your Mac struggles while you use it, agents' jobs make room on the fast cores for your browser and apps. They get full speed back when there is room, or when you leave.
- **Fair shares.** When several agents fill the Mac while you use it, it aims to keep 20% of the CPU free and divides the rest. The greedy one gives way, not the small one.
- **Wait.** Heavy commands stand in line until there is room.
- **Ease.** Long loads move to the cooler cores, one job at a time, before your Mac gets hot.
- **Pause.** If memory runs out, or macOS keeps moving it to the disk, the newest agent jobs pause, and your own builds only after them. They continue where they stopped.

Nothing is ever killed.

## Install

```sh
curl -fsSL https://github.com/farilyaz/ahenobarbus/releases/latest/download/install.sh | sh
```

That is one 0.3 MB download, about a second, and one question. Then close the terminal and forget about it: it works in the background, starts at login, and takes less than 1% of one core. Or use Homebrew, then run `aheno setup`:

```sh
brew install farilyaz/tap/aheno
```

### Or let your agent do it

Tell it:

> My Mac freezes when my agents work. Install github.com/farilyaz/ahenobarbus and set it up.

It installs aheno and runs `aheno setup`. Your Mac then asks you for one click, and it watches from then on, also when no agent is looking. In Claude Code you can add the skill for this, so it knows what to do when your Mac struggles:

```
/plugin install aheno --marketplace farilyaz/ahenobarbus
```

There is also a smaller plugin, **Aheno**, in the [Claude plugin directory](https://claude.com/plugins), for Claude Code, Cowork and the Claude apps. It helps Claude find out why your Mac struggles and work more gently, with only what comes with macOS. It does not install the `aheno` tool.

`aheno setup` also connects Claude Code and Codex, so that their heavy commands take turns. No account and no admin password, and it only goes online when you run `aheno update`. `aheno uninstall` undoes everything.

## Use

```sh
aheno              # how your Mac is doing, live
aheno status       # the same, printed once
aheno log          # what it held back, and why. --today sums it up
aheno mode strict  # extra careful: one heavy job at a time
```

Agents and scripts can ask too:

```sh
aheno check        # is there room? go, careful or wait
aheno status --json
aheno run <cmd>    # run something heavy when it is its turn
```

## Does it work?

14 pretend agents, each with a job growing to 400 MB, on an 8 GB MacBook Air:

| | Longest hang | Least memory free |
| --- | --- | --- |
| without | **10.4 s** | 10% |
| with | **0.02 s** | 26% |

One run each. And while memory kept moving to the disk, a pretend app in front was late with 55% of its frames, and with 1% once the jobs moved to the slower cores (medians of 4 short windows each). You trade speed for a Mac that stays usable: held-back jobs take longer. It is early, and we cannot promise that it prevents every crash. [All tests, and what is not proven](docs/tests.md)

## More

[Website](https://aheno.xyz) · [How it works](docs/details.md) · [Changelog](CHANGELOG.md) · [Issues](https://github.com/farilyaz/ahenobarbus/issues) · [MIT license](LICENSE)

**Tried it?** `aheno log --share` prints how it went, without any names. [Tell me](https://github.com/farilyaz/ahenobarbus/issues/new?template=how-it-went.yml), also if it did not help.

<sub>Named after the "bronze beards", the family of Nero, who is said to have played music while Rome burned. This one watches the heat.</sub>
