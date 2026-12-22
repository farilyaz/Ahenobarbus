#!/usr/bin/env python3
"""Watch the real guard hold back real jobs, for about a minute.

Starts three small jobs, lets the guard act on those three and nothing else, and
shows the live dashboard meanwhile. Everything it started ends with it.

    cargo build --release && scripts/live.py
"""
import os, pathlib, shutil, signal, subprocess, sys, tempfile, time

BIN = pathlib.Path(__file__).resolve().parent.parent / "target/release/aheno"
JOB = """
import os, sys, time
end, kept = time.time() + float(sys.argv[1]), []
while time.time() < end:
    if len(kept) < 15:
        kept.append(os.urandom(10 << 20))
    until = time.time() + 0.08  # busy most of the time, but never a whole core
    while time.time() < until:
        pass
    time.sleep(0.04)
"""


def read(*cmd):
    return subprocess.check_output(cmd, text=True)


hot = int(read("notifyutil", "-g", "com.apple.system.thermalpressurelevel").split()[-1]) >= 2
free = int(read("sysctl", "-n", "kern.memorystatus_level"))
if free < 25:
    sys.exit(f"Only {free}% of memory is free. Close some apps first.")

home = pathlib.Path(tempfile.mkdtemp())
env = {k: v for k, v in os.environ.items() if k not in ("AHENO_JOB", "AHENO_TEST_VITALS")}
env["AHENO_HOME"] = str(home)
names = ["test-job-1.py", "test-job-2.py", "test-job-3.py"]
for name in names:
    (home / name).write_text(JOB)
one = '"{}" run --slots 3 --max-wait 0 "{}" "{}" {}'
script = " & sleep 3; ".join(one.format(BIN, sys.executable, home / n, 60 - 3 * i) for i, n in enumerate(names)) + " & wait"
jobs = subprocess.Popen(["sh", "-c", script], env=env, start_new_session=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
# On a cool Mac there is nothing to fix, so there the memory limit is moved close by.
limit = [] if hot else ["--pause-below", str(free - 3)]
guard = subprocess.Popen(
    [BIN, "guard", "--enforce", "--only", str(jobs.pid), "--min-mb", "50", "--min-cpu", "5", "--max-pause", "15", *limit],
    env=env, stdout=subprocess.DEVNULL, start_new_session=True,
)
top = None
try:
    top = subprocess.Popen([BIN, "top"], env=env)
    while jobs.poll() is None and top.poll() is None:
        time.sleep(0.2)
except KeyboardInterrupt:
    pass
finally:
    if top and top.poll() is None:
        top.send_signal(signal.SIGINT)
    if top:
        top.wait()
    guard.terminate()
    guard.wait()
    try:
        os.killpg(jobs.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    jobs.wait()
    log = home / "history.log"
    print("What the guard really did:\n")
    print(log.read_text() if log.exists() else "nothing")
    shutil.rmtree(home)
