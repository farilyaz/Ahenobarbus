# aheno for Claude

Helps Claude fix a Mac that freezes, runs out of memory or gets hot while several AI agents, builds or tests run.

## What it does

The plugin is one skill, written in plain text. It has no code, hooks or servers of its own. When your Mac struggles, Claude:

1. Looks for the cause: how much memory is free, and which programs are the biggest. If one program is the problem, it tells you to close that one.
2. Offers to install `aheno`, a small open source command-line tool, with Homebrew. It asks first, unless you already asked for it.
3. Runs `aheno setup`. A window opens on your Mac, and only you can answer it. If you say yes, protection starts now and at every login, and Claude Code and Codex take turns with heavy commands.

`aheno` slows or pauses heavy jobs and never kills them. Jobs that are held back take longer. It is young, and is not proven to prevent every crash.

## Install

```
/plugin install aheno --marketplace farilyaz/ahenobarbus
```

## Try it

- "My Mac hangs when I run Claude Code and Codex together. Can you fix it?"
- "Why is my Mac so hot while the tests run?"
- "I want to run four agents at once without freezing my Mac."

## Good to know

- macOS only.
- The plugin collects nothing. `aheno` keeps a small log of the jobs it slowed or paused, only on your Mac. It goes online only when you run `aheno update`.
- To undo the setup, run `aheno uninstall`. That also turns protection off.

Source and help: https://github.com/farilyaz/ahenobarbus
