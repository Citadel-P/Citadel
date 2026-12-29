"""Fresh installation with isolated files and no network or Docker daemon."""
from pathlib import Path
import json
import os
import shutil
import stat
import subprocess
import tempfile
import unittest

INSTALL = Path(__file__).resolve().parents[2] / "deploy/install"


class InstallerTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.directory = self.root / "citadel"
        self.download = self.root / "download"
        self.download.write_bytes((INSTALL / "docker-compose.yml").read_bytes())
        # Keep test overrides out of the privileged installer. Only fixture tools
        # are on PATH, so an unexpected command cannot reach a real Docker host.
        for tool in ("env", "mkdir", "chmod", "sha256sum", "openssl", "uname", "cat"):
            (self.root / tool).symlink_to(shutil.which(tool))
        self.tool("id", "echo 0")
        self.tool("stat", 'case "$2" in %u) echo 0;; %a) echo 700;; esac')
        self.tool("curl", 'cat "${0%/*}/download"')
        self.tool("docker", '''fixture="${0%/*}"
[ "$1 $2" = "--host unix:///var/run/docker.sock" ]
[ -z "${PG_PASSWORD-}${COMPOSE_FILE-}${CITADEL_IMAGE-}${DOCKER_CONTEXT-}" ]
shift 2
case "$*" in
    "info --format {{.OSType}}") echo linux ;;
    "compose version --short") cat "$fixture/version" ;;
    "ps -aq --filter label=com.docker.compose.project=citadel") cat "$fixture/containers" ;;
    "volume ls -q --filter "*) cat "$fixture/volumes" ;;
    "compose up -d --wait")
        [ "$PWD" = "$fixture/citadel" ]
        echo started >> "$fixture/attempts"
        [ ! -e "$fixture/fail-start" ] ;;
    *) exit 2 ;;
esac''')
        (self.root / "version").write_text("v2.30.0")
        for file in ("volumes", "containers", "attempts"):
            (self.root / file).touch()
        script = (INSTALL / "install.sh").read_text()
        script = script.replace("/opt", str(self.root))
        self.srv = self.root / "srv"
        script = script.replace("/srv", str(self.srv))
        start = script.index("PATH=")
        script = script[:start] + f"PATH={self.root}" + script[script.index("\n", start):]
        self.script = self.root / "install.sh"
        self.script.write_text(script)

    def tool(self, name, body):
        path = self.root / name
        path.write_text("#!/bin/sh\nset -eu\n" + body + "\n")
        path.chmod(0o700)

    def install(self, error=None):
        result = subprocess.run(
            ["/bin/sh", self.script], capture_output=True, text=True, timeout=10,
            env=dict(os.environ, COMPOSE_FILE="other.yml", PG_PASSWORD="ignored",
                     CITADEL_IMAGE="other", DOCKER_CONTEXT="remote"),
        )
        if error:
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(error, result.stderr)
        else:
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("http://localhost:18000", result.stdout)
        return result.stdout + result.stderr

    def test_installs_checked_in_compose_and_never_replaces_credentials(self):
        output = self.install()
        env = self.directory / ".env"
        compose = self.directory / "docker-compose.yml"
        self.assertEqual(compose.read_bytes(), self.download.read_bytes())
        self.assertEqual(stat.S_IMODE(self.directory.stat().st_mode), 0o700)
        self.assertEqual(stat.S_IMODE(env.stat().st_mode), 0o600)
        settings = env.read_text()
        password, roots = settings.splitlines()
        self.assertRegex(password, r"^PG_PASSWORD=[0-9a-f]{64}$")
        self.assertNotIn(password.split("=")[1], output)
        directory = self.srv / "citadel/stacks"
        self.assertEqual(stat.S_IMODE(directory.stat().st_mode), 0o700)
        self.assertEqual(json.loads(roots.removeprefix("CITADEL_STACK_HOST_ROOTS=")), [
            dict(id="default", hostPath=str(directory), executorPath="/mnt/stack-roots/default", access="readWrite")
        ])
        self.install("already exists")
        self.assertEqual(env.read_text(), settings)
        self.assertEqual((self.root / "attempts").read_text(), "started\n")

    def test_rejects_bad_download_and_old_compose_before_writing(self):
        self.download.write_text("invalid")
        self.install("checksum mismatch")
        (self.root / "version").write_text("2.29.7")
        self.install("2.30 or newer")
        self.assertFalse(self.directory.exists())

    def test_refuses_existing_or_redirected_stack_storage(self):
        stacks = self.srv / "citadel/stacks"
        stacks.mkdir(parents=True)
        (stacks / "original").write_text("keep")
        self.install("Existing files were left untouched")
        self.assertEqual((stacks / "original").read_text(), "keep")
        (self.srv / "citadel").rename(self.srv / "existing")
        (self.srv / "citadel").symlink_to(self.root)
        self.install("root-owned")
        self.assertFalse((self.root / "stacks").exists())
        self.assertFalse(self.directory.exists())

    def test_refuses_stopped_project_or_retained_data(self):
        for file in ("containers", "volumes"):
            with self.subTest(file=file):
                (self.root / file).write_text("existing")
                self.install("existing Citadel")
                self.assertFalse(self.directory.exists())
                (self.root / file).write_text("")

    def test_refuses_untrusted_parent_and_dangling_install_link(self):
        self.tool("stat", 'case "$2" in %u) echo 0;; %a) echo 777;; esac')
        self.install("root-owned")
        self.directory.symlink_to(self.root / "missing")
        self.install("already exists")
        self.assertTrue(self.directory.is_symlink())
        self.assertFalse((self.root / "missing").exists())

    def test_keeps_files_when_startup_fails(self):
        (self.root / "version").write_text("5.5.1")
        (self.root / "fail-start").touch()
        self.install("Startup failed")
        self.assertTrue((self.directory / ".env").exists())
        self.assertTrue((self.directory / "docker-compose.yml").exists())
        self.assertEqual((self.root / "attempts").read_text(), "started\n")
