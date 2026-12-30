"""Compare release builds on the same disposable Git checkouts."""
import argparse
import json
import math
import os
from pathlib import Path
import platform
import pty
import select
import shlex
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from workload import fixture, isolated, verify

PROFILES = {
    "smoke": (10, 1, 0),
    "normal": (100, 10, 0),
    "heavy": (500, 10, 1000),
    "stress": (1000, 50, 50),
    "extreme": (5000, 50, 50),
}
TARGETS = {100: (40, 400), 500: (None, 1500), 1000: (180, 3000)}
parser = argparse.ArgumentParser()
parser.add_argument("--counts", nargs="+", type=int, default=[100, 500, 1000])
parser.add_argument("--profile", choices=PROFILES)
parser.add_argument("--runs", type=int, default=30)
parser.add_argument("--full", action="store_true")
parser.add_argument("--wtgc", type=Path)
parser.add_argument("--baseline", type=Path)
parser.add_argument("--output", type=Path, help="Report stem for JSON and Markdown")
parser.add_argument("--gate", action="store_true", help="Check reference thresholds on the single-repo fixture")
args = parser.parse_args()
if args.runs < 1 or min(args.counts) < 1:
    parser.error("counts and runs must be positive")
if args.gate and (args.runs < 30 or not args.full or args.profile or set(args.counts) != set(TARGETS)):
    parser.error("the gate needs all default counts, --full and at least 30 runs")
wb = Path("target/release/wb").resolve(strict=True)
git = shutil.which("git")
results = []
failures = []
info = {"os": platform.system(), "arch": platform.machine(),
        "git": subprocess.check_output([git, "--version"], text=True).strip(),
        "version": subprocess.check_output([wb, "--version"], text=True).strip(),
        "profile": args.profile or "single", "runs": args.runs, "results": results,
        "failed_gates": failures}


def percentile(values, pct):
    return round(sorted(values)[math.ceil(pct * len(values)) - 1], 2)


def measure(cmd):
    start = time.perf_counter()
    with subprocess.Popen(cmd, env=env, stdout=subprocess.DEVNULL, cwd=root) as proc:
        _, status, usage = os.wait4(proc.pid, 0)
        proc.returncode = os.waitstatus_to_exitcode(status)
        if proc.returncode:
            raise RuntimeError(f"{cmd[0]} failed ({proc.returncode})")
    return ((time.perf_counter() - start) * 1000,
            usage.ru_maxrss / (1048576 if sys.platform == "darwin" else 1024),
            usage.ru_utime + usage.ru_stime)


def first_row():
    master, slave = pty.openpty()
    start = time.perf_counter()
    proc = subprocess.Popen([wb, "scan", root], env=env, cwd=root,
                            stdout=subprocess.DEVNULL, stderr=slave)
    try:
        data = b""
        while b"Checking  " not in data:
            if not select.select([master], [], [], 30)[0]:
                raise RuntimeError("missing first preview row")
            data += os.read(master, 8192)
        ms = (time.perf_counter() - start) * 1000
        while proc.poll() is None:
            if select.select([master], [], [], 0.05)[0]:
                os.read(master, 8192)
            if time.perf_counter() - start > 180:
                raise TimeoutError("preview timed out")
        if proc.returncode:
            raise RuntimeError("preview failed")
        return ms
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        os.close(master)
        os.close(slave)


def count_calls(cmd):
    counter.write_text("")
    instrumented = dict(env, PATH=str(tools) + os.pathsep + env["PATH"])
    subprocess.run(cmd, check=True, cwd=root, env=instrumented, stdout=subprocess.DEVNULL, timeout=900)
    return counter.stat().st_size


