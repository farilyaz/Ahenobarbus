#!/usr/bin/env python3
"""Try the guard on real memory, with dummy jobs that are safe to run.

Starts a few dummy jobs that each take some memory, hold it, and exit. Runs them
once without the guard and once with it, then compares. The dummies are capped,
and everything is killed early if the Mac gets close to real trouble.

    cargo build --release && scripts/trial.py
"""
import argparse, os, pathlib, shutil, signal, subprocess, sys, tempfile, time

BIN = pathlib.Path(__file__).resolve().parent.parent / "target/release/aheno"
JOB = """
import os, sys, time
mb, grow, hold = int(sys.argv[1]), float(sys.argv[2]), float(sys.argv[3])
kept = []
for _ in range(mb // 10):
    kept.append(os.urandom(10 << 20))  # random, so macOS cannot compress it away
    time.sleep(grow / (mb // 10))
time.sleep(hold)
"""


def sysctl(name):
    return int(subprocess.check_output(["sysctl", "-n", name]))


def trial(guarded, a, home, floor):
    env = {k: v for k, v in os.environ.items() if k not in ("AHENO_JOB", "AHENO_TEST_VITALS")}
    env["AHENO_HOME"] = home
    # A shell that starts all jobs stands in for the agent.
    one = f'"{BIN}" run --slots {a.jobs} "{sys.executable}" -c "$JOB" {a.mb} {a.grow} {a.hold}'
    script = " & sleep 0.3; ".join([one] * a.jobs) + " & wait"
    agent = subprocess.Popen(["sh", "-c", script], env={**env, "JOB": JOB}, start_new_session=True)
    guard = None
    if guarded:
        cmd = [BIN, "guard", "--enforce", "--only", str(agent.pid), "--pause-below", str(floor), "--min-mb", "50"]
        guard = subprocess.Popen(cmd, env={**env, "AHENO_TICK_MS": "250"}, stdout=subprocess.DEVNULL)
    start, lowest, safe = time.time(), 100, True
    try:
        while agent.poll() is None:
            free = sysctl("kern.memorystatus_level")
            lowest = min(lowest, free)
            if free < a.stop_below or sysctl("kern.memorystatus_vm_pressure_level") >= 4 or time.time() - start > a.limit:
                safe = False
                break
            time.sleep(0.2)
    finally:
        if guard:
            guard.terminate()
            guard.wait()
        try:
            os.killpg(agent.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        agent.wait()
    return lowest, time.time() - start, safe


p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
p.add_argument("--rounds", type=int, default=2)
p.add_argument("--jobs", type=int, default=3)
p.add_argument("--mb", type=int, default=500, help="memory each job takes")
p.add_argument("--grow", type=float, default=5, help="seconds to reach it")
p.add_argument("--hold", type=float, default=2, help="seconds to keep it")
p.add_argument("--room", type=int, default=8, help="let free memory fall by this many percent before pausing")
p.add_argument("--stop-below", type=int, default=22, help="safety stop: percent of memory free")
p.add_argument("--limit", type=int, default=40, help="safety stop: seconds per run")
a = p.parse_args()

need = a.jobs * a.mb * 100 / (sysctl("hw.memsize") >> 20)
free = sysctl("kern.memorystatus_level")
if free - need < a.stop_below:
    sys.exit(f"Only {free}% of memory is free and this needs {need:.0f}%. Close some apps, or use a smaller --mb.")
print(f"{a.jobs} dummy jobs of {a.mb} MB. {free}% of memory is free now.\n")
home = tempfile.mkdtemp()
try:
    # Swap the order each round, so neither side benefits from going first.
    for guarded in [g for n in range(a.rounds) for g in ((False, True) if n % 2 == 0 else (True, False))]:
        free = sysctl("kern.memorystatus_level")
        lowest, secs, safe = trial(guarded, a, home, free - a.room)
        note = "" if safe else "   STOPPED EARLY FOR SAFETY"
        print(f"guard {'on ' if guarded else 'off'}   least free {lowest}% (from {free}%)   {secs:4.1f}s{note}")
        time.sleep(2)
    log = (pathlib.Path(home) / "history.log").read_text().splitlines()
    print("\nWhat the guard did:")
    print("\n".join(l for l in log if "Danger" not in l))
finally:
    shutil.rmtree(home)
