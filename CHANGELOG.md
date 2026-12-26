# Changelog

## Unreleased

- A Mac that runs jobs all night stays cool. Before, all jobs got full speed back as soon as macOS called the Mac cool, and made it warm again within a minute or two, over and over. Now they stay slowed for another minute, get their speed back one at a time, and wait for twice as long each time the heat returns soon, up to 16 minutes
- Jobs on the graphics chip are cooled down too. Training a model there makes more heat than most work on the cores, and the slower cores change nothing about it. While the Mac is warm, such a job rests for a few of every eight seconds. A job that keeps the slower cores busy rests too if that is not enough. On Intel Macs, which have no slower cores, these short rests replace pauses of up to 90 seconds
- Memory makes heat too. When jobs do not fit in memory, macOS compresses and unpacks it all the time, up to 4 GB per second on one Mac, and the CPU does that work. On a warm Mac the biggest job now rests in between while that goes on
- On a warm Mac the oldest job moves to the slower cores as well, not only on a hot one
- The number of working Codex and Claude Code agents is right, and no longer jumps between idle and working. An agent that waits for its model uses almost no CPU, so it looked idle. Both write down on your Mac when they start and finish, and aheno looks for those marks. It keeps and shows nothing else from these files
- Installing is faster: the installer and the program come from aheno.xyz, and from GitHub if that does not answer. One of GitHub's four download addresses did not answer on some connections, and curl waited ten seconds for it
- `aheno update` no longer says "Done" when it got an older version. GitHub's link to the newest files can lag behind a new release, so it now asks for that version by its number, and checks what it got

## 0.4.3

In short: agents that ask now hear what is wrong and what aheno does about it. To get it: `aheno update`, or `brew upgrade aheno`.

- `aheno check` tells agents what is wrong and how it is handled: which jobs are slowed or paused, for how long, why, and which of them they started themselves. Before, it listed every process of a job on its own line, without a reason. When memory is short it names the biggest apps
- A command that waits for its turn uses about a third of the CPU time it did before. After five seconds it looks once a second instead of every 0.4 seconds, so it may start up to a second later
- Less code, with the same functions: one record for jobs that are held back, one place for notifications, and the process tree is read once per look

## 0.4.2

In short: aheno slows jobs down first, pauses them only when it is urgent, and gives full speed back sooner. To get it: `aheno update`, or `brew upgrade aheno`.

- Slowing down comes first, and pausing is the last resort. A busy disk no longer pauses jobs while there is memory left and nothing lags, and a hot Mac with slower cores pauses them only when macOS calls the heat critical. In two days on one Mac, that was the reason for up to 124 of 136 pauses
- Slowed jobs get full speed back after a minute without trouble. Before, all of the CPU had to be less than half busy, but slowed jobs can fill the slower cores alone, so they could stay slowed for many minutes on a Mac that was fine
- A cool Mac with little to do no longer slows anything. aheno eases jobs before the Mac gets warm, and learned from heat how early. Heat from your own apps counted too, so that could sink to 20% of the fast cores, which one job reaches alone. Now it never sinks below 60%
- The overload notification came while a quarter of the memory was free and aheno had just paused the big job. Now it only comes when memory is really almost gone, or when the Mac lags so much that you notice, for two minutes
- On a Mac that was hot, slowed jobs stay slowed until it is cool again. Before, they got full speed as soon as it was only warm, and made it hot again, every two minutes
- A command no longer waits for a job that has been running for ten minutes or more. That one would not be done soon anyway, so the wait was four minutes for nothing. Paused jobs do not count either
- `aheno run` waited without a limit for the job before it, which could be a training that takes all day. A job now gives up its turn after ten minutes
- `aheno log` names the jobs that a command waited for
- `aheno update` and the installer no longer restart the guard by force, which let everything go on at once for a moment. It switches to the new version by itself. Updates from 0.4.1 and older still do it one last time

## 0.4.1

- A notification when your Mac stays overloaded for about two minutes while you use it, with the apps to close. Before, it only came when a crash was near, so an evening of lag went by in silence. At most every three hours
- A notification when storage runs low: once below 10 GB, once below 5 and once below 2
- `aheno log --share` prints how it went on your Mac, without names of jobs, files or apps. Nothing is sent
- The dashboard says how many agents are busy, such as "1 of 5 busy", which explains the bright squares
- The last big job no longer comes back seconds after it made room for you. Memory looked fine only because it was paused, so it went back and forth, and each time gigabytes moved to the disk and back
- An update no longer gives slowed jobs full speed again for a moment. That made a busy Mac dip
- Python scripts started with options, such as `python -W ignore train.py`, are called by their own name. Before, `~/.aheno/protect` missed them, and some did not wait for their turn
- `aheno log` says that one heavy job goes on "for now", as it may have to rest later, and repeats such lines at most every ten minutes
- The Tab key can complete commands: `aheno completions zsh`, `bash` or `fish`. Homebrew sets it up by itself
- A restart of the guard no longer forgets what it has notified you about

## 0.4.0

