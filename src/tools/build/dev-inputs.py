"""Give Cargo stable timestamps for the Docker builder's copied sources."""

import hashlib
import json
import os
from pathlib import Path
import time


def refresh(root: Path) -> None:
    # BuildKit restores file mtimes from the checkout. A branch switch or a
    # restored file can otherwise leave changed input older than its artifact.
    manifest = root / "target/debug/.citadel-inputs.json"
    previous = json.loads(manifest.read_text()) if manifest.exists() else {}
    current = {}
    now = time.time_ns()
    for directory, children, files in os.walk(root):
        if Path(directory) == root:
            children.remove("target")
        for name in files:
            path = Path(directory) / name
            key = str(path.relative_to(root))
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            old_digest, old_time = previous.get(key, (None, None))
            stamp = old_time if old_digest == digest else now
            os.utime(path, ns=(stamp, stamp), follow_symlinks=False)
            current[key] = (digest, stamp)

    # Record the inputs before Cargo runs. Even a failed build can leave
    # successfully compiled crates behind in the locked target cache.
    manifest.parent.mkdir(parents=True, exist_ok=True)
    temporary = manifest.with_suffix(".tmp")
    temporary.write_text(json.dumps(current))
    temporary.replace(manifest)


if __name__ == "__main__":
    refresh(Path("/source"))
