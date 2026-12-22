#!/usr/bin/env python3
"""Six pretend agents start a real job at the same moment, first without aheno and
then with it. Each job uses 120 MB, and four processes for about 3 seconds each,
like a parallel build. Meanwhile we keep starting a tiny program, because how
long that takes is how sluggish your Mac feels.

Run it with: cargo build --release && scripts/compare.py
"""
import json, os, shutil, subprocess, sys, tempfile, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
AHENO = os.path.join(ROOT, "target/release/aheno")
JOBS, MB, SECONDS = 6, 120, 3
JOB = f"""import os, time
children = [p for p in (os.fork(), os.fork()) if p]
data = os.urandom({MB // 4} << 20)  # Random, so macOS cannot compress it away.
end = time.process_time() + {SECONDS}
while time.process_time() < end: sum(data[::4096])  # Keep using all of it.
for p in children:
    try: os.waitpid(p, 0)
    except ChildProcessError: pass  # Belongs to our own parent.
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
        most, memory, waits = 0, 0, []
        while any(a.poll() is None for a in agents):
            ps = subprocess.run(["ps", "-Ao", "rss=,comm=,args="], capture_output=True, text=True).stdout
            sizes = [int(l.split()[0]) for l in ps.splitlines() if job in l and "sh -c" not in l]
            most, memory = max(most, len(sizes)), max(memory, sum(sizes) >> 10)
            for _ in range(5):
                before = time.perf_counter()
                subprocess.run(["/usr/bin/true"])
                waits.append((time.perf_counter() - before) * 1000)
                time.sleep(0.03)
        waits.sort()
        return most, memory, waits[len(waits) // 2], waits[len(waits) * 95 // 100], time.time() - start
    finally:
        shutil.rmtree(home)


print(f"{JOBS} agents, each starting a parallel {MB} MB job at the same moment\n")
print(f"{'':16}{'processes':>10}{'peak memory':>13}{'a tiny program starts in':>26}{'all done in':>13}")
for name, balanced in (("without aheno", False), ("with aheno", True)):
    most, memory, usual, slow, seconds = measure(balanced)
    print(f"{name:16}{most:>10}{memory:>10} MB{usual:>12.0f} ms, 1 in 20 over {slow:.0f} ms{seconds:>7.0f} s")
