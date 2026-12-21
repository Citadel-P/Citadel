#!/usr/bin/env python3
"""Measure the loopback Direct health fixture in separate Linux processes."""
import argparse
import json
import os
from pathlib import Path
import re
import statistics
import subprocess
import time


def snapshot(pid):
    proc = Path("/proc") / str(pid)
    fields = (proc / "stat").read_text().rsplit(") ", 1)[1].split()
    if fields[0] == "Z":
        return None
    status = (proc / "status").read_text()
    rss = re.search(r"VmRSS:\s+(\d+)", status)
    if rss is None:
        return None
    return {
        "elapsed": time.monotonic(),
        "cpu_seconds": (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK"),
        "rss_kib": int(rss[1]),
        "fds": len(list((proc / "fd").iterdir())),
    }


def measure(binary, size, accelerated, bound):
    env = dict(os.environ, CITADEL_TEST_HYBRID_TLS="1", CITADEL_TEST_FLEET_SIZE=str(size))
    env.pop("CITADEL_TEST_ACCELERATED", None)
    env.pop("CITADEL_TEST_BOUND_FLEET", None)
    if bound:
        env["CITADEL_TEST_BOUND_FLEET"] = "1"
    if accelerated:
        env["CITADEL_TEST_ACCELERATED"] = "1"
    command = [binary, "--ignored", "--exact", "direct::fleet_test::signed_health", "--nocapture"]
    samples = []
    start = time.monotonic()
    with subprocess.Popen(command, env=env, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True) as process:
        try:
            while process.poll() is None:
                if time.monotonic() - start > 720:
                    raise TimeoutError("health fixture exceeded 12 minutes")
                try:
                    row = snapshot(process.pid)
                except (FileNotFoundError, ProcessLookupError):
                    break
                if row is not None:
                    row["elapsed"] -= start
                    samples.append(row)
                time.sleep(0.01 if accelerated else 1)
            output, _ = process.communicate(timeout=5)
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
    summary = next((s for s in output.splitlines() if s.startswith(f"targets={size} ")), None)
    if process.returncode or not summary or not samples:
        raise RuntimeError(output)
    # Older binaries ignore the bound flag and still emit a signed result.
    mode = re.search(r"\bbound=(true|false)\b", summary)
    if (mode is None and bound) or (mode and mode[1] != str(bound).lower()):
        raise RuntimeError(f"Fixture did not run the requested authentication mode: {summary}")
    result = {"fixture": summary, "sampled_peak_rss_kib": max(r["rss_kib"] for r in samples)}
    if not accelerated:
        # Exclude startup and shutdown. Retain the first stream renewal.
        steady = [r for r in samples if 30 <= r["elapsed"] <= 590]
        if len(steady) < 2:
            raise RuntimeError("Insufficient steady-state samples")
        first, last = steady[0], steady[-1]
        result.update(
            median_rss_kib=statistics.median(r["rss_kib"] for r in steady),
            fd_range=[min(r["fds"] for r in steady), max(r["fds"] for r in steady)],
            cpu_seconds_per_minute=60 * (last["cpu_seconds"] - first["cpu_seconds"])
            / (last["elapsed"] - first["elapsed"]),
        )
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--accelerated", action="store_true")
    parser.add_argument("--size", type=int, choices=[1, 10, 100])
    parser.add_argument("--bound", action="store_true")
    args = parser.parse_args()
    for size in ([args.size] if args.size else [1, 10, 100]):
        print(json.dumps(measure(args.binary.resolve(), size, args.accelerated, args.bound)), flush=True)