In short: an overloaded Mac now stays usable while you type. All of this comes from one evening on a Mac that was hot, out of memory, and lagging with aheno on. To get it: `aheno update`, or `brew upgrade aheno`.

- While you use the Mac and memory runs out, even the last big job makes room. Before, that one always went on, and could push everything else to the disk. When you have been away for two minutes, it goes on
- A job that has run for ten minutes or more may rest for up to 7.5 minutes then, instead of 90 seconds. Every turn moves its memory from the disk and back
- When the Mac stays hot for a minute while you use it, jobs take turns resting, one more every 15 seconds until it gets better. Before, aheno moved them to the slower cores and gave up
- A slowed job stays slowed while the Mac is hot. Before, its agent looked like a small one then, so it got its full speed back after a few seconds, again and again
- A job that continues after a pause does so on the slower cores while the Mac is hot, and not at full speed
- Commands that started less than five seconds ago, such as most `rm` and `ls`, are not held back for heat
- Recognizes `render.py` and other scripts with `render` in the name
- When one of the download servers does not answer, the installer tries the next one after two seconds
- The installer finds the right chip even when an agent runs it with a very short PATH. Before, an Apple Silicon Mac got the Intel version then, which works, but slower

## 0.3.1

In short: every agent gets a fair share of the CPU, heavy commands wait in a fair line for the memory they need, setup is one question, and the guard itself needs about half the CPU. To get it, run the install line again, or `brew upgrade aheno`. From now on `aheno update` does it.

- A command that only writes a file or runs a script with `<<EOF` no longer waits because of a word in that text. After a comment with an apostrophe, heavy commands are recognized again
- While memory is only tight, small jobs are left alone, as holding them back frees nothing. In one day, 27 of 51 slowed jobs held less than 100 MB
- A command that waits for much memory lets smaller ones pass that fit. It still starts after a minute at the latest, or once those ahead are through
- Several `aheno run` commands that wait for each other no longer hold up the builds of other agents. Before, a build could wait two minutes for nothing
- Recognizes heavy commands in loops and `if`, in Ruby, PHP, Elixir, Zig, Nix, Nx, Lerna and Hatch, `ffmpeg`, `cargo run`, `go run`, `docker compose build`, `pnpm --filter web test`, and scripts such as `./build.sh`. `make clean` and `make help` no longer wait
- When there is room, a command next to a running build starts after 0.2 seconds instead of one
- A job paused for memory rests for at least 10 seconds. Before, the last one sometimes continued in the same second, which only moved memory around
- When memory is short, jobs that nobody waits for pause first, and a build that an agent waits for goes on
- Waiting commands start in the order in which they came, but a short one may overtake a long one. The guard remembers how long each command takes. A long one still gets its turn, however many short ones come
- Each Codex conversation that works counts as one agent when the CPU is shared. Before, all of them got one share together
- The dashboard shows how much of the CPU each app with agents uses, and `aheno status --json` has it as `cpu_percent`
- A build that just started counts with the memory it will need, so two big ones no longer start into the same free memory
- Paused jobs stay paused while the guard updates itself. Before, all of them came back at once
- `aheno log --today` names the commands that usually need the most memory
- Understands `make -C app`, `cargo --manifest-path`, `npm --prefix` and `pushd`
- The guard asks less often about programs that do nothing, which are most of them
- Every agent gets a fair share of the CPU while you use the Mac, and it aims to keep 20% free. What one agent does not use goes to the others. When several agents fill the Mac, jobs of the one that takes far more than its share move to the slower cores, only as many as it takes
- An agent that uses little keeps its speed while others are held back, also on a warm Mac. Before, it could end up on the slower cores among the jobs of a greedy one, and almost stand still
- The guard needs about half the CPU for each look, because it no longer asks macOS every second for what hardly ever changes. With no agent jobs around it looks only every three seconds
- The download is 22% smaller, comes over one connection, and tries again when the network drops for a moment
- On a new Mac the installer adds its folder to your PATH, in one marked line, so `aheno` works in the next window. Before, you had to paste a line yourself
- A heavy command starts when the memory it usually needs is free. The guard measures that per folder, and only this Mac ever sees it. If no other heavy job runs, there is nothing to wait for
- `aheno log` tells when a job ran on the slower cores for a minute or more, so that a slow build is not a mystery
- A program in `~/.aheno/protect` also protects the job that started it: `make dev` is not paused when your server is part of it. This works right away, also for jobs already held back
- A shell that built something once and now only waits no longer counts as a running build. Before, every build of every agent started a second later because of it
- Understands `cd app && cargo test`, and tools that run as `python /somewhere/bin/pytest`
- Pause a job yourself: in `aheno`, pick it with the arrow keys and press `p`. It stays paused until you press `p` again, or until the guard stops
- `aheno log --today` also says how long the Mac was warm
- `aheno update` gets the newest version, when you ask for it. It never updates by itself
- Jobs take turns by what fits in memory: a paused job continues when there is room for the memory it needs back, or when its time is up, and big ones one after the other. In a replay of three overloaded Macs this moves 59 to 71% less memory to and from the disk
- The last big job no longer pauses and continues every few seconds because a small one, or one that another tool lets run now and then, takes its place for a moment
- Setup is one question. The installer asks it, turns protection on and connects your agents
- `aheno help` shows the five commands you need. `aheno help all` shows the rest
- Heat no longer pauses jobs that already run on the slower cores, as that cools almost nothing. Only Intel Macs, and Macs close to shutting down, still do that
- When a Mac is hot and short of memory, jobs no longer switch between fast and slow all the time
- `aheno run` runs your command even if it cannot write its own files, for example on a full disk. Before, it refused
- The guard also starts and learns on a full disk
- The same danger is logged at most once a minute
- When one heavy job is left running on purpose, the log names it instead of saying that nothing is left
- `aheno check` refuses words it does not know

