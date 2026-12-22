#!/usr/bin/env python3
"""Compare real-cadence Agent health across Linux processes, saving results locally."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime
import json
import os
from pathlib import Path
import runpy
import statistics
import subprocess
import time

fleet = runpy.run_path(str(Path(__file__).with_name("measure-mixed-fleet.py")))
MODES = ("signed", "bound", "edge")
RENEWAL_SECONDS = 570


def descriptors(pid):
    # The fixture has two persistent children, the Agent and the mock/relay.
    proc = Path("/proc") / str(pid)
    children = set()
    for task in (proc / "task").iterdir():
        try:
            children.update((task / "children").read_text().split())
        except FileNotFoundError:
            continue
    return sum(len(list((Path("/proc") / str(p) / "fd").iterdir()))
               for p in (pid, *children))


def measure(args, mode, size, cpus, database):
    env = dict(os.environ, CITADEL_TEST_HYBRID_TLS="1", CITADEL_TEST_FLEET_MODE=mode,
               CITADEL_TEST_FLEET_SIZE=str(size), CITADEL_TEST_IDLE_SECONDS=str(args.seconds))
    env.pop("CITADEL_TEST_FLEET_ROLE", None)
    env.pop("CITADEL_AGENT_TEST_DATABASE_URL", None)
    if mode == "edge":
        env["CITADEL_AGENT_TEST_DATABASE_URL"] = database
    command = ["taskset", "-c", cpus, args.binary.resolve(), "--ignored", "--exact",
               fleet["TEST"], "--nocapture"]
    log = args.output / f"{mode}-{size}.log"
    samples = []
    started = time.monotonic()
    with log.open("x") as output, subprocess.Popen(
            command, env=env, stdout=output, stderr=subprocess.STDOUT) as child:
        try:
            deadline = time.monotonic() + args.seconds + 135
            while child.poll() is None:
                if time.monotonic() > deadline:
                    raise RuntimeError(f"timeout in {log}")
                try:
                    child.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    try:
                        samples.append(descriptors(child.pid))
                    except FileNotFoundError:
                        pass
        finally:
            if child.poll() is None:
                child.kill()
                child.wait()
    # Include startup and sampling overhead for a conservative upper bound
    # on the age of every connection, including the first 30 seconds.
    wall_seconds = time.monotonic() - started
    return summarize(log, child.returncode, mode, size, cpus, args.seconds, wall_seconds, samples)


def summarize(log, returncode, mode, size, cpus, seconds, wall_seconds, samples):
    text = log.read_text()
    rows = [json.loads(line.removeprefix("measurement ")) for line in text.splitlines()
            if line.startswith("measurement ")]
    idle = [r for r in rows if r["phase"] == "idle"]
    if returncode or "1 passed" not in text or len(idle) != seconds // 10:
        raise RuntimeError(f"failed or incomplete run in {log}")
    steady = idle[3:] if len(idle) > 6 else idle
    elapsed = sum(r["us"] for r in steady) / 1e6
    limit = size * int(wall_seconds // RENEWAL_SECONDS) if mode == "bound" else 0
    result = dict(mode=mode, platforms=size, cpus=cpus, seconds=elapsed,
                  wall_seconds=wall_seconds, connection_limit=limit,
                  probes=sum(r["calls"] for r in idle),
                  extra_connections=sum(r["connections"] for r in idle),
                  descriptors=samples)
    for role in ("core", "agent"):
        rss = [r[role + "_rss_kib"] for r in steady]
        window = min(6, len(rss))
        result[role] = dict(
            cpu_s_min=sum(r[role + "_ticks"] for r in steady)
            * 60 / os.sysconf("SC_CLK_TCK") / elapsed,
            rss_kib=statistics.median(rss), peak_kib=max(rss),
            delta_kib=statistics.median(rss[-window:]) - statistics.median(rss[:window]))
    return result


def report(args, rows, status):
    lines = ["# Citadel idle health measurements", "",
             f"{status} · {datetime.now().astimezone():%F %T %Z}", "",
             "Each pair shows Core connector / Agent. CPU is seconds per minute. "
             "RSS is median MiB. Growth compares the first and last minute of samples. "
             "FDs include the relay and mock. Connections count new sockets after startup.", "",
             "| Platforms | Mode | Probes | CPU | RSS | Growth MiB | FDs | Connections |",
             "|---:|---|---:|---:|---:|---:|---:|---:|"]
    for row in rows:
        def pair(key, divisor):
            return " / ".join(f"{row[role][key]/divisor:.3f}" for role in ("core", "agent"))
        fds = row["descriptors"][3:] or row["descriptors"]
        fd_range = f"{min(fds)}–{max(fds)}" if fds else "unmeasured"
        connections = str(row["extra_connections"])
        if row["extra_connections"] > row["connection_limit"]:
            connections += f" (exceeds {row['connection_limit']})"
        lines.append(f"| {row['platforms']} | {row['mode']} | {row['probes']} | "
                     f"{pair('cpu_s_min', 1)} | {pair('rss_kib', 1024)} | "
                     f"{pair('delta_kib', 1024)} | {fd_range} | {connections} |")
    lines += ["", "Five-second health cadence with up to four concurrent probes. "
              "Edge also runs its native heartbeat. A bound socket renews after 570 seconds. "
              "The first 30 seconds are excluded from steady-state CPU and RSS on long runs. "
              "PostgreSQL and the simulated Docker daemon are excluded from CPU and RSS. "
              "Small RSS increases can reflect allocator retention."]
    (args.output / "report.md").write_text("\n".join(lines) + "\n")
    (args.output / "results.json").write_text(json.dumps(rows, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--seconds", type=int, default=1800)
    parser.add_argument("--cpus", nargs=3, default=["0,1", "2,3", "4,5"])
    args = parser.parse_args()
    if not 10 <= args.seconds <= 7200 or args.seconds % 10:
        parser.error("use a multiple of ten seconds between 10 and 7200")
    args.output.mkdir(mode=0o700, parents=True, exist_ok=False)
    results, errors = [], []
    try:
        with fleet["database"]() as fresh, ThreadPoolExecutor(max_workers=3) as executor:
            for index, size in enumerate((1, 10, 100)):
                report(args, results, f"Running {size} platforms per mode")
                db = fresh()
                futures = [executor.submit(measure, args, mode, size, args.cpus[(i + index) % 3],
                                           db if mode == "edge" else None)
                           for i, mode in enumerate(MODES)]
                for future in futures:
                    try:
                        row = future.result()
                        results.append(row)
                        if row["extra_connections"] > row["connection_limit"]:
                            errors.append(f"{row['mode']} at {size} platforms opened "
                                          f"{row['extra_connections']} extra connections "
                                          f"(limit {row['connection_limit']})")
                    except Exception as error:
                        errors.append(str(error))
                        print(error, flush=True)
                if errors and not results:
                    break
        if errors:
            raise RuntimeError(errors)
    except BaseException:
        report(args, results, "Incomplete. Check the run logs")
        raise
    report(args, results, "Completed all nine runs")


if __name__ == "__main__":
    main()
