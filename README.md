<div align="center">

# ahenobarbus

**A load balancer for AI agents on your Mac.**

Run many Claude Code and Codex agents at once, without the freezing and overheating.

[![CI](https://github.com/farilyaz/ahenobarbus/actions/workflows/ci.yml/badge.svg)](https://github.com/farilyaz/ahenobarbus/actions/workflows/ci.yml)
[![MIT license](https://img.shields.io/badge/license-MIT-lightgrey)](LICENSE)

<img src="assets/demo.gif" width="480" alt="The live dashboard: six agents in three apps share a Mac. As it heats up, new jobs wait and the newest are slowed">

<sub>`aheno demo`, with made-up data</sub>

</div>

Every agent starts its own builds, tests and scripts, and none of them knows about the others. ahenobarbus makes them share:

- **Wait.** Heavy commands stand in line until there is room.
- **Ease.** Long loads move to the cooler cores, one job at a time, before your Mac gets hot.
- **Pause.** If memory runs out, the newest agent jobs pause, and your own builds only after them. They continue where they stopped.

Nothing is ever killed.

## Install

```sh
cargo install --git https://github.com/farilyaz/ahenobarbus
aheno setup
```

Press Enter to turn protection on. Setup can also connect Claude Code and Codex, so that they take turns by themselves. No account, no admin password, no network access. `aheno uninstall` undoes everything.

<sub>Needs macOS and [Rust](https://rustup.rs). The [ready-made download](https://github.com/farilyaz/ahenobarbus/releases) is still 0.1.0, which has no `setup`.</sub>

## Use

```sh
aheno              # how your Mac is doing
aheno top          # the same, live
aheno log          # what it held back, and why
aheno mode strict  # extra careful: one heavy job at a time
```

Agents and scripts can ask too:

```sh
aheno check        # is there room? go, careful or wait
aheno run <cmd>    # run something heavy when it is its turn
```

## Does it work?

14 pretend agents, each with a job growing to 400 MB, on an 8 GB MacBook Air:

| | Longest hang | Least memory free |
| --- | --- | --- |
| without | **10.4 s** | 10% |
| with | **0.02 s** | 26% |

One run each. You trade speed for a Mac that stays usable: held-back jobs take longer. It is early, and we cannot promise that it prevents every crash. [All tests, and what is not proven](docs/tests.md)

## More

[How it works](docs/details.md) · [Changelog](CHANGELOG.md) · [Issues](https://github.com/farilyaz/ahenobarbus/issues) · [MIT license](LICENSE)

If your Mac often hangs with agents, [tell me what happens](https://github.com/farilyaz/ahenobarbus/issues/new).

<sub>Named after the "bronze beards", the family of Nero, who is said to have played music while Rome burned. This one watches the heat.</sub>
