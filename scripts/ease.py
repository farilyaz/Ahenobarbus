#!/usr/bin/env python3
"""Does the guard keep a long load cool? Two pretend agents, each with 4 busy workers.

    cargo build --release
    scripts/ease.py target/release/aheno without
    scripts/ease.py target/release/aheno safe

Takes 80 seconds each. Power is what macOS counts for the workers. The guard sees only
these agents, never yours.
"""
import ctypes, json, mmap, os, shutil, signal, struct, subprocess, sys, tempfile, time
aheno, mode, SECONDS = os.path.abspath(sys.argv[1]), sys.argv[2], 80
root = os.path.realpath(tempfile.mkdtemp(prefix=f"ease-{mode}-"))
job, board = root + "/job.py", root + "/board"
open(board, "wb").write(bytes(4096))
open(job, "w").write(f"""import mmap, os, signal, struct, sys
signal.alarm({SECONDS + 15})
base = int(sys.argv[1]) * 4
shared = mmap.mmap(os.open({board!r}, os.O_RDWR), 4096)
for i in range(3):
    if os.fork() == 0: base += i + 1; signal.alarm({SECONDS + 15}); break
n = 0
while True:
    sum(range(20000)); n += 1; struct.pack_into("qq", shared, base * 16, os.getpid(), n)
""")
shutil.copy(aheno, root + "/claude")
env = {**os.environ, "AHENO_HOME": root, "AHENO_TEST_AGENTS": root, "AHENO_TEST_NOTIFY": root + "/notes", "AHENO_JOB": "1"}
lib = ctypes.CDLL(None); lib.mach_host_self.restype = ctypes.c_uint
def cores():
    n, p, c = ctypes.c_uint(), ctypes.POINTER(ctypes.c_uint)(), ctypes.c_uint()
    lib.host_processor_info(lib.mach_host_self(), 2, ctypes.byref(n), ctypes.byref(p), ctypes.byref(c))
    return [p[i] for i in range(c.value)]
def fast(a, b):
    d = [(y - x) % (1 << 32) for x, y in zip(a, b)][-16:]  # the last 4 cores of an M1 to M4
    return 100 - 100 * sum(d[2::4]) // max(1, sum(d))
def heat(): return json.loads(subprocess.run([aheno, "check", "--json"], capture_output=True, text=True).stdout)["heat"]
def energy(pid):
    info = (ctypes.c_uint64 * 64)(); return info[42] / 1e9 if lib.proc_pid_rusage(pid, 6, ctypes.byref(info)) == 0 else 0
shared = mmap.mmap(os.open(board, os.O_RDWR), 4096)
def workers(): return [struct.unpack_from("qq", shared, i * 16) for i in range(8)]
first_heat = heat()
guard = subprocess.Popen([aheno, "guard", "--enforce", "--agents-only"], env=env, stdout=open(root + "/out", "w")) if mode != "without" else None
runs = []
for i in range(2):
    open(f"{root}/agent{i}.sh", "w").write(f"unset AHENO_JOB\n{sys.executable} {job} {i}; true\n")
    runs.append(subprocess.Popen([root + "/claude", "run", "sh", f"{root}/agent{i}.sh"], env=env, stderr=subprocess.DEVNULL)); time.sleep(1)
try:
    start, before, joules, line, heats = time.time(), cores(), 0, [], []
    last = sum(energy(p) for p, _ in workers() if p)
    while time.time() - start < SECONDS:
        time.sleep(5); now, used = cores(), sum(energy(p) for p, _ in workers() if p)
        line.append((round((used - last) / 5, 1), fast(before, now))); before, last = now, used; heats.append(heat())
    done = sum(n for _, n in workers())
finally:
    subprocess.run(["pkill", "-CONT", "-f", job]); subprocess.run(["pkill", "-9", "-f", job])
    if guard: guard.terminate(); guard.wait()
    for r in runs: r.wait()
watts = [w for w, _ in line]
print(json.dumps({"mode": mode, "watts, average": round(sum(watts) / len(watts), 1), "watts, last 40 s": round(sum(watts[-8:]) / 8, 1), "work done": done,
    "heat before, most": [first_heat, max(heats, key=str)]}))
print("every 5 s, watts:     ", watts); print("fast cores of the Mac:", [f for _, f in line]); print("heat:", heats)
if guard: print(open(root + "/out").read())
