# Aheno for Claude

Helps Claude find out why your Mac freezes, runs out of memory or gets hot while AI agents, builds or tests run, and do heavy work more gently.

## What it does

The plugin is one skill, written in plain text. Claude uses only what already comes with macOS:

1. **Finds the cause.** It checks free memory, swap, heat and the biggest programs, and tells you what it found.
2. **Does less at once.** It does one heavy job at a time, with fewer workers when memory is tight.
3. **Takes turns.** If you work with several agents, it can share a lock file with them, so that they wait for each other.
4. **Stays out of your way.** Long work can run with background priority, so your apps stay quick.

It never stops a program that Claude did not start. Heavy work takes longer this way, and freezes become less likely, not impossible.

## Try it

- "My Mac hangs when I run several agents. What is using all the memory?"
- "Why is my Mac so hot while the tests run?"
- "Run the full test suite, but keep my Mac usable."

## Good to know

- It works only on a Mac.
- It collects nothing and sends nothing.

## More

The author also makes [aheno](https://github.com/farilyaz/ahenobarbus), a separate open source tool for the same problem. This plugin works without it.

Questions and problems go to the [issues page](https://github.com/farilyaz/ahenobarbus/issues).
