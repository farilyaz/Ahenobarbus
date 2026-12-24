# Aheno for Claude

Helps Claude find out why your Mac freezes, runs out of memory or gets hot while AI agents, builds or tests run, and work more gently.

## What it does

The plugin is one skill, written in plain text. It has no code, hooks or servers, and it installs nothing. Claude uses only tools that come with macOS:

1. **Finds the cause.** It checks free memory, swap, heat and the biggest programs, and tells you what it found.
2. **Does less at once.** It runs one heavy command at a time, with fewer workers when memory is tight.
3. **Takes turns.** Agents that use the same lock file wait for each other's builds and tests.
4. **Stays out of your way.** Long work can run with low priority, so your apps stay quick.

It never stops a program that Claude did not start. Heavy work takes longer this way, and freezes become less likely, not impossible.

## Try it

- "My Mac hangs when I run several agents. What is using all the memory?"
- "Why is my Mac so hot while the tests run?"
- "Run the full test suite, but keep my Mac usable."

## Good to know

- macOS only.
- It collects nothing and sends nothing. The only file it makes is an empty lock file, `~/.heavy-work.lock`, which you can delete at any time.

## The aheno app

The author also makes [aheno](https://github.com/farilyaz/ahenobarbus), a separate open source command-line tool that does this all the time and for every agent. This plugin does not install, run or need it.

Questions and problems: https://github.com/farilyaz/ahenobarbus/issues
