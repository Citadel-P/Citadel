#!/usr/bin/env python3
"""Exercise an eligible published Core transition on a disposable Docker daemon.

Uses real signatures, review/approval, replacement and checkpoint restore. It does
not bypass migration, signature or protocol compatibility checks.
"""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import secrets
import signal
import tempfile
import time
import uuid

spec = importlib.util.spec_from_file_location(
    "registration", Path(__file__).with_name("test-update-registration.py"))
registration = importlib.util.module_from_spec(spec)
spec.loader.exec_module(registration)
require = registration.require


class UpgradeFixture(registration.Fixture):
    installation = "/opt/citadel-upgrade"
    state = "/opt/citadel-upgrade-state"
    project = "citadel_upgrade"
    extra_environment = ""
    compose_file = registration.ROOT / "deploy/install/docker-compose.yml"

    def json_command(self, *args):
        return json.loads(self.docker(*args, timeout=600).stdout)

    def http(self, path, data=None, token=None, *, optional=False):
        args = ["wget", "-qO-", "--timeout=30", "--tries=1", "--header=Content-Type: application/json"]
        if token:
            args += ["--header=Authorization: Bearer " + token]
        if data is not None:
            args += ["--post-data=" + json.dumps(data)]
        result = self.execute(*args, "http://127.0.0.1:18000/api/v1/" + path,
                              timeout=45, check=False)
        if optional and result.returncode:
            return None
        require(result.returncode == 0, f"Fixture HTTP request failed at {path}; response withheld")
        return json.loads(result.stdout)

    def http_failure(self, path, data, token, expected_status=409):
        import re
        result = self.execute("wget", "-S", "-O-", "--timeout=30", "--tries=1",
                              "--header=Content-Type: application/json",
                              "--header=Authorization: Bearer " + token,
                              "--post-data=" + json.dumps(data),
                              "http://127.0.0.1:18000/api/v1/" + path,
                              timeout=45, check=False)
        statuses = re.findall(rb"HTTP/\S+\s+(\d{3})", result.stderr)
        require(statuses and int(statuses[-1]) == expected_status,
                f"Expected HTTP {expected_status} at {path}; response withheld")

    def login(self, password, *, optional=False):
        result = self.http("authentication/login", {
            "emailOrName": "upgrade@example.test", "password": password,
        }, optional=optional)
        if result is None:
            return None
        require(result.get("nextStep") == "Completed" and result.get("accessToken"),
                "Fixture login did not complete")
        return result["accessToken"]

    def compose(self, *args, **kwargs):
        return self.docker("compose", "--project-name", self.project,
                           "--project-directory", self.installation,
                           "--env-file", self.installation + "/.env",
                           "--file", self.installation + "/docker-compose.yml", *args, **kwargs)

    def utility(self, command, *args):
        return self.json_command(
            "run", "--rm", "--pull=never", "--network=none", "--user=0:0",
            "--entrypoint=/app/citadel-server",
            "--mount", f"type=bind,src={self.installation},dst={self.installation},readonly",
            "--mount", f"type=bind,src={self.state},dst={self.state}",
            "--mount", f"type=bind,src={self.socket},dst=/var/run/docker.sock",
            self.core, command, "--state-directory", self.state, *args)

    def register(self, refresh=False):
        return self.utility("register-update-installation", "--directory", self.installation,
                            "--project", self.project, "--compose-file",
                            self.installation + "/docker-compose.yml", *(["--refresh"] if refresh else []))

    def wait_core_healthy(self, core):
        # API admission can precede Docker's next periodic health probe. Keep
        # installation validation strict, but wait for its health prerequisite.
        deadline = time.monotonic() + 90
        while True:
            state = self.json_command("inspect", core)[0]["State"]
            if state.get("Running") and state.get("Health", {}).get("Status") == "healthy":
                return
            require(time.monotonic() < deadline, "Updated Core did not become Docker-healthy")
            time.sleep(1)

    def sql(self, database, statement):
        # Only the fixture-created database container is used; no host connection.
        return self.docker("exec", database, "psql", "-U", "citadel", "-d", "citadel",
                           "-XAt", "--set=ON_ERROR_STOP=1", "-c", statement).stdout.strip()

    def keys(self, core):
        return self.docker("exec", core, "sha256sum", "/app/data/jwtsecret",
                           "/app/data/secret-encryption-key", "/app/data/agent/signing-key").stdout

    def inspect_transition(self, target_version):
        architecture = self.json_command("image", "inspect", self.core)[0]["Architecture"]
        source = self.json_command("run", "--rm", "--network=none", self.core, "upgrade-descriptor-json")
        verified = self.json_command("run", "--rm", self.core, "verify-update-release",
                                     "--version", source["targetVersion"])
        require(verified["image"] == self.core, "Source digest differs from its signed release")
        target = self.json_command(
            "run", "--rm", "--mount", f"type=bind,src={self.socket},dst=/var/run/docker.sock",
            self.core, "inspect-update-release", "--version", target_version,
            "--architecture", architecture)
        require_eligible(source, target, architecture)
        return source

    def setup_installation(self, browser_port=None):
        self.execute("mkdir", "-p", self.installation, self.state)
        self.execute("chmod", "700", self.installation, self.state)
        content = self.compose_file.read_text()
        # This fixture deliberately exercises explicit registration and recovery.
        content = content.replace('      CITADEL_UPDATE_STATE_DIRECTORY: /var/lib/citadel-updates\n', '')
        content = content.replace('      - ./.citadel-updates:/var/lib/citadel-updates:ro\n', '')
        if self.rootless:
            self.execute("chown", "1000:1000", self.installation, self.state)
            content = content.replace("/var/run/docker.sock:/var/run/docker.sock", f"{self.socket}:/var/run/docker.sock")
            content = content.replace("/:/host:ro", f"{self.docker_root}:/host{self.docker_root}:ro")
            content = content.replace('      - /srv/citadel/stacks:/mnt/stack-roots/default:rw\n', '')
            # Exercise the volume replacement tag used by rootless Compose overlays.
            content = content.replace("    volumes:", "    volumes: !override", 1)
        self.write(self.installation + "/docker-compose.yml", content)
        password, admin_password = secrets.token_hex(24), secrets.token_hex(24)
        env = f"CITADEL_IMAGE={self.core}\nPG_PASSWORD={password}\n" + self.extra_environment
        if browser_port:
            # Bind within the isolated daemon; its outer port remains localhost-only.
            env += f"CITADEL_BIND_ADDRESS=0.0.0.0\nCITADEL_PUBLIC_URL=http://localhost:{browser_port}\n"
        self.write(self.installation + "/.env", env)
        self.compose("up", "-d", "--pull=never", "--wait", "--wait-timeout=180", timeout=210)
        self.http("setup/initialize", {"name": "upgrade", "email": "upgrade@example.test",
                                       "password": admin_password})
        if self.rootless:
            status = self.http("updates", token=self.login(admin_password))
            require(status.get("databaseInstallation") == "Bundled" and not status["databaseManaged"]
                    and status.get("databaseUpdateReason"), "Unregistered bundled database was misclassified")
        print("Setup complete; registering the installation", flush=True)
        self.register()
        self.write(self.installation + "/.env", env + f"CITADEL_UPDATE_STATE_DIRECTORY={self.state}\n")
        self.compose("up", "-d", "--no-deps", "--pull=never", "--wait", "--wait-timeout=180", "server", timeout=210)
        registered = self.register(refresh=True)
        return registered, password, admin_password

    def check_exited_helpers(self, operation_id):
        helpers = self.docker("ps", "-a", "--filter", "label=com.citadel.update-operation=" + operation_id,
                              "--filter", "status=exited", "--format", "{{.ID}}").stdout.decode().split()
        for helper in helpers:
            inspected = self.docker("container", "inspect", helper, check=False)
            if inspected.returncode:
                # Finalization can remove the exact helper after the list query.
                # Missing is not success: the caller still requires the committed
                # outcome, released ownership and verified checkpoint archive.
                if not (b"No such object" in inspected.stderr or b"No such container" in inspected.stderr):
                    evidence = Path(tempfile.mkdtemp(prefix="citadel-helper-inspection-")) / "output.log"
                    evidence.write_bytes(inspected.stdout + b"\n" + inspected.stderr)
                    evidence.chmod(0o600)
                    raise AssertionError(f"Cannot verify detached helper exit; private output: {evidence}")
                continue
            require(json.loads(inspected.stdout)[0]["State"]["ExitCode"] == 0,
                    "Detached helper exited unsuccessfully; preserve its failure evidence")

    def run_transition(self, target_version):
        source = self.inspect_transition(target_version)
        print("Source and target inspected; creating isolated installation", flush=True)
        registered, password, admin_password = self.setup_installation()
        core, database = registered["coreContainerId"], registered["databaseContainerId"]
        before = self.json_command("inspect", database)[0]
        keys = self.keys(core)
        token = self.login(admin_password)
        self.http("resourceBindings/secrets", {"name": "upgrade-fixture", "value": secrets.token_hex(32)}, token)
        ciphertext = self.sql(database, "SELECT encryptedvalue FROM internalsecretvalues ORDER BY secretid")
        require(ciphertext, "Encrypted fixture credential was not persisted")
        print("Registration and encrypted fixture ready; reviewing the update", flush=True)
        status = self.http("updates/check", {}, token)
        require((status.get("available") or {}).get("version") == target_version,
                "Target is not the currently offered release; no update was approved")
        review = self.http("updates/review", {"version": target_version}, token)
        require(review["targetVersion"] == target_version and review["installedVersion"] == source["targetVersion"],
                "Review selected a different transition")
        self.approval_attempted = True
        operation = self.http("updates/approve", {"reviewId": review["id"], "requestId": str(uuid.uuid4())}, token)
        operation_id = str(uuid.UUID(operation["id"]))
        print("Update approved once; waiting for verified completion", flush=True)
        self.after_approval(operation_id, registered)
        deadline = time.monotonic() + 1200
        refresh_at = time.monotonic() + 60
        while time.monotonic() < deadline:
            if self.execute("test", "-f", self.state + "/shutdown-grant-" + operation_id + ".json", check=False).returncode:
                source_logs = self.docker("logs", "--tail=100", core, check=False)
                require(b"Citadel update stopped; retained maintenance" not in source_logs.stdout + source_logs.stderr,
                        "Source coordinator stopped before granting shutdown; preserve failure evidence")
            self.check_exited_helpers(operation_id)
            # Renew through normal login, without flooding authentication while
            # Core is offline or maintenance blocks new sessions.
            if time.monotonic() >= refresh_at:
                token = self.login(admin_password, optional=True) or token
                refresh_at = time.monotonic() + 60
            status = self.http("updates", token=token, optional=True)
            outcome = self.http("updates/operations/" + operation_id, token=token, optional=True)
            if status and outcome:
                require(outcome["phase"] not in ("Failed", "Postponed", "RecoveryRequired"),
                        "Updater reported a terminal failure; transition did not pass")
                if outcome["phase"] == "Succeeded" and status.get("operation") is None:
                    require(status["installedVersion"] == target_version, "Unexpected running version")
                    break
            time.sleep(3)
        else:
            raise AssertionError("Update did not complete within the fixture deadline")
        self.login(admin_password)
        require(self.sql(database, "SELECT count(*) FROM instanceupdates") == b"1", "Approval created more than one operation")
        require(self.sql(database, "SELECT count(*) FROM activityevents WHERE eventtype='InstanceUpdateCompleted'") == b"1",
                "Completion was not recorded exactly once")
        after = self.json_command("inspect", database)[0]
        require(database_state(before) == database_state(after), "Update restarted or replaced PostgreSQL")
        refreshed = json.loads(self.read(self.state + "/installation.json"))
        require_preserved(registered, refreshed)
        require(self.keys(refreshed["coreContainerId"]) == keys, "Update changed recovery keys")
        require(self.sql(database, "SELECT encryptedvalue FROM internalsecretvalues ORDER BY secretid") == ciphertext,
                "Update changed the encrypted fixture credential")
        self.wait_core_healthy(refreshed["coreContainerId"])
        checked = self.utility("check-update-installation")
        require(checked["database"]["instanceId"] == registered["instanceId"], "Instance identity changed")
        self.restore_checkpoint(operation_id, registered, password, ciphertext)
        print("Transition and fresh-database checkpoint recovery passed", flush=True)

    def after_approval(self, operation_id, registered):
        pass

    def capture_failure(self):
        if not getattr(self, "approval_attempted", False):
            return
        # Private fixture credentials/journals never enter the checkout or stdout.
        destination = Path(tempfile.mkdtemp(prefix="citadel-upgrade-failure-"))
        copied = self.host("cp", f"{self.daemon}:{self.state}", str(destination / "state"), check=False)
        containers = self.docker("ps", "-aq", check=False).stdout.decode().split()
        for container in containers:
            result = self.docker("logs", "--tail=500", container, check=False)
            (destination / (container + ".log")).write_bytes(result.stdout + result.stderr)
        print(f"Private failure logs retained at {destination}; state copied: {copied.returncode == 0}", flush=True)

    def restore_checkpoint(self, operation_id, registered, password, ciphertext):
        checkpoint = self.state + "/checkpoint-" + operation_id
        receipt = json.loads(self.read(checkpoint + "/checkpoint.json"))
        require(receipt["operationId"] == operation_id and receipt["instanceId"] == registered["instanceId"],
                "Checkpoint belongs to a different operation or instance")
        # Keep the original database and host evidence intact during recovery.
        self.compose("stop", "server", timeout=120)
        preserved = self.execute("sh", "-c", 'find "$1" -type f -exec sha256sum {} + | sort',
                                 "sh", self.state).stdout
        restored = self.docker("run", "-d", "--network=none", "--tmpfs=/var/lib/postgresql",
                               "-e", "POSTGRES_USER=citadel", "-e", "POSTGRES_DB=citadel",
                               "-e", "POSTGRES_PASSWORD=" + password, registration.POSTGRES).stdout.decode().strip()
        deadline = time.monotonic() + 60
        while self.docker("exec", restored, "pg_isready", "-h", "127.0.0.1", "-U", "citadel", "-d", "citadel", check=False).returncode:
            require(time.monotonic() < deadline, "Restore database did not become ready")
            time.sleep(1)
        self.docker("run", "--rm", "--network=container:" + restored, "--user=0:0",
                    "--entrypoint=/app/citadel-server",
                    "--mount", f"type=bind,src={self.state},dst={self.state},readonly",
                    "-e", "PG_HOST=127.0.0.1", "-e", "PG_USER=citadel", "-e", "PG_DATABASE=citadel",
                    "-e", "PG_PASSWORD=" + password, "-e", "CITADEL_DATA_ROOT=" + receipt["bundle"] + "/recovery",
                    self.core, "restore-update-checkpoint", "--checkpoint-directory", checkpoint,
                    "--confirm-instance-replacement", timeout=300)
        require(self.sql(restored, "SELECT instanceid FROM citadelinstanceidentity") == registered["instanceId"].encode(),
                "Restored instance identity differs")
        require(self.sql(restored, "SELECT encryptedvalue FROM internalsecretvalues ORDER BY secretid") == ciphertext,
                "Restored credential differs")
        require(self.sql(restored, "SELECT count(*) FROM instanceupdates WHERE ownsinstallation") == b"0",
                "Recovery did not release restored maintenance")
        require(self.sql(restored, "SELECT operation->>'phase' FROM instanceupdates") == b"Failed",
                "Recovery did not record the failed update")
        require(self.sql(registered["databaseContainerId"], "SELECT operation->>'phase' FROM instanceupdates") == b"Succeeded",
                "Recovery changed the original update outcome")
        require(self.execute("sh", "-c", 'find "$1" -type f -exec sha256sum {} + | sort',
                             "sh", self.state).stdout == preserved, "Recovery changed host evidence")


