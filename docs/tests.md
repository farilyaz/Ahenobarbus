# How ahenobarbus was tested

Every number here comes from one 8 GB MacBook Air (M2, no fan). Most are single runs, some with pretend agents, and each part says so. The scripts are in this repository, so you can measure your own Mac. The [README](../README.md) has the short version.

## Overload

We overloaded an 8 GB MacBook Air on purpose: a new agent every 2 seconds, each with a job growing to 400 MB, and all protection at its default settings.

| 14 agents | Longest hang | Least memory free |
| --- | --- | --- |
| without | **10.4 s**, then we stopped it | 10% |
| safe mode | **0.02 s** | 26% |
| strict mode | **0.04 s** | 26% |

A hang is how long the Mac took to start a tiny program, normally 7 ms. One run each, with pretend agents, real memory and real heat. Paused jobs can wait for a minute or more. Strict started with more memory free (58%). In another strict run, while other programs already kept the CPU full, the worst was 0.4 s. `scripts/crash.py` repeats it, at your own risk.

Then more than the Mac can hold: 24 agents that each want 500 MB, 12 GB in all. We never ran this one without protection, as it could take the Mac down.

| 24 agents, 12 GB wanted | Longest hang | Least memory free | Killed by macOS |
| --- | --- | --- | --- |
| safe mode, twice | **0.18 and 0.07 s** | 25 and 26% | nothing |
| strict mode, once | **0.04 s** | 27% | nothing |

Not every job finished: the test ends each one after 75 seconds.

## Smooth or not

A pretend app in front needs 3 ms of work for each frame, while six jobs are busy. `scripts/smooth.c` moves the jobs back and forth between the fast and the slower cores every 2 seconds. A frame counts as late from 8 ms.

On a Mac that was swapping because of other work, 30 windows:

| | Late frames, median | Only while swapping more than 30 MB/s (4 windows each) |
| --- | --- | --- |
| jobs anywhere | 20.8% | 54.8% |
| all six on the slower cores | **1.2%** | **1.4%** |

A few minutes later, with less swapping, 32 windows:

| Jobs left on the fast cores | Late frames, mean | Work done |
| --- | --- | --- |
| all 6 | 2.6% | 100% |
| 2 | 2.5% | 62% |
| 1 | 0.7% | 52% |
| 0 | 0.1% | 33% |

With ten jobs on a Mac that was not swapping, 0.1% of the frames were late without any help. That is why ahenobarbus steps in only when a full Mac also struggles. We have not yet measured the finished rule through a long, bad day, and only on this one Mac.

## CPU in strict mode

Two agents with 8 busy workers each kept the CPU above 90% for 97% of the time. In strict mode it was 10 to 15%: mostly the first second, before the jobs are noticed, and short spikes from other programs.

## Heat

Two agents ran 4 busy workers each for 80 seconds, on a Mac that was already warm from other work:

| | Heat | Power of the workers | Work done |
| --- | --- | --- | --- |
| without | warm, then **hot** | 12.7 W, until macOS throttled it to 2.2 W | 1,212,026 |
| safe mode | hot, then **warm** | 0.5 W | 234,098 |

Cooling costs speed: a fifth of the work got done in that time. One run each, `scripts/ease.py` repeats it.

## Real agents

Four real Claude Code agents, each asked to build and test its own copy of this project at the same moment, on an 8 GB MacBook Air with default settings. Two rounds each:

| Four real agents | Compilers at once | Peak build memory | All done in |
| --- | --- | --- | --- |
| without | 19 and 31 | 1972 and 2723 MB | 28 and 105 s |
| with | **10 and 16** | **1174 and 1540 MB** | 51 and 51 s |

The Mac was busier with other work at the start of the 105 s round. All builds and tests passed.

## Growing jobs

Six pretend agents with jobs that keep growing, on the same Mac, with real memory and CPU use. To keep the test safe, "out of memory" was set just below what was free:

| Six agents, each with a growing job | Peak memory | Finished | Time |
| --- | --- | --- | --- |
| without | 1253 MB | 6 of 6 | 19 s |
| with | **424 to 900 MB** | 6 of 6 | 64 to 79 s |

## Taking turns

Real Claude Code sessions, and real Codex programs, that ran `make` together took turns without overlapping. With five busy agents and memory getting tight, the alert came first, then the newest agent job was paused, then a local build, then an allowed app. All of them finished. You trade speed for a Mac that keeps room to breathe. Measure yours with `scripts/swarm.py` and `scripts/compare.py`.

## Not proven

- We never crashed a Mac without protection to compare, so we cannot say that it prevents every crash.
- The heat test started on a warm Mac. Staying cool from the start is only tested with made-up readings.
- Some numbers are from slightly older versions. The automatic tests also pass on an Intel Mac, but none of these measurements was made on one, or on a Mac with a fan or more memory.
