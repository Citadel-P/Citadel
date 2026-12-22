#!/usr/bin/env python3
"""Rotate Linux release fixtures over the same workloads and CPU allocation."""

import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import secrets
import statistics
import subprocess
import sys
import time

TEST = "direct::performance_test::mixed_fleet"
POSTGRES = "postgres@sha256:cac45fb483caee3668946088a1c0532db89d5285c28dbfeac889b4068296e06f"


@contextmanager
def database():
    """Never use the caller's PostgreSQL connection. Each run gets a fresh database."""
    password = secrets.token_hex(16)
    container = subprocess.check_output(
        ["docker", "run", "--rm", "-d", "--tmpfs", "/var/lib/postgresql",
         "-e", "POSTGRES_PASSWORD", "-p", "127.0.0.1::5432", POSTGRES],
        env={**os.environ, "POSTGRES_PASSWORD": password}, text=True,
    ).strip()
    try:
        exec_db = ["docker", "exec", container]
        for _ in range(60):
            if subprocess.run([*exec_db, "pg_isready", "-h", "127.0.0.1"],
                              stdout=subprocess.DEVNULL).returncode == 0:
                break
            time.sleep(0.5)
        else:
            raise RuntimeError("disposable PostgreSQL failed to start")
        port = subprocess.check_output(["docker", "port", container, "5432/tcp"],
                                       text=True).strip().split(":")[-1]

        def fresh():
            name = "fleet_" + secrets.token_hex(6)
            subprocess.run([*exec_db, "createdb", "-U", "postgres", name], check=True)
            return f"postgres://postgres:{password}@127.0.0.1:{port}/{name}"

        yield fresh
    finally:
        subprocess.run(["docker", "rm", "-f", container], check=True, stdout=subprocess.DEVNULL)


def run(binary, mode, size, fresh):
    env = dict(os.environ, CITADEL_TEST_HYBRID_TLS="1", CITADEL_TEST_FLEET_MODE=mode,
               CITADEL_TEST_FLEET_SIZE=str(size))
    env.pop("CITADEL_TEST_FLEET_ROLE", None)
    env.pop("CITADEL_TEST_IDLE_SECONDS", None)
    env.pop("CITADEL_AGENT_TEST_DATABASE_URL", None)
    if mode == "edge":
        env["CITADEL_AGENT_TEST_DATABASE_URL"] = fresh()
    try:
        result = subprocess.run([binary, "--ignored", "--exact", TEST, "--nocapture"],
                                text=True, env=env, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT, timeout=150)
        output = result.stdout
        failure = f"fixture exited with status {result.returncode}" if result.returncode else None
    except subprocess.TimeoutExpired as error:
        # TimeoutExpired can carry bytes even when text=True. The last line
        # may be truncated in the middle of a measurement or UTF-8 character.
        partial = error.stdout or b""
        if isinstance(partial, bytes):
            partial = partial.decode(errors="replace")
        output = partial.rpartition("\n")[0]
        failure = f"fixture timed out after {error.timeout} seconds"

    rows, invalid = parse_phases(output, mode, size)
    if invalid:
        failure = f"{failure}, {invalid}" if failure else invalid
    if not failure and "1 passed" not in output:
        failure = "missing successful test result"
    if failure:
        print(output, file=sys.stderr)
    return rows, failure


def parse_phases(output, mode, size):
    # Older comparison executables printed a sample before checking the
    # socket count. Only retain the validated prefix of each invocation.
    expected = {}
    if mode == "edge":
        expected.update(database=None, enroll=size + 1)
    expected.update(cold=0 if mode == "edge" else size + 1,
                    inventory=0, mixed=0, reconnect=size + 1)
    phases = iter(expected)
    rows = {}
    for line in output.splitlines():
        try:
            if line.startswith("enrollment_setup_us="):
                phase = "database"
                row = {"us": int(line.split("=", 1)[1])}
            elif line.startswith("measurement "):
                row = json.loads(line.removeprefix("measurement "))
                phase = row.pop("phase")
            else:
                continue
            if phase != next(phases, None) or phase not in expected:
                return rows, f"unexpected phase {phase}"
            if phase != "database":
                sockets = row["connections"]
                if sockets != expected[phase]:
                    return rows, f"{phase} expected {expected[phase]} connections, got {sockets}"
                latencies = row.pop("refresh_p50_p95_p99_us")
                if len(latencies) != (3 if phase == "mixed" else 0):
                    return rows, f"invalid {phase} latency sample"
                for label, value in zip(("p50", "p95", "p99"), latencies):
                    row[f"refresh_{label}_us"] = value
                if any(type(value) is not int or value < 0 for value in row.values()):
                    return rows, f"invalid {phase} counter"
                for role in ("core", "agent"):
                    row[f"{role}_seconds"] = row.pop(f"{role}_ticks") / os.sysconf("SC_CLK_TCK")
                row["bytes_per_call"] = (row["sent"] + row["received"]) / row["calls"]
                row["calls_per_second"] = row["calls"] * 1_000_000 / row["us"]
            rows[phase] = row
        except (KeyError, TypeError, ValueError, ZeroDivisionError, AttributeError) as error:
            return rows, f"invalid measurement: {error}"
    missing = next(phases, None)
    return rows, f"missing {missing} phase" if missing else None


def phase_medians(series, requested):
    if len(series) != requested or not series:
        return {}
    return {
        phase: {key: statistics.median(row[phase][key] for row in series) for key in first}
        for phase, first in series[0].items()
        if all(phase in row and row[phase].keys() == first.keys() for row in series)
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--size", type=int, choices=[1, 10, 100], default=100)
    parser.add_argument("--runs", type=int, default=5)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    binaries = {"candidate": args.candidate.resolve()}
    if args.baseline:
        binaries["baseline"] = args.baseline.resolve()
    hashes = {k: hashlib.sha256(v.read_bytes()).hexdigest() for k, v in binaries.items()}
    if len(set(hashes.values())) != len(hashes):
        parser.error("provide distinct executables")
    order = [(build, mode) for mode in ("signed", "bound", "edge") for build in binaries]
    samples = {f"{build}_{mode}": [] for build, mode in order}
    failures = []
    with database() as fresh:
        for index in range(args.runs + 1):
            for build, mode in order:
                print(index or "warmup", build, mode, file=sys.stderr, flush=True)
                rows, failure = run(binaries[build], mode, args.size, fresh)
                if failure:
                    failures.append(dict(build=build, mode=mode, round=index, reason=failure))
                if index:
                    samples[f"{build}_{mode}"].append(rows)
            order = order[1:] + order[:1]
    # Keep completed phases when a later one fails, but never aggregate an
    # incomplete series or let a failed run return success.
    medians = {label: phase_medians(series, args.runs) for label, series in samples.items()}
    print(json.dumps(dict(platforms=args.size, cpus=sorted(os.sched_getaffinity(0)),
                          sha256=hashes, failures=failures, medians=medians, runs=samples), indent=2))
    if failures:
        sys.exit("Some fleet runs failed. See failures in JSON. Round zero is warmup.")


if __name__ == "__main__":
    main()
