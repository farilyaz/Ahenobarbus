# How ahenobarbus works

The short version is in the [README](../README.md). Every setting is in `aheno help options`.

## When it steps in

On a small Mac, macOS can report a memory "warning" while everything feels fine, so that warning alone is ignored. ahenobarbus waits for a real sign:

| Sign | What it does |
| --- | --- |
| The Mac is full and struggles while you are using it | Moves busy agent jobs to the slower cores at once, all but the oldest. That one follows after 4 seconds if the fast cores are still full |
| The fast cores were busy for long (about 20 seconds or more) | Moves busy agent jobs to the efficient cores, newest first, one every 5 seconds or so. Gives them back one by one after a rest |
| macOS reports extra heat | Moves every busy agent job except the oldest to the slower, cooler cores |
| macOS reports that it is hot | Moves the oldest there too. Only on Intel Macs, which have no cooler cores, or when a Mac is close to shutting down from heat, it then pauses the newest, one at a time |
| Still hot, with nothing left to hold back | Writes in the log which app uses the most CPU |
| Less than 25% of memory is free | Slows the newest busy job, so that older ones can finish and free theirs |
| 15% or less of memory is free | Pauses the newest job |
| Swap grows by 768 MB in about 10 seconds | Slows the newest big job. Pauses it only if the Mac lags |
| More than about 30 MB per second moves between memory and disk for several seconds, even if macOS says that memory is free | Slows the newest big job. Pauses it only if the Mac lags, which means it reacts more than 0.1 seconds late, twice in 10 seconds |
| macOS reports critical memory pressure | Pauses the newest job |
| More agents work at once than `--max-agents`, and CPU is over your cap | Slows the newest busy jobs |

When memory runs out it looks four times a second, otherwise once. If memory is running out it pauses half of the agent jobs at once, because a swarm can fill it within seconds. It also acts when it notices that your Mac is stalling. Otherwise it waits about 3 seconds between steps to see the effect. It undoes a step once things have been calm for 10 seconds.

### You first

An app you are looking at needs a fast core for a few milliseconds, many times a second. macOS is good at that, even with ten busy jobs. It fails when memory is short as well: then your app waits for memory and for the cores.

So while you are at the Mac, and it is full, and it struggles, agents' jobs work on the slower cores. Struggling means that memory keeps moving to the disk, that it runs out, or that aheno itself wakes up late. The jobs get everything back after 15 seconds with room, or when you have not touched the keyboard, mouse or trackpad for 5 minutes. aheno only asks macOS how long ago that was, never what you typed or clicked.

There is no kernel extension, which would need weaker security settings and could itself crash a Mac. It uses the controls that macOS gives every program, and the kernel does the rest. That also means that it cannot speed up an app. It can only keep others out of its way. Moved jobs take longer: of six busy ones, with one left on a fast core, all together got 52% of the work done. Intel Macs have no slower cores, so there it only lowers the priority of these jobs.

Jobs that nobody waits for, because their agent has ended and they have no terminal, count as agents' jobs. If memory is short they may pause for up to 7.5 minutes instead of 90 seconds, because changing turns often moves gigabytes to the disk and back.

A paused job comes back when there is room for the memory it needs back, or when its time is up. Big ones come back one after the other, 10 seconds apart. While nobody uses the Mac, one big job always keeps running, so that something finishes. While you use it and memory is short, even that one makes room. It gets a turn every 90 seconds, or every 7.5 minutes if nobody waits for it or it has run for ten minutes already, and goes on when you have been away for two minutes.

If a Mac stays hot for a minute while you use it, the slower cores also have to do less: every 15 seconds one more job rests, until it gets better or one is left.

### A fair share for every agent

When two or more agents fill the Mac while you use it, each one gets a share. It aims to keep 20% free, what your own apps use is taken off, and the rest is divided. With 20% in other apps and five busy agents that is 12% each. An agent that needs less leaves the rest to the others, and an agent may always keep one core busy.

macOS has no way to give a program a fixed percentage. So when an agent takes clearly more than its share, some of its jobs move to the slower cores, only as many as it takes. They come back when the others are done or there is room. An agent that uses less than half of an even share is never moved, unless the Mac is close to shutting down from heat. One agent alone may use the whole Mac, until that would make it warm.

### Staying cool

macOS only says that a Mac is warm once it already is. So ahenobarbus watches the fast cores, which make nearly all of the heat. Short bursts are free. If they stay busy, it eases jobs until they are not.

How much a Mac can take depends on the Mac, so it learns. It starts at 75% of the fast cores. Every time macOS reports heat it allows 20 points less, and 10 less for each half minute that lasts, down to 60%. So on a cool Mac with little to do, every job has full speed. Every 10 minutes of hard work without heat it allows 5 more, up to 100%, which means no limit. `aheno mode` shows the number. It is in `~/.aheno/budget`; delete the file to start again.

It cannot promise that your Mac never gets warm: your own apps, charging and a hot room count too, and it leaves your apps alone.

### Cooling

A program cannot make a Mac lose heat faster, only make it produce less. The efficient cores do that best. With one busy worker per core on an M2 MacBook Air, `scripts/heat.py` measured:

