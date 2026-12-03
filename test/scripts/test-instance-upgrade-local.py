#!/usr/bin/env python3
"""Run the real updater lifecycle with a test-only release catalog, without publication.

The test executable is never shipped. Docker, PostgreSQL, HTTP authentication,
inspection, the detached helper, target acceptance and recovery are real. The
private registry impersonates ghcr.io only inside the disposable DinD fixture.
Browser mode retains its network and exposes only the UI on localhost.
"""
import argparse
import concurrent.futures
import uuid
import importlib.util
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import tempfile
import time

spec = importlib.util.spec_from_file_location(
    "upgrade", Path(__file__).with_name("test-instance-upgrade.py"))
upgrade = importlib.util.module_from_spec(spec)
spec.loader.exec_module(upgrade)
registration = upgrade.registration
require = upgrade.require
SOURCE = "0.1.1-dev.9001"
TARGET = "0.1.1-dev.9002"


def build(base, version, directory, frontend=None, source_root=None):
    """Build the test-only executable with Core's runtime-compatible toolchain."""
    print(f"Building private lifecycle fixture {version}", flush=True)
    build_root = source_root or registration.ROOT
    # Host runners may link against a newer glibc than Core's runtime provides.
    # Match test-agent-compatibility.sh: compile in the pinned rust-source stage,
    # with a separate target directory so host-built artifacts cannot leak in.
    target = (build_root / "target/upgrade-fixture").resolve()
    target.mkdir(parents=True, exist_ok=True)
    builder = "citadel-upgrade-builder-" + uuid.uuid4().hex
    try:
        registration.run([
            *registration.DOCKER, "build", "--builder", "default", "--file", str(build_root / "Dockerfile"),
            "--target", "rust-source", "--tag", builder, str(build_root),
        ], timeout=600)
        result = subprocess.run([
            *registration.DOCKER, "run", "--name", builder,
            "--user", f"{os.getuid()}:{os.getgid()}",
            "--mount", f"type=bind,src={target},dst=/source/target",
            "--env", "CARGO_HOME=/source/target/.cargo",
            "--env", "CARGO_PROFILE_TEST_DEBUG=0", "--env", "CARGO_PROFILE_DEV_DEBUG=0",
            "--env", "CARGO_PROFILE_DEV_INCREMENTAL=false",
            "--env", f"CITADEL_VERSION={version}", "--env", f"CITADEL_INFORMATIONAL_VERSION={version}",
            *(["--env", "CARGO_BUILD_JOBS"] if "CARGO_BUILD_JOBS" in os.environ else []),
            "--entrypoint", "cargo", builder,
            "test", "--locked", "-p", "citadel-server", "--test", "instance_upgrade_fixture",
            "--no-run", "--message-format=json", "--target-dir", "/source/target",
        ], capture_output=True, timeout=1800)
    finally:
        registration.run([*registration.DOCKER, "rm", "-fv", builder], check=False)
        registration.run([*registration.DOCKER, "image", "rm", builder], check=False)
    if result.returncode:
        log = Path(tempfile.mkdtemp(prefix="citadel-upgrade-build-failure-")) / "build.log"
        log.write_bytes(result.stdout + result.stderr)
        raise RuntimeError(f"Fixture compilation failed; see {log}")
    artifacts = [json.loads(line) for line in result.stdout.splitlines() if line.startswith(b"{")]
    executable = next(item["executable"] for item in artifacts
                      if item.get("reason") == "compiler-artifact"
                      and item["target"]["name"] == "instance_upgrade_fixture" and item.get("executable"))
    context = directory / version
    context.mkdir()
    executable = target / Path(executable).relative_to("/source/target")
    shutil.copy2(executable, context / "citadel-server")
    if frontend:
        shutil.copytree(frontend, context / "wwwroot")
    fixture = dict(target=dict(version=TARGET, image="ghcr.io/citadel-p/citadel@sha256:" + "0" * 64))
    (context / "upgrade-fixture.json").write_text(json.dumps(fixture))
    (context / "Dockerfile").write_text(
        f"FROM {base}\nCOPY --chmod=755 citadel-server /app/citadel-server\n"
        "COPY --chmod=644 upgrade-fixture.json /app/upgrade-fixture.json\n"
        + ("COPY --chown=65532:0 wwwroot /app/wwwroot\nENV CITADEL_STATIC_ROOT=/app/wwwroot\n" if frontend else "") +
        "LABEL com.citadel.qualification-only=true\n")
    image = "citadel-upgrade-fixture:" + version + "-" + directory.name
    try:
        registration.run([*registration.DOCKER, "build", "--builder", "default", "--tag", image, str(context)], timeout=300)
        identity = json.loads(registration.run([
            *registration.DOCKER, "run", "--rm", "--network=none", image, "version-json",
        ]).stdout)
        require(identity.get("qualificationBuild") is True and identity.get("version") == version,
                "Packaged lifecycle fixture has incorrect build identity")
    except BaseException:
        registration.run([*registration.DOCKER, "image", "rm", image], check=False)
        raise
    return image


