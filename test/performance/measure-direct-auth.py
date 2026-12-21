#!/usr/bin/env python3
"""Compare release builds of the disposable Direct inventory fixture."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import statistics
import subprocess

TEST = "direct::session::binding_test::physical_connection_binding"
SAMPLE = re.compile(
    r"1024 inventory calls, concurrency 16, (signed|mutual), "
    r"([0-9.]+)(ms|s), p50/p95/p99 (\d+)/(\d+)/(\d+) us"
)


def run(binary, test):
    result = subprocess.run(
        [str(binary), "--exact", test, "--nocapture"],
        env={**os.environ, "CITADEL_TEST_HYBRID_TLS": "1", "CITADEL_COMPARE_SIGNED": "1"},
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        timeout=100,
    )
    rows = SAMPLE.findall(result.stdout)
    if result.returncode or [r[0] for r in rows] != ["signed", "mutual"]:
        raise RuntimeError(result.stdout)
    cpu = dict(re.findall(r"inventory (signed|mutual) process ticks (\d+)", result.stdout))
    samples = {}
    for mode, value, unit, p50, p95, p99 in rows:
        seconds = float(value) / (1000 if unit == "ms" else 1)
        samples[mode] = dict(
            seconds=seconds,
            calls_per_second=1024 / seconds,
            p50_us=int(p50),
            p95_us=int(p95),
            p99_us=int(p99),
            failed_calls=0,
        )
        if mode in cpu:
            samples[mode]["process_cpu_us_per_call"] = (
                int(cpu[mode]) * 1_000_000 / os.sysconf("SC_CLK_TCK") / 1024
            )
    return samples


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--integrated-baseline", action="store_true",
                        help="include the bound series from an integrated baseline")
    parser.add_argument("--follow-up", type=Path,
                        help="include a third integrated build in the rotation")
    args = parser.parse_args()
    binaries = [args.baseline.resolve(), args.candidate.resolve()]
    if args.follow_up:
        binaries.append(args.follow_up.resolve())
    fingerprints = [hashlib.sha256(path.read_bytes()).hexdigest() for path in binaries]
    if len(set(fingerprints)) != len(binaries):
        parser.error("provide distinct builds")
    tests = []
    for index, binary in enumerate(binaries):
        names = subprocess.check_output([str(binary), "--list"], text=True, timeout=10)
        test = TEST
        if index == 0 and not args.integrated_baseline and TEST not in names:
            test = TEST.replace("::session::", "::")
        if f"{test}: test" not in names.splitlines():
            parser.error(f"{binary} does not contain the required fixture {test}")
        tests.append(test)
    for binary, test in zip(binaries, tests):
        run(binary, test)
    series = {}
    labels = [("baseline_signed", "baseline_bound" if args.integrated_baseline else None),
              ("candidate_signed", "experimental_bound"),
              ("follow_up_signed", "follow_up_bound")]
    for iteration in range(5):
        for offset in range(len(binaries)):
            index = (iteration + offset) % len(binaries)
            rows = run(binaries[index], tests[index])
            signed, bound = labels[index]
            series.setdefault(signed, []).append(rows["signed"])
            if bound:
                series.setdefault(bound, []).append(rows["mutual"])
    medians = {
        label: {k: statistics.median(row[k] for row in rows) for k in rows[0]}
        for label, rows in series.items()
    }
    print(json.dumps(dict(host=platform.platform(), binary_sha256=fingerprints,
                          medians=medians, runs=series), indent=2))


if __name__ == "__main__":
    main()