| | Power | Work per second | Work per joule |
| --- | --- | --- | --- |
| all cores | 13.2 and 14.1 W | 26,508 and 28,910 | 2,010 and 2,051 |
| only the efficient cores | **0.5 and 0.4 W** | 3,132 and 2,946 | **6,392 and 6,715** |

So a job there is about 9 times slower while it lasts, but does the same work with a third of the energy. This is the power of those workers as macOS counts it, not a temperature. Intel Macs have no such cores.

### Strict mode

`aheno mode strict` changes this:

- Every agent job, and every build of yours, moves to the efficient cores as soon as it is noticed. On an M2 those are 4 of 8, so such jobs together cannot fill the CPU. Intel Macs have no such cores, so there only pausing helps.
- From 85% CPU it pauses every busy agent job, even the oldest, for as long as it takes. Your own builds follow if that is not enough. They go on once CPU is below 70%.
- As soon as macOS reports any extra heat, all busy jobs pause until it is gone.
- A heavy command starts only when no other one runs, CPU is below 60%, the Mac is cool and at least 25% of memory is free. After 4 minutes without room it is refused, and the agent is told to try again later. The same goes for new subagents, after 20 seconds. `aheno run` keeps waiting.

A new job that did not wait in line can still fill the CPU for about a second before it is noticed, and your own apps always can. Agents may give up on a command that is paused for long.

### Who goes first

The order is always the same: agent jobs, newest first. Then builds and scripts you started in a terminal yourself. Then apps you allowed with `aheno apps allow <name>`, never the one in front. If memory is still short, it tells you which app to close.

While memory is almost out, a connected agent cannot start more subagents. It is told why, and to try again later.

## What it will and won't touch

It slows or pauses heavy work that an agent started through a shell or installed as a background service, or that you started with `aheno run`. When that is not enough and memory is running out, it also pauses builds and scripts you started in a terminal. Your shell may then say `suspended`; the job still continues by itself, in the background. Turn this off with `--agents-only`.

It never touches:

- the agents themselves, so their connections stay open
- your apps, unless you allowed it
- MCP servers, dev servers and databases it recognizes
- jobs that another tool has already paused
- anything you list in `~/.aheno/protect`, one name per line, such as `server.py`, with everything it started and the job that started it
- the oldest heavy job, so work always moves forward. It is never paused, only moved to the cooler cores while the Mac is hot

Nothing is ever killed. A paused job continues exactly where it stopped. No job that someone waits for is paused for more than 90 seconds at once, plus 10 for each big job that comes back before it, unless you change that or use strict mode. A slowed job that gets almost nothing done for 15 seconds, because other programs fill the slower cores, goes back to full speed for at least 30.

**If ahenobarbus crashes, your jobs resume.** A small helper process watches the guard. If the guard dies, even from `kill -9`, the helper undoes everything. The tests check this.

## Reading the dashboard

Every line is a name, a graph and a value.

- **cpu:** the last 52 readings, one per second. Old ones fade, and whatever is over your cap is red.
- **memory:** how full it is. It turns amber, then red, as it runs out.
- **heat:** empty while all is well. Then a fuse burns towards the bomb as macOS reports more heat.
- **Apps:** one square per agent. Working ones are bright and pulse, and "2 of 5 busy" says the same. An agent that waits for an answer, or for a command to finish, is not busy itself. Codex runs several agents in one program, so ahenobarbus counts its open conversation files. It never reads them.
- **Jobs:** every job is a train. More CPU makes it longer, slowed ones crawl, waiting ones stand still. The number is its share of the whole Mac. Only the five biggest are listed, and paused ones are only counted. Jobs that use little CPU and memory are left out.

## Agents

`aheno check` answers `go`, `careful` (it is hot, or memory is getting low) or `wait` (memory is almost out). The exit code is 0 for the first two and 75 for `wait`. It also says what is wrong and what aheno does about it: every job that is slowed or paused, for how long, why, and whether the agent that asks has started it. When memory is short it names the biggest apps. `--json` gives the same for programs, with free memory and heat.

If a job started with `aheno run` is paused, the agent sees `aheno: paused to protect this Mac` and is told not to kill or restart it. A paused job that was started any other way gets no message.

`aheno setup` adds the rules to the instruction files of Gemini CLI and OpenCode, if you have them. It shows you which files it will change before it asks. To turn on protection and connect nothing, use `aheno install`. `aheno help agents` prints them.

**You decide what runs in the background.** When an agent runs `aheno setup`, `aheno install`, `aheno mode` or `aheno apps allow`, a window on your Mac asks you, and nothing changes until you click yes. Return means "Not now". After a no, agents cannot ask again for 10 minutes. Without a screen, for example over ssh, it refuses. This prevents accidents; it is not a security barrier.

The skill in `skills/mac-freezing` tells agents when to suggest this tool and how to install it. It is also a Claude Code plugin: `/plugin install aheno --marketplace farilyaz/ahenobarbus`. The folder `plugin/` holds a smaller one for Anthropic's directory. It installs nothing and uses only what comes with macOS.