## 0.3.0

- What you use goes first: when a full Mac struggles while you use it, agents' jobs move to the slower cores, so that your browser and apps stay smooth
- Notices when macOS keeps moving memory to the disk, which makes a Mac slow long before memory counts as full, and pauses the newest big job
- Low memory pauses only jobs that hold enough of it to help
- Takes care of jobs that agents started and left behind
- Looks four times a second only when memory runs out, so it costs less
- Your agent can set it up for you: when it runs `aheno setup`, a window on your Mac asks for one click, and then everything is on and connected
- A skill and Claude Code plugin, so agents know what to do when your Mac freezes
- A slowed job that almost stands still goes back to full speed for a while, so agents do not give up on it
- Protect your own programs, and add agents and heavy commands, with a name per line in `~/.aheno/protect`, `agents` and `heavy`
- `aheno log --today` sums up the day, `aheno status --json` is for scripts, and `aheno mode` shows the limit it learned from your Mac
- More build tools take turns: bazel, deno, just, pre-commit, dotnet, flutter, mypy and others
- After an update the guard restarts itself with the new version
- The dashboard fits narrow and short windows, and Ctrl-Z followed by `fg` works
- `--help` after a command explains it and does nothing else. Before, `aheno uninstall --help` uninstalled
- Mistyped commands get a suggestion, and options that do not exist are refused

## 0.2.2

- Almost no notifications: only when your Mac is about to crash, never more than one a day, and it names the app to close. The rest is in `aheno log`

## 0.2.1

- `aheno` opens the live dashboard. `aheno status` prints it once, and so does `aheno` in scripts
- The dashboard uses the background of your terminal, light or dark, instead of its own grey box
- Only jobs that matter are listed, and only what ahenobarbus itself paused or slowed counts as held back

## 0.2.0

Tested by hand on one M2 MacBook Air with 8 GB. All automatic tests also pass on an Intel Mac.

- One-command install, without Rust: a download of about 0.3 MB for your chip, checked before it is installed
- The program is about a fifth smaller
- It notices when the disk is almost too full for swap, which is when macOS starts to kill programs
- Protection is on by default: the installer turns it on, and `--watch` is the choice to only watch
- It keeps your Mac cool before it gets warm: long loads are eased one job at a time, and it learns how much your Mac can take
- When memory is only getting tight, the newest busy job slows down first
- On a full CPU, the next heavy command waits, as it would only add heat
- Better cooling: when it gets warm all newer jobs move to the cooler cores at once, when it is hot the oldest does too, and if that is not enough it names the app to close
- `q` or Escape closes the dashboard
- Two modes: safe steps in when the Mac struggles, strict long before that. Switch with `aheno mode safe` or `aheno mode strict`
- Faster: it looks four times a second when things get tense, and pauses half of the agent jobs at once when memory runs out
- It notices when your Mac stalls, and acts on it
- A strained Mac never takes a second heavy job because the first one looks light
- A simpler dashboard: small text, one line for each thing, graphs that fade, the five biggest jobs, and every app with its agents, such as 3 in the Claude app and 2 in the Codex app
- An alert when too many agents work at once, and their newest jobs are slowed
- When memory runs out: agent jobs pause first, then your own builds, then apps you allowed with `aheno apps`
- An alert that names the app to close when nothing else helps
- The guard acts every second when memory runs out, instead of every three
- Automatic balancing: heavy commands from Claude Code and Codex wait until there is room, without any change to the command
- `aheno check`: agents can ask if there is room before heavy work, also as JSON
- `aheno run` says when a job is paused and when it continues, so an agent does not think it is stuck
- `aheno setup`: choose what to turn on, and optionally connect your agents
- `aheno install` now needs a terminal, so an agent does not turn protection on by accident
- Stopping a paused `aheno run` job works right away

## 0.1.0

First public version.

- A guard that slows the newest agent jobs when your Mac is hot, and pauses them when memory runs out
- `aheno` and `aheno top`: an animated dashboard of your Mac and your agents' jobs
- Notifications for high CPU, heat, low memory and paused jobs
- `aheno run`: heavy commands take turns
- `aheno leftovers`: forgotten processes, and services your agents installed
- `aheno install`: start at login

Not shown yet: that it prevents a real freeze.
