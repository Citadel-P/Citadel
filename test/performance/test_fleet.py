"""Reporting regressions using fixture output only. No Docker or benchmark required."""
import contextlib
import io
import json
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

MIXED = runpy.run_path(str(Path(__file__).with_name("measure-mixed-fleet.py")))
IDLE = runpy.run_path(str(Path(__file__).with_name("measure-idle-fleet.py")))


def measurement(phase, connections):
    row = dict(phase=phase, connections=connections, calls=200, us=10_000_000,
               sent=100, received=100, core_ticks=1, agent_ticks=1,
               core_rss_kib=100, agent_rss_kib=100,
               refresh_p50_p95_p99_us=[10, 20, 30] if phase == "mixed" else [])
    return "measurement " + json.dumps(row) + "\n"


class MixedFleet(unittest.TestCase):
    def comparison(self, fault, target="edge"):
        attempts = 0

        def fixture(command, *, env, **kwargs):
            nonlocal attempts
            mode = env["CITADEL_TEST_FLEET_MODE"]
            if mode == target:
                attempts += 1
            fail = mode == target and attempts == 2  # First run after warmup.
            edge = mode == "edge"
            output = "enrollment_setup_us=20\n" if edge else ""
            phases = [("enroll", 101)] if edge else []
            phases += [("cold", 0 if edge else 101), ("inventory", 0),
                       ("mixed", 0), ("reconnect", 101)]
            for phase, sockets in phases:
                if fail and fault == phase:
                    output += measurement(phase, sockets + 1)
                    return subprocess.CompletedProcess(command, 1, output)
                if fail and fault == "timeout" and phase == "reconnect":
                    partial = output.encode() + b'measurement {"phase":"reconn'
                    raise subprocess.TimeoutExpired(command, 150, output=partial)
                output += measurement(phase, sockets)
            return subprocess.CompletedProcess(command, 0, output + "1 passed\n")

        main = MIXED["main"]
        stdout = io.StringIO()
        with (patch.dict(main.__globals__, database=lambda: contextlib.nullcontext(lambda: "db")),
              patch.object(sys, "argv", ["mixed", __file__, "--runs", "2"]),
              patch("subprocess.run", fixture), contextlib.redirect_stdout(stdout),
              contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as exit_code):
            main()
        self.assertTrue(exit_code.exception.code)
        data = json.loads(stdout.getvalue())
        failure, = data["failures"]
        self.assertEqual((failure["build"], failure["mode"], failure["round"]),
                         ("candidate", target, 1))
        self.assertIn("reconnect", data["medians"]["candidate_signed"])
        self.assertEqual(len(data["runs"][f"candidate_{target}"]), 2)
        return data

    def test_invalid_socket_count_excludes_failed_phase(self):
        for phase in ("mixed", "reconnect", "cold", "inventory", "enroll"):
            with self.subTest(phase=phase):
                data = self.comparison(phase)
                phases = ["database", "enroll", "cold", "inventory", "mixed", "reconnect"]
                valid = phases[:phases.index(phase)]
                self.assertEqual(list(data["medians"]["candidate_edge"]), valid)
                self.assertEqual(list(data["runs"]["candidate_edge"][0]), valid)

    def test_timeout_keeps_complete_lines_and_prior_rounds(self):
        data = self.comparison("timeout")
        self.assertIn("150", data["failures"][0]["reason"])
        self.assertIn("mixed", data["medians"]["candidate_edge"])
        self.assertNotIn("reconnect", data["medians"]["candidate_edge"])

    def test_bound_reconnect_cannot_publish_102_connections(self):
        data = self.comparison("reconnect", target="bound")
        self.assertIn("expected 101 connections, got 102", data["failures"][0]["reason"])
        self.assertIn("mixed", data["medians"]["candidate_bound"])
        self.assertNotIn("reconnect", data["medians"]["candidate_bound"])

    def test_no_median_for_missing_rounds(self):
        self.assertEqual(MIXED["phase_medians"]([], 2), {})
        self.assertEqual(MIXED["phase_medians"]([{"cold": {"us": 1}}], 2), {})


class IdleFleet(unittest.TestCase):
    def simulate(self, churn, duration=1800, fail=False):
        def fixture(args, mode, size, cpus, database):
            count = churn.get(mode, 0) if size == 100 else 0
            log = args.output / f"{mode}-{size}.log"
            log.write_text(measurement("idle", count) + measurement("idle", 0) * 179 + "1 passed\n")
            return IDLE["summarize"](log, 0, mode, size, cpus, args.seconds, duration, [])

        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "results"
            main = IDLE["main"]
            with (patch.dict(IDLE["fleet"], database=lambda: contextlib.nullcontext(lambda: "db")),
                  patch.dict(main.__globals__, measure=fixture),
                  patch.object(sys, "argv", ["idle", __file__, str(out)])):
                if fail:
                    with self.assertRaisesRegex(RuntimeError, "extra connections"):
                        main()
                else:
                    main()
            return (out / "report.md").read_text(), json.loads((out / "results.json").read_text())

    def test_unmeasured_descriptors_and_allowed_renewals(self):
        report, rows = self.simulate({"bound": 300})
        self.assertIn("unmeasured", report)
        self.assertNotIn("exceeds", report)
        self.assertEqual(rows[-2]["connection_limit"], 300)

    def test_budget_accounts_for_slow_runs(self):
        _, rows = self.simulate({"bound": 400}, duration=2281)
        self.assertEqual(rows[-2]["connection_limit"], 400)

    def test_churn_fails_but_retains_raw_counts(self):
        report, rows = self.simulate({"bound": 18000, "signed": 1, "edge": 1}, fail=True)
        self.assertEqual(report.count("exceeds 0"), 2)
        self.assertIn("18000 (exceeds 300)", report)
        self.assertEqual(rows[-2]["extra_connections"], 18000)


if __name__ == "__main__":
    unittest.main()
