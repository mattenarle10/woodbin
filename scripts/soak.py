"""Repeat concurrent scans with a known answer. No user checkouts are accepted."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import resource
import shutil
import subprocess
import sys
import tempfile
import time
from workload import fixture, isolated, verify

parser = argparse.ArgumentParser()
parser.add_argument("--seconds", type=int, default=1800)
parser.add_argument("--workers", type=int, choices=range(1, 5), default=4)
parser.add_argument("--count", type=int, default=100)
parser.add_argument("--repos", type=int, default=10)
parser.add_argument("--interval", type=float, default=6)
args = parser.parse_args()
if not 0 < args.seconds or not 1 <= args.count <= 1000 or args.interval < 0:
    parser.error("invalid duration, fixture size or interval")


def scan(quick):
    cmd = [binary, "scan", "--json", "--quick" if quick else "--sizes", root]
    out = subprocess.run(cmd, env=env, cwd=base, timeout=120, capture_output=True, check=True)
    return json.loads(out.stdout)


with tempfile.TemporaryDirectory() as directory:
    base = Path(directory).resolve()
    binary = shutil.copy2("target/release/wb", base / "wb")
    root, expected = fixture(base, args.count, args.repos, mixed=True, files=32)
    env = isolated(base)
    start = time.monotonic()
    waves = rechecks = 0
    print(json.dumps(vars(args)), flush=True)
    with ThreadPoolExecutor(max_workers=args.workers) as pool:
        while time.monotonic() - start < args.seconds:
            tick = time.monotonic()
            modes = [(i + waves) % 2 == 1 for i in range(args.workers)]
            reports = list(pool.map(scan, modes))
            busy = set()
            for report, quick in zip(reports, modes):
                busy.update(verify(report, expected, quick, concurrent=args.workers > 1))
            if busy:
                rechecks += 1
                print(json.dumps({"wave": waves + 1, "recheck": sorted(
                    str(Path(name).relative_to(root)) for name in busy)}), flush=True)
                verify(scan(False), expected)
            waves += 1
            if waves == 1 or waves % 10 == 0:
                print(json.dumps({"elapsed_s": round(time.monotonic() - start, 2),
                                  "scans": waves * args.workers,
                                  "wave_ms": round((time.monotonic() - tick) * 1000),
                                  "peak_child_MiB": round(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss /
                                                          (1048576 if sys.platform == "darwin" else 1024), 2)}), flush=True)
            time.sleep(max(0, min(args.interval - (time.monotonic() - tick), start + args.seconds - time.monotonic())))
    assert not (base / "state").exists()
    print(json.dumps({"passed": True, "scans": waves * args.workers, "rechecks": rechecks,
                      "seconds": round(time.monotonic() - start, 2)}), flush=True)
