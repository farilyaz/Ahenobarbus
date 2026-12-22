#!/usr/bin/env python3
"""A real swarm against the real guard, small enough to be safe.

Six pretend agents each start a job that keeps taking memory, up to 200 MB, and
keeps a core busy. The agents are not connected, so nothing waits in line: this
tests the last line of defence. "Out of memory" is set just below what is free
right now, so the guard reacts to your Mac's real numbers without real danger.
It sees only these agents, never yours.

Run it with: cargo build --release && scripts/swarm.py
"""
import os, re, shutil, subprocess, sys, tempfile, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
AHENO = os.path.join(ROOT, "target/release/aheno")
AGENTS, MB, HOLD = 6, 200, 8
JOB = f"""import os, time
data = []
for _ in range({MB // 10}):
    data.append(os.urandom(10 << 20))
    end = time.process_time() + 0.35
    while time.process_time() < end: sum(data[-1][::4096])
end = time.process_time() + {HOLD}
while time.process_time() < end:
    for part in data: sum(part[::4096])
"""


def free():
    text = subprocess.run(["memory_pressure", "-Q"], capture_output=True, text=True).stdout
    return int(re.search(r"(\d+)%", text).group(1))


def swarm(guarded):
    home = os.path.realpath(tempfile.mkdtemp(prefix="aheno-swarm-"))
    guard, agents = None, []
    try:
        agent, job, script = (os.path.join(home, n) for n in ("claude", "job.py", "agent.sh"))
        shutil.copy(AHENO, agent)
        open(job, "w").write(JOB)
        open(script, "w").write(f"unset AHENO_JOB\n{sys.executable} {job}; true\n")
        env = {**os.environ, "AHENO_HOME": home, "AHENO_TEST_AGENTS": home, "AHENO_TEST_NOTIFY": home + "/notes"}
        start_free = free()
        if guarded:
            limit = str(start_free - 2)
            command = [AHENO, "guard", "--enforce", "--pause-below", limit, "--min-mb", "20", "--max-agents", "4", "--max-pause", "60"]
            guard = subprocess.Popen(command, env=env, stdout=subprocess.DEVNULL)
            time.sleep(1.5)
        start = time.time()
        for _ in range(AGENTS):
            agents.append(subprocess.Popen([agent, "run", "sh", script], env={**env, "AHENO_JOB": "1"}))
            time.sleep(0.3)
        peak, held, lowest = 0, 0, start_free
        while any(a.poll() is None for a in agents):
            if time.time() - start > 150:
                raise SystemExit("gave up after 150 s")
            ps = subprocess.run(["ps", "-Ao", "rss=,state=,args="], capture_output=True, text=True).stdout
            jobs = [l.split(None, 2) for l in ps.splitlines() if l.rstrip().endswith(job)]
            peak = max(peak, sum(int(j[0]) for j in jobs) >> 10)
            held = max(held, sum(j[1].startswith("T") for j in jobs))
            lowest = min(lowest, free())
            time.sleep(0.25)
        done = sum(a.returncode == 0 for a in agents)
        read = lambda name: open(f"{home}/{name}").read() if os.path.exists(f"{home}/{name}") else ""
        return peak, held, start_free - lowest, done, time.time() - start, read("notes"), read("history.log")
    finally:
        if guard:
            guard.terminate()
            guard.wait()
        for a in agents:
            if a.poll() is None:
                subprocess.run(["pkill", "-f", home])
                a.wait()
        shutil.rmtree(home)


if free() < 35:
    raise SystemExit("Less than 35% of memory is free. Try again when your Mac is calmer.")
print(f"{AGENTS} agents, each with a job that grows to {MB} MB\n")
print(f"{'':16}{'peak memory':>12}{'taken from Mac':>16}{'paused at once':>16}{'finished':>10}{'time':>7}")
for name, guarded in (("without guard", False), ("with guard", True)):
    peak, held, taken, done, seconds, notes, log = swarm(guarded)
    print(f"{name:16}{peak:>9} MB{taken:>15}%{held:>16}{done:>8}/{AGENTS}{seconds:>5.0f} s")
    time.sleep(3)
print("\nAlerts it sent:\n" + "".join(f"  {l}\n" for l in notes.splitlines()))
print("What it did:\n" + "".join(f"  {l}\n" for l in log.splitlines()))