class LocalUpgrade(upgrade.UpgradeFixture):
    interrupt_cleanup = False
    interruption = None
    concurrent_requests = False
    reuse_fixture_images = False
    database_source = None
    # Set this to the immutable released source image when qualifying the next minor.
    database_source_image = None
    database_target = "19.0"
    database_target_num = b"190000"

    def pull_fixture_images(self, registry):
        if not (self.reuse_fixture_images and registry and not self.rootless):
            super().pull_fixture_images(registry)
            return

        images = (registration.POSTGRES, registration.REGISTRY)
        archive = self.directory / "fixture-images.tar"
        if archive.exists():
            with archive.open("rb") as source:
                self.docker("image", "load", stdin=source, timeout=300)
            for image in images:
                self.docker("image", "inspect", image)
            return

        super().pull_fixture_images(registry)
        # Docker's OCI store preserves manifest digests, but load needs a
        # repository name to make each original name@digest resolvable.
        tags = []
        for image in images:
            tag = image.split("@")[0] + ":citadel-fixture-cache"
            self.docker("image", "tag", image, tag)
            tags.append(tag)
        with archive.open("xb") as destination:
            self.docker("image", "save", *tags, stdout=destination, timeout=300)

    def start(self, *args, **kwargs):
        if self.database_source:
            self.database_image = self.database_source_image
            self.host("pull", self.database_image, timeout=300)
        result = super().start(*args, **kwargs)
        if self.database_source:
            self.load(self.database_image)
            self.extra_environment += f"PG_IMAGE={self.database_image}\nPG_DATA=/var/lib/postgresql/{self.database_source}/docker\n"
        return result

    def run_database_transition(self, preparation_failure=False):
        registered, _, password = self.setup_installation()
        core, database = registered["coreContainerId"], registered["databaseContainerId"]
        keys = self.keys(core)
        token = self.login(password)
        self.http("resourceBindings/secrets", {"name": "database-upgrade-fixture", "value": str(uuid.uuid4())}, token)
        ciphertext = self.sql(database, "SELECT encryptedvalue FROM internalsecretvalues ORDER BY secretid")
        if preparation_failure:
            self.sql(database, "SELECT pg_create_physical_replication_slot('citadel_preflight_fixture')")
        status = self.http("updates", token=token)
        require(status.get("databaseInstallation") == "Bundled" and status["databaseManaged"] and status["databaseAvailable"] == self.database_target, "Qualified database update is not offered")
        if preparation_failure:
            self.http_failure("updates/review", {"database": True, "version": self.database_target}, token)
            self.sql(database, "SELECT pg_drop_replication_slot('citadel_preflight_fixture')")
            review = self.http("updates/review", {"database": True, "version": self.database_target}, token)
            self.sql(database, "SELECT pg_create_physical_replication_slot('citadel_preflight_fixture')")
            self.http_failure("updates/approve", {"reviewId": review["id"], "requestId": str(uuid.uuid4())}, token)
            require(self.sql(database, "SELECT count(*) FROM instanceupdates") == b"0", "Blocked update claimed ownership")
            require(self.http("updates", token=token).get("operation") is None, "Blocked update entered maintenance")
            require(self.json_command("inspect", database)[0]["State"]["Running"], "Eligibility check stopped PostgreSQL")
            require(self.json_command("inspect", core)[0]["State"]["Running"], "Eligibility check stopped Core")
            require(json.loads(self.read(self.state + "/installation.json")) == registered, "Eligibility check changed registration")
            require(self.sql(database, "SELECT encryptedvalue FROM internalsecretvalues ORDER BY secretid") == ciphertext, "Eligibility check changed data")
            print("PASS: replication blocks review and approval before ownership or shutdown", flush=True)
            return
        review = self.http("updates/review", {"database": True, "version": self.database_target}, token)
        require(review["component"] == "Database" and review["targetVersion"] == self.database_target, "Incorrect database review")
        self.approval_attempted = True
        request = {"reviewId": review["id"], "requestId": str(uuid.uuid4())}
        operation = self.http("updates/approve", request, token)
        operation_id = operation["id"]
        require(operation["component"] == "Database", "Database operation lost component identity")
        require(self.http("updates/approve", request, token)["id"] == operation_id, "Approval replay created another operation")
        print("Database update approved once; waiting for verified replacement", flush=True)
        deadline = time.monotonic() + 1200
        while time.monotonic() < deadline:
            self.check_exited_helpers(operation_id)
            status = self.http("updates", token=token, optional=True)
            outcome = self.http("updates/operations/" + operation_id, token=token, optional=True)
            if outcome:
                require(outcome["phase"] not in ("Postponed", "RecoveryRequired", "Failed"), "Database updater reported failure")
            if status and outcome and outcome["phase"] == "Succeeded" and status.get("operation") is None:
                break
            time.sleep(2)
        else:
            raise AssertionError("Database upgrade did not complete")
        refreshed = json.loads(self.read(self.state + "/installation.json"))
        target = refreshed["databaseContainerId"]
        require(target != database and refreshed["coreContainerId"] != core, "Core/database were not replaced")
        require(status["installedVersion"] == SOURCE, "Database update changed Core version")
        require(status["databaseVersion"] == self.database_target and status["databaseAvailable"] is None, "Database status was not refreshed")
        require(self.sql(target, "SHOW server_version_num") == self.database_target_num, "Incorrect database engine")
        require(self.sql(target, "SELECT encryptedvalue FROM internalsecretvalues ORDER BY secretid") == ciphertext, "Encrypted data changed")
        require(self.keys(refreshed["coreContainerId"]) == keys, "Recovery keys changed")
        require(self.sql(target, "SELECT count(*) FROM instanceupdates") == b"1", "Duplicate update operation")
        require(self.sql(target, "SELECT count(*) FROM activityevents WHERE eventtype='InstanceUpdateCompleted'") == b"1", "Duplicate or missing completion")
        # Portal readiness is independent of Docker's 30-second health sample.
        # The installation diagnostic deliberately requires the latter as well.
        self.wait_core_healthy(refreshed["coreContainerId"])
        self.utility("check-update-installation")
        self.login(password)
        print("PASS: database review, approval replay, replacement, retained data/keys, target acceptance and registration refresh", flush=True)

    def http(self, path, data=None, token=None, *, optional=False):
        result = super().http(path, data, token, optional=optional)
        if self.concurrent_requests and path == "updates/review":
            self.review = result
            self.review_token = token
            core = self.json_command("inspect", "citadel_upgrade-server-1")[0]["Id"]
            self.docker("exec", "--user", "65532:0", core, "touch", "/app/data/update-fixture-pause-preparation")
        if self.concurrent_requests and path == "updates/approve":
            self.approval = data
        return result

    def setup_installation(self, browser_port=None):
        result = super().setup_installation(browser_port)
        if self.interruption:
            self.docker("exec", "--user", "65532:0", result[0]["coreContainerId"],
                        "touch", "/app/data/update-fixture-pause-" + self.interruption)
        return result

    def serve_browser(self, port):
        self.inspect_transition(TARGET)
        _, _, password = self.setup_installation(browser_port=port)
        # Leave discovery, review and approval to the person using the browser.
        print(f"\nOpen http://localhost:{port}/updates\n"
              f"Email: upgrade@example.test\nPassword: {password}\n\n"
              + (f"Review and update → PostgreSQL → Update and restart (PostgreSQL {self.database_source} → {self.database_target}).\n" if self.database_source else f"Check now → Review and update → Update and restart ({SOURCE} → {TARGET}).\n")
              + "Keep this process running. Ctrl+C removes this disposable installation.\n",
              flush=True)
        while True:
            time.sleep(1)

    def after_approval(self, operation_id, registered):
        if self.concurrent_requests:
            return self.check_concurrent_requests(operation_id, registered)
        if self.interruption:
            return self.interrupt_acceptance(operation_id, registered)
        if not self.interrupt_cleanup:
            return
        checkpoint = self.state + "/checkpoint-" + operation_id
        deadline = time.monotonic() + 600
        while self.execute("test", "-f", checkpoint + "/checkpoint.json", check=False).returncode:
            require(time.monotonic() < deadline, "Update did not create its checkpoint")
            time.sleep(0.25)
        # Install the fault after the dump, so recovery never restores the test
        # trigger. Pause the final DB release while killing the actual target.
        database = registered["databaseContainerId"]
        self.sql(database, """
                CREATE FUNCTION fixture_pause_release() RETURNS trigger LANGUAGE plpgsql AS $$
                BEGIN
                    IF OLD.ownsinstallation AND NOT NEW.ownsinstallation THEN
                        PERFORM pg_sleep(30);
                    END IF;
                    RETURN NEW;
                END $$;
                CREATE TRIGGER fixture_pause_release BEFORE UPDATE ON instanceupdates
                FOR EACH ROW EXECUTE FUNCTION fixture_pause_release();
        """)
        completed = checkpoint + "/completed.json"
        while self.execute("test", "-f", completed, check=False).returncode:
            require(time.monotonic() < deadline, "Update did not reach final cleanup")
            time.sleep(0.25)
        target = self.compose("ps", "-q", "server").stdout.decode().strip()
        require(target and target != registered["coreContainerId"], "Replacement Core is missing")
        policy = self.json_command("inspect", target)[0]["HostConfig"]["RestartPolicy"]["Name"]
        self.docker("update", "--restart=no", target)
        self.docker("kill", "--signal=SIGKILL", target)
        self.sql(database, "DROP TRIGGER fixture_pause_release ON instanceupdates; DROP FUNCTION fixture_pause_release()")
        require(self.sql(database, "SELECT count(*) FROM instanceupdates WHERE ownsinstallation AND operation->>'phase'='Succeeded'") == b"1",
                "Fixture did not interrupt the retained successful claim")
        self.docker("update", "--restart=" + policy, target)
        self.docker("start", target)
        print("Interrupted final release; verifying restart resumes cleanup without replacement", flush=True)

    def check_concurrent_requests(self, operation_id, registered):
        deadline = time.monotonic() + 60
        journal = self.state + "/" + operation_id + ".json"
        while self.execute("test", "-f", journal, check=False).returncode:
            require(time.monotonic() < deadline, "Helper never reached preparation barrier")
            time.sleep(0.1)
        # Real admission middleware and supervised worker, with preparation held
        # at a file barrier instead of a timing-dependent slow registry response.
        requests = [("updates/review", {"version": TARGET}),
                    ("updates/approve", {"reviewId": self.review["id"], "requestId": str(uuid.uuid4())}),
                    ("updates/approve", self.approval)]
        started = time.monotonic()
        with concurrent.futures.ThreadPoolExecutor(max_workers=3) as threads:
            results = list(threads.map(lambda item: super(LocalUpgrade, self).http(
                item[0], item[1], self.review_token, optional=True), requests))
        require(time.monotonic() - started < 10, "Concurrent requests waited behind the executing worker")
        require(results[0] is None and results[1] is None and results[2]["id"] == operation_id,
                "Expected prompt busy responses and exact authorized replay")
        require(self.sql(registered["databaseContainerId"], "SELECT count(*) FROM instanceupdates") == b"1", "More than one operation claimed")
        helpers = self.docker("ps", "-aq", "--filter", "label=com.citadel.update-operation=" + operation_id).stdout.decode().split()
        require(len(helpers) == 1, "More than one helper launched")
        self.docker("exec", registered["coreContainerId"], "rm", "/app/data/update-fixture-pause-preparation")
        print("Concurrent HTTP requests did not obstruct the accepted update", flush=True)

    def run_preparation_failure(self):
        registered, _, password = self.setup_installation()
        core, database = registered["coreContainerId"], registered["databaseContainerId"]
        before = self.json_command("inspect", database)[0]
        keys = self.keys(core)
        token = self.login(password)
        self.http("updates/check", {}, token)
        review = self.http("updates/review", {"version": TARGET}, token)
        self.docker("exec", "--user", "65532:0", core, "touch", "/app/data/update-fixture-fail-preparation")
        self.approval_attempted = True
        operation = self.http("updates/approve", {"reviewId": review["id"], "requestId": str(uuid.uuid4())}, token)
        deadline = time.monotonic() + 180
        while True:
            status = self.http("updates", token=token)
            outcome = self.http("updates/operations/" + operation["id"], token=token)
            if status.get("operation") is None and outcome["phase"] == "Failed":
                break
            require(time.monotonic() < deadline, "Untouched source recovery did not release ownership")
            time.sleep(0.25)
        require(self.json_command("inspect", core)[0]["State"]["Running"], "Source stopped during preparation recovery")
        require(upgrade.database_state(before) == upgrade.database_state(self.json_command("inspect", database)[0]), "Recovery changed PostgreSQL")
        require(self.keys(core) == keys, "Recovery changed source keys")
        self.docker("exec", core, "rm", "/app/data/update-fixture-fail-preparation")
        self.http("updates/review", {"version": TARGET}, token)
        print("Failed helper preparation recovered the unchanged source and admitted a new review", flush=True)

    def interrupt_acceptance(self, operation_id, registered):
        deadline = time.monotonic() + 600
        boundary = self.interruption
        while True:
            candidates = self.docker("ps", "-q", "--filter", "label=com.docker.compose.service=server").stdout.decode().split()
            target = next((id for id in candidates if not registered["coreContainerId"].startswith(id)), None)
            if target and not self.docker("exec", target, "test", "-f", "/app/data/update-fixture-paused-" + boundary, check=False).returncode:
                break
            require(time.monotonic() < deadline, "Target never reached the acceptance barrier")
            time.sleep(0.25)
        database = registered["databaseContainerId"]
        require(self.sql(database, "SELECT operation->>'phase' FROM instanceupdates WHERE ownsinstallation") == b"Succeeded",
                "Crash barrier must follow the real receipt commit")
        checkpoint = self.state + "/checkpoint-" + operation_id
        require(self.execute("test", "-f", checkpoint + "/finalization.json", check=False).returncode != 0,
                "Expected interruption before the first finalization marker")
        if boundary == "receipt":
            helpers = self.docker("ps", "-q", "--filter", "label=com.citadel.update-operation=" + operation_id).stdout.decode().split()
            require(len(helpers) == 1, "Expected the original waiting helper")
            self.docker("kill", helpers[0])
        # Keep the barrier in place until recovery completes: removing it before
        # killing the process can let ordinary finalization race the interruption.
        # Receipt-backed startup recovery does not enter this acceptance barrier.
        # Kill the container process from its daemon's parent namespace. Unlike
        # docker stop/start, this exercises the real unless-stopped restart policy.
        pid = self.json_command("inspect", target)[0]["State"]["Pid"]
        self.execute("kill", "-KILL", str(pid))
        while self.execute("test", "-f", checkpoint + "/completed.json", check=False).returncode:
            require(time.monotonic() < deadline, "Receipt-backed recovery did not finalize")
            time.sleep(0.25)
        self.docker("exec", target, "rm", "/app/data/update-fixture-pause-" + boundary)
        require(self.json_command("inspect", target)[0]["RestartCount"] > 0,
                "Expected a Docker policy restart of the same accepted target")
        print("Recovered real receipt at boundary " + boundary + " after a policy restart", flush=True)

    def load(self, image):
        archive = self.directory / "target.tar"
        self.host("save", "--output", str(archive), image, timeout=300)
        with archive.open("rb") as stream:
            self.docker("load", stdin=stream, timeout=300)
        archive.unlink()

    def publish_private(self, image, tag, repository="ghcr.io/citadel-p/citadel"):
        name = repository + ":" + tag
        self.docker("tag", image, name)
        self.docker("push", name, timeout=300)
        digests = self.json_command("image", "inspect", name)[0]["RepoDigests"]
        digest = next((d for d in digests if d.startswith(repository + "@sha256:")), "")
        require(digest.startswith(repository + "@sha256:"), "Unexpected private digest")
        return digest

    def prepare_images(self, target):
        if target != self.core:
            self.load(target)
        registry_id = self.docker("run", "-d", "--network=host", "-e", "REGISTRY_HTTP_ADDR=0.0.0.0:80",
                    registration.REGISTRY).stdout.decode().strip()
        deadline = time.monotonic() + 30
        while self.docker("exec", registry_id, "wget", "-qO-", "http://127.0.0.1/v2/", check=False).returncode:
            require(time.monotonic() < deadline, "Private registry did not become ready")
            time.sleep(1)
        target = self.publish_private(target, "target")
        # Only the private source image needs the final target digest. The target
        # descriptor carries its own migration catalog, avoiding circular hashes.
        self.execute("mkdir", "-p", "/opt/fixture-build")
        config = json.loads(self.docker("run", "--rm", "--network=none", "--entrypoint=cat",
                                       self.core, "/app/upgrade-fixture.json").stdout)
        config["target"]["image"] = target
        self.write("/opt/fixture-build/upgrade-fixture.json", json.dumps(config))
        self.write("/opt/fixture-build/Dockerfile",
                   f"FROM {self.core}\nCOPY --chmod=644 upgrade-fixture.json /app/upgrade-fixture.json\n")
        self.docker("build", "--tag", "citadel-fixture-source", "/opt/fixture-build", timeout=300)
        self.core = self.publish_private("citadel-fixture-source", "source")

    def inspect_transition(self, target_version):
        identity = self.json_command("run", "--rm", "--network=none", self.core, "version-json")
        require(identity.get("qualificationBuild") is True, "Expected the test-only executable")
        source = self.json_command("run", "--rm", "--network=none", self.core, "upgrade-descriptor-json")
        architecture = self.json_command("image", "inspect", self.core)[0]["Architecture"]
        target = self.json_command(
            "run", "--rm", "--mount", f"type=bind,src={self.socket},dst=/var/run/docker.sock",
            self.core, "inspect-update-release", "--version", target_version, "--architecture", architecture)
        upgrade.require_eligible(source, target, architecture)
        return source


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runtime-image", required=True, help="Locally built Core runtime image")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--browser", action="store_true", help="Keep an isolated installation open for manual UI testing")
    mode.add_argument("--scenario", choices=["all", "upgrade", "cleanup-restart", "receipt-restart", "helper-exit-restart", "concurrent-requests", "preparation-failure", "database-preparation-failure"], default="all",
                        help="Run all lifecycle and interruption scenarios by default")
    parser.add_argument("--database-source", type=int, choices=[19], help="Exercise a PostgreSQL 19 minor upgrade, including in browser mode")
    parser.add_argument("--source-tree", type=Path, help="Build the source/helper from a separate checkout; target uses this checkout")
    parser.add_argument("--port", type=int, default=18080, help="Localhost port for --browser (default: 18080)")
    parser.add_argument("--rootless", action="store_true", help="Run the lifecycle on a real rootless Docker daemon inside the disposable fixture")
    args = parser.parse_args()
    if (args.database_source or args.scenario == "database-preparation-failure") and not LocalUpgrade.database_source_image:
        print("NOT QUALIFIED: PostgreSQL 19.0 has no earlier released 19.x minor for a real transition.")
        raise SystemExit(77)
    if not 1 <= args.port <= 65535:
        parser.error("--port must be between 1 and 65535")
    source_root = args.source_tree.resolve() if args.source_tree else registration.ROOT
    if not (source_root / "src/server/tests/instance_upgrade_fixture.rs").is_file():
        parser.error("--source-tree must contain Citadel's instance upgrade fixture")
    if args.source_tree and args.database_source:
        parser.error("--source-tree tests Core transitions; omit --database-source")
    def interrupted(*_):
        raise KeyboardInterrupt()
    signal.signal(signal.SIGTERM, interrupted)
    images = {}
    with tempfile.TemporaryDirectory(prefix="citadel-local-upgrade-") as temporary:
        directory = Path(temporary)
        fixture = None
        try:
            frontend = None
            if args.browser:
                print("Building the current frontend for browser testing", flush=True)
                subprocess.run(["npm", "run", "build:image", "--prefix", "src/frontend"],
                    cwd=registration.ROOT, env=dict(os.environ, VITE_API_BASE_URL=""), check=True)
                frontend = registration.ROOT / "src/frontend/dist"
            for version in [TARGET, SOURCE]:
                images[version] = build(args.runtime_image, version, directory, frontend,
                                        source_root if version == SOURCE else registration.ROOT)
            if args.browser:
                fixture = LocalUpgrade(images[SOURCE], directory, rootless=args.rootless)
                fixture.compose_file = source_root / "deploy/install/docker-compose.yml"
                fixture.database_source = args.database_source
                fixture.start(registry=True, browser_port=args.port)
                fixture.prepare_images(images[TARGET])
                fixture.serve_browser(args.port)
                return
            scenarios = ["database"] if args.database_source else ["upgrade", "cleanup-restart", "receipt-restart", "helper-exit-restart", "concurrent-requests", "preparation-failure"] if args.scenario == "all" else [args.scenario]
            if args.database_source:
                scenarios = ["database", "database-preparation-failure"] if args.scenario == "all" else ["database-preparation-failure" if args.scenario == "database-preparation-failure" else "database"]
            for scenario in scenarios:
                print(f"Running lifecycle scenario: {scenario}", flush=True)
                fixture = LocalUpgrade(images[SOURCE], directory, rootless=args.rootless)
                fixture.reuse_fixture_images = len(scenarios) > 1
                fixture.compose_file = source_root / "deploy/install/docker-compose.yml"
                fixture.database_source = args.database_source
                fixture.concurrent_requests = scenario == "concurrent-requests"
                fixture.interrupt_cleanup = scenario == "cleanup-restart"
                fixture.interruption = {"receipt-restart": "receipt", "helper-exit-restart": "helper-exit"}.get(scenario)
                fixture.start(registry=True)
                fixture.prepare_images(images[TARGET])
                if scenario in ("database", "database-preparation-failure"):
                    fixture.run_database_transition(scenario == "database-preparation-failure")
                elif scenario == "preparation-failure":
                    fixture.run_preparation_failure()
                else:
                    fixture.run_transition(TARGET)
                fixture.close()
                fixture = None
        except BaseException as error:
            if args.browser and isinstance(error, KeyboardInterrupt):
                print("\nRemoving browser test installation", flush=True)
            else:
                if fixture and fixture.daemon:
                    # Preserve private logs even when setup or registration fails.
                    fixture.approval_attempted = True
                    fixture.capture_failure()
                raise
        finally:
            if fixture:
                fixture.close()
            for image in images.values():
                registration.run([*registration.DOCKER, "image", "rm", image], check=False)


if __name__ == "__main__":
    main()
