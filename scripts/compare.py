#!/usr/bin/env python3
"""Four pretend agents start a small real job at the same moment, first without
aheno and then with it. Each job uses 200 MB and one core for about 4 seconds.

Run it with: cargo build --release && scripts/compare.py
"""
import json, os, shutil, subprocess, sys, tempfile, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
AHENO = os.path.join(ROOT, "target/release/aheno")
JOBS, MB, SECONDS = 4, 200, 4
JOB = f"""import os, time
data = os.urandom({MB} << 20)  # Random, so macOS cannot compress it away.
end = time.process_time() + {SECONDS}
while time.process_time() < end: sum(data[::4096])  # Keep using all of it.
"""


def measure(balanced):
    home = os.path.realpath(tempfile.mkdtemp(prefix="aheno-compare-"))
    try:
        agent = os.path.join(home, "claude")
        shutil.copy(AHENO, agent)
        job = os.path.join(home, "build.py")
        open(job, "w").write(JOB)
        command = f"{sys.executable} {job}"
        ask = json.dumps({"tool_name": "Bash", "tool_input": {"command": command}})
        open(os.path.join(home, "ask"), "w").write(ask)
        hook = f"'{AHENO}' hook < '{home}/ask' > /dev/null\n" if balanced else ""
        script = os.path.join(home, "agent.sh")
        open(script, "w").write(f"unset AHENO_JOB\n{hook}sh -c '{command}; true'\n")
        env = {**os.environ, "AHENO_HOME": home, "AHENO_TEST_AGENTS": home, "AHENO_JOB": "1"}
        start = time.time()
        agents = [subprocess.Popen([agent, "run", "sh", script], env=env) for _ in range(JOBS)]
        most, memory = 0, 0
        while any(a.poll() is None for a in agents):
            ps = subprocess.run(["ps", "-Ao", "rss=,comm=,args="], capture_output=True, text=True).stdout
            sizes = [int(l.split()[0]) for l in ps.splitlines() if job in l and "sh -c" not in l]
            most, memory = max(most, len(sizes)), max(memory, sum(sizes) >> 10)
            time.sleep(0.1)
        return most, memory, time.time() - start
    finally:
        shutil.rmtree(home)


print(f"{JOBS} agents, each starting a {MB} MB job at the same moment\n")
print(f"{'':16}{'at once':>8}{'peak memory':>14}{'all done in':>14}")
for name, balanced in (("without aheno", False), ("with aheno", True)):
    most, memory, seconds = measure(balanced)
    print(f"{name:16}{most:>8}{memory:>11} MB{seconds:>12.0f} s")
