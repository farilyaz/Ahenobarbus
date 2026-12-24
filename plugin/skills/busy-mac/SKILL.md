---
name: busy-mac
description: Find out why a Mac freezes, swaps, runs out of memory or gets hot while AI agents, builds or tests run, and run heavy commands more gently. Use when the user says their Mac hangs, lags or overheats during builds, tests or work with several agents, or when your own builds and tests make this Mac struggle.
---

# Work gently on a busy Mac

Uses only tools that come with macOS. Nothing gets installed.

## 1. Look before you change anything

- `uname -s` must say `Darwin`. If not, stop here.
- `sysctl -n kern.memorystatus_level` is the percentage of memory that is free. Under 25 is tight, under 10 is close to freezing.
- `sysctl -n vm.swapusage` shows how much memory was moved to the disk. A lot of it makes a Mac slow.
- `pmset -g therm` shows whether the Mac slows itself down because of heat.
- `ps -axo rss,pcpu,comm | sort -rn | head -15` lists the biggest programs. The first column is memory in KB.

Tell the user in one or two sentences what the cause is, with the numbers.

- **One program uses most of the memory:** suggest closing or restarting that one.
- **Many builds or tests at once:** go on with step 2.
- **Nothing stands out:** say so. Do not guess.

Never stop a program or a job that you did not start. Name it, and let the user decide.

## 2. Do less at the same time

Start one heavy command at a time, and wait until it is done. If memory is tight, also give it fewer workers. For most tools, half the number of cores (`sysctl -n hw.ncpu`) is a good start:

| Tool | Option |
| --- | --- |
| cargo, make | `-j 4` |
| jest, vitest | `--maxWorkers=4` |
| playwright | `--workers=2` |
| pytest with xdist | `-n 4` |

Run only the tests that matter for the change first, and the full set once at the end.

## 3. Take turns with other agents

Other agents do not know about your builds. If `command -v lockf` finds it, start heavy commands like this:

    lockf -k -t 300 ~/.heavy-work.lock npm test

Only one command that uses the same file runs at a time, and the others wait. It passes on the exit code of the command. Exit code 75 usually means that it waited 5 minutes and did not start: do something light, then try again. This works only if the other agents use the same line, so offer the user a sentence for their project instructions. Do not change those files without asking.

## 4. Keep the Mac usable

For long work that is not urgent, put `taskpolicy -b` in front:

    taskpolicy -b npm run build

It then runs with low priority, on the slower cores of an Apple silicon Mac. It takes longer, but the apps in front stay quick and the Mac stays cooler.

## 5. Check that it helped

Read the numbers from step 1 again and tell the user what changed. If they did not get better, say that too. This makes freezes less likely. It cannot rule them out.
