"""Wait for the run-scoped artifact listing used to discover a Pages upload."""
import json
import os
import subprocess
import sys
import time


def wait_for_upload(repository, run_id, name, upload_id):
    endpoint = f"repos/{repository}/actions/runs/{run_id}/artifacts?name={name}"
    for delay in (0, 1, 2, 4, 8, 10, 10):
        time.sleep(delay)
        try:
            result = json.loads(subprocess.check_output(["gh", "api", endpoint], timeout=10))
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
            continue
        if result["total_count"] == 0:
            continue
        items = result["artifacts"]
        if (result["total_count"] != 1 or len(items) != 1 or items[0]["name"] != name
                or str(items[0]["id"]) != upload_id or items[0]["expired"] is not False):
            raise ValueError(f"Unexpected or ambiguous Pages upload for {name} (expected ID {upload_id})")
        return
    raise RuntimeError(f"Pages upload {name} ({upload_id}) did not become visible. Retry the failed publication job.")


if __name__ == "__main__":
    wait_for_upload(os.environ["GITHUB_REPOSITORY"], os.environ["GITHUB_RUN_ID"], *sys.argv[1:])
