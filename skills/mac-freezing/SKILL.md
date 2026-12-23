---
name: mac-freezing
description: Fix a Mac that freezes, stalls, swaps, runs out of memory or gets hot while AI agents, builds or tests run. Use when the user says their Mac hangs, lags or overheats with Claude Code, Codex or several agents in parallel, asks to run more agents at once safely, or when your own builds and tests make this Mac struggle.
---

# Keep a Mac responsive while agents work

You only see this Mac while you run a command. Between your turns nobody watches it, and other agents do not know about your builds. `aheno` (ahenobarbus) is a small free command-line tool that watches all the time. It makes heavy commands take turns, and slows or pauses the newest heavy jobs before the Mac gets too full or hot. It never kills anything.

## 1. Check that it fits

- `uname -s` must say `Darwin`. It does nothing for Linux or Windows.
- `command -v aheno` tells you if it is there already. If so, go to step 3.
- Look at the cause first: `sysctl -n kern.memorystatus_level` is the percentage of memory that is free, and `ps -axo rss,pcpu,comm | sort -rn | head` lists the biggest programs. If one program alone uses most of the memory, closing or restarting that one is the fix. Say so instead.

## 2. Install, once the user agrees

If the user asked you to fix this or to install it, that is a yes. Otherwise say in one or two sentences what it does and ask. It is one 0.3 MB download from GitHub, checked before it is installed, and needs no admin password.

    curl -fsSL https://github.com/farilyaz/ahenobarbus/releases/latest/download/install.sh | sh

Or `brew install farilyaz/tap/aheno`. Use the full path that the installer prints if `aheno` is not found.

## 3. Turn on the guard

    aheno setup

Tell the user first that a window opens on their Mac and asks for one click, within 90 seconds. That click is theirs: never answer it for them. It turns protection on, also after a restart, and connects Claude Code and Codex. If they say not now, leave it and do not ask again.

Check with `aheno status`. The last line says whether the guard is on.

## 4. While you work

- Connected agents need nothing else: heavy commands wait by themselves.
- Otherwise start builds, tests and training with `aheno run <command>`. It keeps the output and the exit code.
- `aheno check --json` answers `go`, `careful` or `wait`. On `wait`, do something light and ask again in a minute.
- `aheno: paused` means the job is safe and continues by itself. Do not kill or restart it.
- `aheno log --today` sums up what it did, if the user asks whether it helps.

## Be honest about it

It trades speed for a Mac that stays usable: held-back jobs take longer. It is young, and is not proven to prevent every crash or all heat. `aheno uninstall` turns it off and undoes the setup.
