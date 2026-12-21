#!/usr/bin/env python3
"""Compare two release builds of the disposable Direct inventory fixture."""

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
    samples = {}
    for mode, value, unit, p50, p95, p99 in rows:
        seconds = float(value) / (1000 if unit == "ms" else 1)
        samples[mode] = dict(
            seconds=seconds,
            calls_per_second=1024 / seconds,
            p50_us=int(p50),
            p95_us=int(p95),
            p99_us=int(p99),
        )
    return samples


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    args = parser.parse_args()
    binaries = [args.baseline.resolve(), args.candidate.resolve()]
    fingerprints = [hashlib.sha256(path.read_bytes()).hexdigest() for path in binaries]
    if fingerprints[0] == fingerprints[1]:
        parser.error("baseline and candidate must be distinct builds")
    tests = []
    for index, binary in enumerate(binaries):
        names = subprocess.check_output([str(binary), "--list"], text=True, timeout=10)
        test = TEST
        if index == 0 and TEST not in names:
            test = TEST.replace("::session::", "::")
        if f"{test}: test" not in names.splitlines():
            parser.error(f"{binary} does not contain the required fixture {test}")
        tests.append(test)
    for binary, test in zip(binaries, tests):
        run(binary, test)
    series = {"baseline_signed": [], "candidate_signed": [], "experimental_bound": []}
    for iteration in range(5):
        for index in ([0, 1] if iteration % 2 == 0 else [1, 0]):
            rows = run(binaries[index], tests[index])
            if index == 0:
                series["baseline_signed"].append(rows["signed"])
            else:
                series["candidate_signed"].append(rows["signed"])
                series["experimental_bound"].append(rows["mutual"])
    medians = {
        label: {k: statistics.median(row[k] for row in rows) for k in rows[0]}
        for label, rows in series.items()
    }
    print(json.dumps(dict(host=platform.platform(), binary_sha256=fingerprints,
                          medians=medians, runs=series), indent=2))


if __name__ == "__main__":
    main()
