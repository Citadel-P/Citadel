"""Synchronize the Linux installer's Compose pin with the reviewed template."""
import argparse
import hashlib
from pathlib import Path
import re

INSTALL = Path(__file__).resolve().parents[3] / "deploy/install"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Fail on a stale pin without writing")
    args = parser.parse_args()
    compose = (INSTALL / "docker-compose.yml").read_bytes()
    if compose != compose.rstrip(b"\n") + b"\n" or b"\r" in compose:
        parser.error("Use LF line endings and one final newline in docker-compose.yml")
    installer = INSTALL / "install.sh"
    script = installer.read_text()
    pin = "compose_sha256=" + hashlib.sha256(compose).hexdigest()
    updated, count = re.subn(r"^compose_sha256=[0-9a-f]{64}$", pin, script, flags=re.MULTILINE)
    if count != 1:
        parser.error("Expected one compose_sha256 assignment in install.sh")
    if updated != script:
        if args.check:
            parser.error("Stale Compose pin. Run python3 src/tools/dev/installer_checksum.py")
        installer.write_text(updated)


if __name__ == "__main__":
    main()