def report():
    header = ("entries", "tool", "median_ms", "p95_ms", "p99_ms", "rss_MiB",
              "cpu_s", "git_calls", "entries_per_s", "first_row_ms")
    unit = "sample" if args.runs == 1 else "samples"
    lines = ["# Woodbin load test", "", f"{info['version']} · {info['os']} {info['arch']} · {info['git']}",
             "", f"Profile {info['profile']} with {args.runs} {unit} per command.", "",
             "| " + " | ".join(header) + " |", "|" + "---|" * len(header)]
    for row in results:
        lines.append("| " + " | ".join(str(row.get(k, "-")) for k in header) + " |")
    lines += ["", "RSS comes from wait4. The Git counter runs separately. First row measures the terminal inventory preview.",
              "", *failures]
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.with_suffix(".json").write_text(json.dumps(info, indent=2) + "\n")
        args.output.with_suffix(".md").write_text("\n".join(lines) + "\n")


def compare(commands):
    timings = {name: [] for name in commands}
    for name, cmd in commands.items():
        # Check semantics before timing. A silently skipped repository is not a speedup.
        out = subprocess.check_output(cmd, cwd=root, env=env, timeout=900)
        if name.startswith(("wb-", "old-")):
            verify(json.loads(out), expected, name.endswith("quick"))
        elif name == "git-list":
            if out.count(b"worktree ") != count:
                raise AssertionError("incorrect Git inventory")
        elif name == "wtgc":
            data = json.loads(out)
            if data.get("dry_run") is not True or len(data["worktrees"]) != count:
                raise AssertionError("incorrect wtgc dry-run inventory")
    order = list(commands)
    for i in range(args.runs):
        for name in order:
            timings[name].append(measure(commands[name]))
        order = order[1:] + order[:1]
    for name, samples in timings.items():
        times, rss, cpu = zip(*samples)
        mid = statistics.median(times)
        row = dict(entries=count, tool=name, median_ms=round(mid, 2), p95_ms=percentile(times, 0.95),
                   rss_MiB=round(max(rss), 2), cpu_s=round(statistics.median(cpu), 4),
                   entries_per_s=round(count * 1000 / mid), git_calls=count_calls(commands[name]),
                   samples_ms=[round(t, 2) for t in times])
        if args.runs >= 100:
            row["p99_ms"] = percentile(times, 0.99)
        if name == "wb-full" and count == 100:
            row["first_row_ms"] = round(statistics.median(first_row() for _ in range(args.runs)), 2)
        if args.gate and name.startswith("wb-"):
            target = TARGETS[count][int(name == "wb-full")]
            if target and mid > target:
                failures.append(f"{count} {name} median exceeded {target} ms")
            if max(rss) >= 64 or row.get("first_row_ms", 0) >= 100:
                failures.append(f"{count} {name} memory or first row missed target")
        results.append(row)
        print({k: v for k, v in row.items() if k != "samples_ms"}, flush=True)
        report()


for count in ([PROFILES[args.profile][0]] if args.profile else sorted(args.counts)):
    with tempfile.TemporaryDirectory() as folder:
        base = Path(folder).resolve()
        env = isolated(base)
        tools = base / "tools"
        tools.mkdir()
        counter = base / "calls"
        wrapper = tools / "git"
        wrapper.write_text(f'#!/bin/sh\nprintf x >> {shlex.quote(str(counter))}\nexec {shlex.quote(git)} "$@"\n')
        wrapper.chmod(0o700)
        _, repos, files = PROFILES.get(args.profile, (count, 1, 0))
        root, expected = fixture(base, count, repos, bool(args.profile), files)
        commands = {}
        if repos == 1:
            commands["git-list"] = ["git", "-C", root / "project-0/main", "worktree", "list", "--porcelain", "-z"]
        for prefix, binary in [("wb", wb), ("old", args.baseline)]:
            if binary:
                commands[f"{prefix}-quick"] = [binary.resolve(), "scan", "--quick", "--json", root]
                if args.full:
                    commands[f"{prefix}-full"] = [binary.resolve(), "scan", "--sizes", "--json", root]
        if args.wtgc:
            commands["wtgc"] = [args.wtgc.resolve(), "clean", "--dry-run", "--json", "--scan-root", root]
        compare(commands)
if failures:
    sys.exit("\n".join(failures))
