#!/usr/bin/env python3
"""WARNING: this overloads your Mac on purpose. It can hang and need a forced restart.
Save your work and close your apps first.

Starts one pretend agent every 2 seconds, each with a job that grows to 400 MB, until
the Mac struggles. "safe" and "strict" do the same while the guard protects it.

    cargo build --release
    scripts/crash.py target/release/aheno without 20 400 8000
    scripts/crash.py target/release/aheno safe 20 400 8000 14   # as many agents as before
    scripts/crash.py target/release/aheno strict 20 400 8000 14
    scripts/crash.py target/release/aheno safe 24 500 12000     # more than an 8 GB Mac has

The numbers are: most agents, MB per job, most MB in all, and agents to match.
Three separate stops: this script, a watchdog process, and a deadline inside every job.
The guard sees only these agents, never yours.
"""
import ctypes, json, os, re, shutil, signal, subprocess, sys, tempfile, time
aheno, mode, most, mb, total = os.path.abspath(sys.argv[1]), sys.argv[2], *map(int, sys.argv[3:6])
target = int(sys.argv[6]) if len(sys.argv) > 6 else most
LIFE, STEP = 75, 2
total = min(total, 12000); most = min(most, target, total // mb)
root = os.path.realpath(tempfile.mkdtemp(prefix=f"crash-{mode}-"))
job = root + "/job.py"
open(job, "w").write(f"""import os, signal, time
signal.alarm({LIFE})  # The kernel ends this job, whatever else happens.
data, stop = [], time.time() + 45
for _ in range({mb} // 20):
    data.append(os.urandom(20 << 20)); end = time.time() + 0.25
    while time.time() < end: sum(data[-1][::4096])
while time.time() < stop:
    for part in data: sum(part[::4096])
""")
open(root + "/agent.sh", "w").write(f"unset AHENO_JOB\n{sys.executable} {job}; true\n")
shutil.copy(aheno, root + "/claude")
env = {**os.environ, "AHENO_HOME": root, "AHENO_TEST_AGENTS": root, "AHENO_TEST_NOTIFY": root + "/notes"}
# The watchdog holds its own process group and needs nothing from this script.
dog = subprocess.Popen(["/bin/sh", "-c", f"sleep {LIFE + 45}; pkill -9 -f '{job}'"], start_new_session=True)
open(root + "/mode", "w").write(mode)
libc = ctypes.CDLL(None); libc.mach_host_self.restype = ctypes.c_uint
def ticks():
    out, n = (ctypes.c_uint * 4)(), ctypes.c_uint(4)
    libc.host_statistics(libc.mach_host_self(), 3, out, ctypes.byref(n)); return list(out)
def cpu(a, b):
    d = [(y - x) % (1 << 32) for x, y in zip(a, b)]; return 100 - 100 * d[2] // max(1, sum(d))
def vitals():
    text = subprocess.run(["memory_pressure", "-Q"], capture_output=True, text=True).stdout
    swap = subprocess.run(["sysctl", "-n", "vm.swapusage"], capture_output=True, text=True).stdout
    disk = shutil.disk_usage("/System/Volumes/Data").free >> 30
    return int(re.search(r"(\d+)%", text).group(1)), float(re.search(r"used = ([\d.]+)", swap).group(1)), disk
def probe():
    b = time.perf_counter(); subprocess.run(["/usr/bin/true"]); return (time.perf_counter() - b) * 1000
guard = subprocess.Popen([aheno, "guard", "--enforce", "--min-mb", "50", "--agents-only"], env=env, stdout=subprocess.DEVNULL) if mode != "without" else None
runs, waits, start, last, why = [], [], time.time(), 0, "ran to the end"
free0, swap0, disk0 = vitals(); low, swap, peak = free0, swap0, 0
def end_all():
    subprocess.run(["pkill", "-CONT", "-f", job]); subprocess.run(["pkill", "-9", "-f", job])
try:
    before, load = ticks(), []
    while True:
        now = time.time()
        if not load or now - load[-1][0] >= 0.25:
            after = ticks(); load.append((now, cpu(before, after))); before = after
        if len(runs) < most and now - last >= STEP:
            runs.append(subprocess.Popen([root + "/claude", "run", "sh", root + "/agent.sh"], env={**env, "AHENO_JOB": "1"}, stderr=subprocess.DEVNULL)); last = now
        recent = [probe() for _ in range(3)]; waits += recent
        f, s, d = vitals(); low, swap = min(low, f), max(swap, s)
        if max(recent) > 1000 or sorted(waits[-15:])[-4:][0] > 300: why = "the Mac clearly struggled"; break
        if f <= 5: why = "memory almost gone"; break
        if d < 8: why = "disk getting full"; break
        if now - start > LIFE + 30: why = "time limit"; break
        if len(runs) == most and all(r.poll() is not None for r in runs): break
        time.sleep(0.2)
finally:
    end_all()
    if guard: guard.terminate(); guard.wait()
    for r in runs:
        try: r.wait(5)
        except subprocess.TimeoutExpired: r.kill()
    os.killpg(dog.pid, signal.SIGKILL)
waits.sort()
used = [c for _, c in load[1:]]
full = [i for i, c in enumerate(used) if c > 90]
run = most_run = 0
for c in used: run = run + 1 if c > 90 else 0; most_run = max(most_run, run)
print(json.dumps({"mode": mode, "ended": why, "agents": len(runs), "seconds": round(time.time() - start), "free %": [free0, low], "swap grew MB": round(swap - swap0),
    "cpu % (usual, highest)": [sorted(used)[len(used)//2], max(used)], "share of time over 90%": f"{100 * len(full) // len(used)}%", "longest over 90% s": round(most_run * 0.3, 1),
    "tiny program ms (usual, 1 in 20, worst)": [round(waits[i]) for i in (len(waits)//2, len(waits)*95//100, -1)]}))
for n in ("history.log", "notes"):
    if os.path.exists(f"{root}/{n}"): print(f"[{n}]\n" + open(f"{root}/{n}").read())
