<div align="center">

# ahenobarbus

**A load balancer for AI agents on your Mac.**

Several Claude Code or Codex agents, and your Mac lags, freezes or runs hot?<br>
This small command-line tool makes them share, and keeps your Mac smooth for you.

[![CI](https://github.com/farilyaz/ahenobarbus/actions/workflows/ci.yml/badge.svg)](https://github.com/farilyaz/ahenobarbus/actions/workflows/ci.yml)
[![Latest version](https://img.shields.io/github/v/release/farilyaz/ahenobarbus?label=version&color=lightgrey)](https://github.com/farilyaz/ahenobarbus/releases/latest)
[![MIT license](https://img.shields.io/badge/license-MIT-lightgrey)](LICENSE)

<img src="assets/demo.gif" width="480" alt="The live dashboard: six agents in three apps share a Mac. As it heats up, new jobs wait and the newest are slowed">

</div>

## Install

```sh
curl -fsSL https://aheno.xyz/install.sh | sh
```

One 0.3 MB download and one question. Or with Homebrew:

```sh
brew install farilyaz/tap/aheno && aheno setup
```

Then forget about it. It works in the background, starts at login, and uses less than 1% of one core. No account, no admin password, no kernel extension. It only goes online when you run `aheno update`, and `aheno uninstall` turns everything off.

## What it does

Every agent starts its own builds, tests and scripts, and none of them knows about the others. ahenobarbus does, and takes the gentlest step that helps:

| | When | What happens |
| --- | --- | --- |
| **Full&nbsp;speed** | Your Mac is fine | Nothing. Jobs may use all of the CPU |
| **Wait** | Enough heavy jobs are running | Claude Code's and Codex's next build or test waits for its turn |
| **Slow&nbsp;down** | It gets hot, memory gets tight, or your apps need room | Agents' jobs move to the slower, cooler cores, usually the newest first. On a hot Mac, jobs that still heat it, such as training on the graphics chip, rest for a few seconds in between |
| **Pause** | Urgent: memory is almost gone, for example | The newest jobs stop for a moment, then continue where they were |

- **Nothing is ever killed.** Jobs get their full speed back when the trouble is over.
- **You come first.** The app you are using gets the fast cores, and agents get them back when you leave.
- **It is fair.** When several agents fill your Mac, the greedy one gives way, not the small one.
- **It is quiet.** You only get a notification when your Mac needs you, such as when storage is almost full.
- **It lets go.** If ahenobarbus itself crashes, a small helper gives every job its full speed back.

## For agents

An agent can ask what is wrong, what is being done about it, and what to do next:

```console
$ aheno check
careful: the Mac is overheating. Start one heavy job at a time, with: aheno run <command>
handling: aheno slowed 2 jobs. They continue by themselves, so do not kill or restart them.
  slowed for 79 s: train.py (pid 2992): the Mac is overheating
  slowed for 12 s: cargo (pid 31019, started by you): the Mac is overheating
```

"You" is the agent that asks, so it knows why its build is slow and does not start it again. The exit code is 0 to go ahead and 75 to wait, and `--json` gives the same to scripts.

`aheno setup` connects Claude Code and Codex, so their heavy commands take turns by themselves. It gives Gemini CLI and OpenCode short instructions.

**Your agent can install it too.** Tell it:

> My Mac freezes when my agents work. Install github.com/farilyaz/ahenobarbus and set it up.

Your Mac then asks you for one click, because only a person should turn this on. In Claude Code, this skill tells it what to do when your Mac struggles:

```
/plugin install aheno --marketplace farilyaz/ahenobarbus
```

<sub>The smaller **Aheno** plugin in the [Claude plugin directory](https://claude.com/plugins) also works in Cowork and the Claude apps. It helps Claude find out why your Mac struggles, but does not install this tool.</sub>

## Commands

You need none of these day to day.

```sh
aheno              # how your Mac is doing, live
aheno log          # what it did, and why. --today sums it up
aheno check        # for agents: is there room, and what is going on?
aheno run <cmd>    # run something heavy when it is its turn
aheno mode strict  # extra careful: one heavy job at a time
aheno update       # get the newest version
```

## Does it work?

14 pretend agents, each with a job growing to 400 MB, on an 8 GB MacBook Air:

| | Longest hang | Least memory free |
| --- | --- | --- |
| without | **10.4 s** | 10% |
| with | **0.02 s** | 26% |

That is one run each, on one Mac. [All tests, and what is not proven](docs/tests.md)

**What it cannot do:** slowed jobs take longer, and it cannot help when your browser or another app uses all the memory. It is still early, and we cannot promise that it prevents every crash. On Intel Macs, which have no slower cores, busy jobs rest for a few seconds in between when it gets warm. macOS only.

## More

[Website](https://aheno.xyz) · [How it works](docs/details.md) · [Changelog](CHANGELOG.md) · [Issues](https://github.com/farilyaz/ahenobarbus/issues)

**Tried it?** `aheno log --share` prints how it went, without any names. [Tell me](https://github.com/farilyaz/ahenobarbus/issues/new?template=how-it-went.yml), also if it did not help.

<sub>Named after the "bronze beards", the family of Nero, who is said to have played music while Rome burned. This one watches the heat.</sub>
