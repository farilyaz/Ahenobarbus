---
name: busy-mac
description: Find out why a Mac freezes, runs out of memory or gets hot while AI agents, builds or tests run, and do heavy work more gently. Use when the user says their Mac hangs, lags or overheats during builds, tests or work with several agents, or when your own builds and tests slow this Mac down.
---

# Work gently on a busy Mac

Use only what already comes with macOS. If this is not a Mac, stop here.

## 1. Look before you change anything

Read these four things first. Reading them changes nothing.

- **Free memory**, as a percentage. Under 25 is tight. Under 10 is close to freezing.
- **Swap**, which is memory that was moved to the disk. A lot of it makes a Mac slow.
- **Heat**, meaning whether macOS reports that it is slowing the Mac down because it is hot.
- **The biggest programs**, by memory and by processor use.

Tell the user in one or two sentences what the cause is, with the numbers.

- **One program uses most of the memory:** suggest closing or restarting that one.
- **Many builds or tests at once:** go on with step 2.
- **Nothing stands out:** say so. Do not guess.

Never stop a program or a job that you did not start. Name it, and let the user decide.

## 2. Do less at the same time

- Do one heavy job at a time, such as a build or a full test run, and wait until it is done.
- If memory is tight, give the job fewer workers. Most build and test tools have a setting for that. Half the number of processor cores is a good start.
- Run only the tests that matter for the change first, and the full set once at the end.

## 3. Take turns with other agents

Other agents do not know about your builds. If the user works with several at once, offer to take turns with a shared lock file: whoever holds it does heavy work, and the others wait or do something light. macOS has a tool for this that lets go of the lock when the job ends.

It works only if every agent uses the same file, so agree on its name and place with the user. Do not wait longer than five minutes without telling them.

## 4. Keep the Mac usable

Long work that is not urgent can run with background priority, which macOS supports. It takes longer, but the apps in front stay quick and the Mac stays cooler.

## 5. Check that it helped

Read the numbers from step 1 again and tell the user what changed. If they did not get better, say that too. This makes freezes less likely. It cannot rule them out.