def require_eligible(source, target, architecture):
    descriptor = target["descriptor"]
    require(source.get("schemaVersion") == descriptor.get("schemaVersion") == 2,
            "This fixture requires automatic catalog compatibility metadata")
    def migrations(value):
        catalog = value["migrationCatalog"]
        require(hashlib.sha256(catalog.encode()).hexdigest() == value["targetCatalogSha256"],
                "Catalog does not match its signed descriptor")
        return [(m["id"], m["sha256"]) for m in json.loads(catalog)["migrations"]]
    before, after = migrations(source), migrations(descriptor)
    require(before and after[:len(before)] == before
            and source["updateProtocol"] == descriptor["updateProtocol"]
            and source["installerFormat"] == descriptor["installerFormat"]
            and architecture in ["amd64", "arm64"],
            "Target does not preserve source migrations/protocols; nothing was installed")


def database_state(container):
    return container["Id"], container["State"]["StartedAt"], container["RestartCount"]


def require_preserved(before, after):
    mutable = {"coreContainerId", "configurationSha256", "runtimeSha256"}
    require({k: v for k, v in before.items() if k not in mutable}
            == {k: v for k, v in after.items() if k not in mutable}, "Installation/storage identity changed")
    require(before["coreContainerId"] != after["coreContainerId"], "Core was not replaced")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-image", required=True, help="Exact published ghcr.io/citadel-p/citadel@sha256:... digest")
    parser.add_argument("--target-version", required=True, help="Exact currently offered published version")
    args = parser.parse_args()
    def interrupted(*_):
        raise KeyboardInterrupt()
    signal.signal(signal.SIGTERM, interrupted)
    with tempfile.TemporaryDirectory(prefix="citadel-upgrade-acceptance-") as temporary:
        fixture = UpgradeFixture(args.source_image, Path(temporary))
        try:
            fixture.start(published=True)
            fixture.run_transition(args.target_version)
        except BaseException:
            try:
                fixture.capture_failure()
            except Exception:
                print("Could not capture all private fixture evidence", flush=True)
            raise
        finally:
            fixture.close()


if __name__ == "__main__":
    main()
