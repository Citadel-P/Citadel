"""Summarize elapsed wall time and the latest result of each release job."""
from datetime import datetime
import json
import sys


def duration(start, end):
    minutes, seconds = divmod(int((end - start).total_seconds()), 60)
    return f"{minutes}m {seconds:02}s"


def summary(pages):
    jobs = []
    for page in pages:
        for job in page["jobs"]:
            if job["conclusion"] in (None, "skipped") or not job["started_at"] or not job["completed_at"]:
                continue
            start = datetime.fromisoformat(job["started_at"].replace("Z", "+00:00"))
            end = datetime.fromisoformat(job["completed_at"].replace("Z", "+00:00"))
            jobs.append((start, end, job["name"], job["conclusion"]))
    if not jobs:
        return "No completed jobs reported."
    elapsed = duration(min(j[0] for j in jobs), max(j[1] for j in jobs))
    lines = ["## Release timing", "", f"Elapsed between first start and last finish: **{elapsed}**.",
             "Parallel jobs overlap. Retries show the latest result for each job.", "",
             "| Job | Result | Duration |", "| --- | --- | ---: |"]
    for start, end, name, result in sorted(jobs, key=lambda j: j[1] - j[0], reverse=True):
        lines.append(f"| {name} | {result} | {duration(start, end)} |")
    return "\n".join(lines)


if __name__ == "__main__":
    print(summary(json.load(sys.stdin)))