## Taking turns

`aheno setup` adds a hook to Claude Code (`~/.claude/settings.json`) and Codex (`~/.codex/hooks.json`). The agent then runs `aheno hook` before each shell command:

- Light commands go straight through.
- Builds, tests, linters, type checks and training scripts wait until there is room. The command itself is never changed, and your permission rules still apply.
- Waiting does not use up the command's own time limit, and the agent is told why it waited.
- After 4 to 5 minutes the command starts anyway, and never at the same moment as another. If the hook ever fails, the command also just runs.

A calm Mac runs one heavy job per 8 GB of memory or per 4 cores, whichever is more. A strained one runs one per 8 GB. While the Mac is calm and has CPU to spare, a job that uses about one core counts as half, and a paused or idle one not at all. Waiting commands show up in `aheno`.

A command that ran here before starts when the memory it usually needs is free. The guard measures the most each heavy command used, per folder, in `~/.aheno/sizes`. That file never leaves your Mac. If no other heavy job runs, waiting would free nothing, so it starts anyway.

Codex asks you to approve the hook once, with `/hooks`. Heavy commands are recognized by name, so an unusual build script is not held back at the start. Add its name to `~/.aheno/heavy`, one per line. The guard can slow or pause it either way. An agent it does not know goes into `~/.aheno/agents`.

Waiting makes the whole batch take longer. `scripts/compare.py` measures both sides with six parallel jobs: on an 8 GB MacBook Air, peak memory fell from 817 to 143 MB, and the batch took 29 s instead of 14 s.

By default `aheno run` allows one heavy job at a time for every 8 GB of memory. Change it with `--slots`.

## Pausing a job yourself

While protection is on, pick a job in `aheno` with the arrow keys and press `p`. It stays paused until you press `p` again, whatever the Mac is doing. If the guard ever stops, the job continues like all others. An agent that waits for the job may give up on it.

## Notifications

Slowing and pausing jobs happens in silence. You only hear about what aheno cannot solve alone, and it names the apps that use the most.

**Your Mac is overloaded.** You are using it, and for about two minutes it really lagged or had 15% or less of its memory free, although jobs were held back already. A busy disk alone, or a job that is paused already, is no reason. Once, until that is over, and at most every three hours.

**Storage is almost full.** Once below 10 GB, once below 5 and once below 2. After that it is silent until 15 GB are free again. It has to stay low for a minute, as builds need a lot for a moment.

**Your Mac is about to crash.** At most once a day, when one of these lasts for 10 seconds:

- 4% or less of memory is free, or 10% or less while macOS reports critical memory pressure
- swap is about to fill the disk
- the Mac froze for two seconds or more, three times within half a minute
- macOS reports that the Mac is close to shutting down from heat

Everything else is in `aheno log`, also when CPU stays over your cap. The cap never holds anything back, because a healthy build may use the whole CPU.

```sh
aheno notify                  # try one
aheno install --cpu-cap 85    # the default is 75
aheno install --no-notify     # stay silent
```

## Limits

- Pausing stops a job from growing. It does not hand its memory back at once; macOS moves it out as needed.
- On a very busy Mac, a slowed job can almost stop.
- An agent may give up on a command that is held back past the agent's own time limit.
- It cannot help when apps outside its reach, such as a browser, use all the memory.
- It recognizes Claude Code, Codex, Cursor's CLI, Gemini CLI, OpenCode, Aider, Goose and Amp by process name. An agent that runs under another name is missed.
- macOS only for now.

## Develop

```sh
cargo test
```

The tests rehearse emergencies with made-up readings and `sleep` commands, so they never strain your Mac. To try the guard on real memory with small, capped dummy jobs:

```sh
cargo build --release && scripts/trial.py
```

To compare a swarm of six growing jobs with and without the guard, on your Mac's real numbers:

```sh
cargo build --release && scripts/swarm.py
```

To watch the real guard hold back three small real jobs, and nothing else, for about a minute:

```sh
cargo build --release && scripts/live.py
```

`src/policy.rs` holds the decisions, `src/jobs.rs` finds the work, `src/guard.rs` acts on them, `src/fair.rs` gives every agent its share, `src/handover.rs` keeps jobs paused during an update, `src/agents.rs` counts agents per app, `src/login.rs` starts it at login, `src/alert.rs` notifies, `src/ui.rs` and `src/bars.rs` draw the dashboard, `src/keeper.rs` is the safety net, `src/balance.rs` makes agents' heavy commands wait for room, `src/sizes.rs` remembers how much memory and time they need, `src/connect.rs` connects it to agents, `src/queue.rs` handles `aheno run`, `src/check.rs` answers agents, `src/setup.rs` asks you what to turn on, and `src/mac.rs` talks to macOS.

## Removing it

`aheno uninstall` turns everything off and disconnects your agents. Then delete the program, which `which aheno` finds, and the folder `~/.aheno`. If the installer added its folder to your PATH, that is one line in `~/.zprofile` that ends with `# added by aheno`. Keep that line if other programs live in the same folder. With Homebrew, run `brew uninstall aheno` instead of deleting the program.
