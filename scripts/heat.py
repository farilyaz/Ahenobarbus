#!/usr/bin/env python3
"""How much power does the same work take on the fast cores, and on the efficient ones?

    scripts/heat.py          # about 50 seconds, with one worker per core

macOS counts the energy every process uses. This needs no password.
"""
import ctypes, os, signal, sys, time
lib = ctypes.CDLL(None)
def energy(pid):
    info = (ctypes.c_uint64 * 64)()  # rusage_info_v6: 16 bytes of uuid, then numbers
    if lib.proc_pid_rusage(pid, 6, ctypes.byref(info)): raise OSError("macOS 13 or later is needed")
    return info[42]  # ri_energy_nj
def work(pipe):
    n, stop = 0, []
    signal.signal(signal.SIGTERM, lambda *_: stop.append(1))
    while not stop: sum(range(20000)); n += 1
    os.write(pipe, n.to_bytes(8, "little")); os._exit(0)
def round_of(slow, seconds=10):
    workers = []
    for _ in range(os.cpu_count()):
        r, w = os.pipe(); pid = os.fork()
        if pid == 0: work(w)
        os.close(w); workers.append((pid, r))
        lib.setpriority(4, pid, 0x1000 if slow else 0)  # what the guard does to a slowed job
    try:
        time.sleep(1); before = sum(energy(p) for p, _ in workers); start = time.time()
        time.sleep(seconds); used = (sum(energy(p) for p, _ in workers) - before) / 1e9; took = time.time() - start
    finally:
        for p, _ in workers: os.kill(p, signal.SIGTERM)
    done = 0
    for p, r in workers:
        done += int.from_bytes(os.read(r, 8), "little"); os.waitpid(p, 0); os.close(r)
    return used / took, done / (took + 1)
print("cores       watts   work per second   work per joule")
for slow in (False, True, False, True):
    watts, speed = round_of(slow)
    print(f"{'efficient' if slow else 'all':10} {watts:6.1f} {speed:14.0f} {speed / max(watts, 0.001):16.0f}", flush=True)
    time.sleep(2)
