"""Development-channel isolation, publication recovery and VPS deployment guards."""
import copy
import importlib.util
import io
import json
import re
import os
import uuid
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from test_release import FakeBackend, ROOT, metadata, record, release


def load(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / f"src/tools/release/{name}.py")
    module = importlib.util.module_from_spec(spec)
    with patch.dict(sys.modules, {"release": release}):
        spec.loader.exec_module(module)
    return module


demo, remote = load("demo"), load("demo_remote")


def dev_record(number=1):
    value = record()
    data = value["metadata"]
    data.update(displayVersion=f"1.2.3-dev.{number}", releaseEligible=False,
                developmentReleaseEligible=True, publicationEligible=True)
    data["informationalVersion"] = data["displayVersion"] + "+height.5.sha." + "a" * 40
    value.update(tag="v" + data["displayVersion"])
    return value


class DevelopmentTests(unittest.TestCase):
    def test_development_preflight_requires_docs_and_ghcr_only(self):
        value = dev_record()
        backend = FakeBackend()
        env = {"CITADEL_RUST_AGENT_RELEASE_ENABLED": "true", "DOCS_SITE_URL": "https://docs.example.invalid"}
        release.preflight(value["metadata"], backend, env)
        with self.assertRaises(ValueError):
            release.preflight(metadata(), backend, env)
        for change in [dict(releaseEligible=True), dict(displayVersion="1.2.4-dev.1"), dict(dirty=True)]:
            with self.assertRaises(ValueError):
                release.check_metadata(dict(value["metadata"], **change))

    def test_ghcr_only_dev_aliases_numeric_order_and_partial_retry(self):
        backend = FakeBackend()
        value = dev_record(2)
        backend.current = value
        backend.fail = ("copy", "ghcr.io/citadel-p/citadel:1.2.3-dev.2")
        with self.assertRaises(RuntimeError):
            release.promote(backend, value, Path("/candidates"))
        self.assertFalse(any(tag == "dev" for _, tag in backend.images))
        backend.fail = None
        release.promote(backend, value, Path("/candidates"))
        self.assertTrue(all(repo.startswith("ghcr.io/") for repo, _ in backend.images))
        self.assertEqual({tag for _, tag in backend.images}, {"1.2.3-dev.2", "dev"})
        newer = dev_record(10)
        newer["indexes"] = {c: "sha256:" + "f" * 64 for c in ["core", "agent"]}
        backend.current = newer
        release.promote(backend, newer, Path("/candidates"))
        backend.current = value
        backend.operations = []
        release.promote(backend, value, Path("/candidates"))
        self.assertFalse(any(op[0] == "copy" for op in backend.operations))
        self.assertEqual(backend.images["ghcr.io/citadel-p/citadel", "dev"], newer["indexes"]["core"])

    def test_finalization_marks_prerelease_after_pages(self):
        backend, value = FakeBackend(), dev_record()
        value["status"] = "images-verified"
        backend.records[value["tag"]] = value
        env = dict(CITADEL_RUST_AGENT_RELEASE_ENABLED="true", GITHUB_EVENT_NAME="push",
                   GITHUB_REF="refs/tags/" + value["tag"], GITHUB_SHA="a" * 40,
                   DOCS_SITE_URL="https://docs.example.invalid", CITADEL_DOCS_RESULT="https://docs.example.invalid/")
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "metadata.json"
            path.write_text(json.dumps(value["metadata"]))
            argv = ["release.py", "finalize", "--apply", "--metadata", str(path),
                    "--directory", temp, "--repository", backend.repository]
            with patch.dict(release.os.environ, env, clear=True), patch.object(release.sys, "argv", argv), \
                 patch.object(release, "Backend", return_value=backend), \
                 patch.object(release.version, "git", side_effect=["tag", "a" * 40]), \
                 patch.object(backend, "command", create=True) as command:
                release.main()
            self.assertIn("--prerelease", command.call_args.args)
            self.assertIn("--latest=false", command.call_args.args)
            self.assertEqual(backend.load(value["tag"])["status"], "complete")
            self.assertEqual(backend.load(value["tag"])["steps"]["documentation"], env["CITADEL_DOCS_RESULT"])

    def test_demo_only_consumes_completed_signed_prerelease_digests(self):
        backend, value = FakeBackend(), dev_record()
        backend.current = value
        release.promote(backend, value, Path("/candidates"))
        with self.assertRaisesRegex(ValueError, "completed"):
            demo.deployment_payload(value["metadata"], backend, "dev")
        value["status"] = "complete"
        value["evidence"] = {arch: {"upgradeDescriptor": release.expected_upgrade_descriptor(value["metadata"])}
                             for arch in release.POLICY["architectures"]}
        backend.save(value)
        with patch.object(backend, "release", return_value={"draft": False, "prerelease": True}):
            payload = demo.deployment_payload(value["metadata"], backend, "dev")
            self.assertEqual(payload["core"], "ghcr.io/citadel-p/citadel@" + value["indexes"]["core"])
            value["steps"].pop("signed:ghcr.io/citadel-p/citadel:1.2.3-dev.1")
            backend.save(value)
            with self.assertRaisesRegex(ValueError, "signature"):
                demo.deployment_payload(value["metadata"], backend, "dev")


class DeploymentPayloadTests(unittest.TestCase):
    def published(self, channel):
        backend = FakeBackend()
        value = dev_record() if channel == "dev" else record()
        value["status"] = "complete"
        value["evidence"] = {arch: {"upgradeDescriptor": release.expected_upgrade_descriptor(value["metadata"])}
                             for arch in release.POLICY["architectures"]}
        for component, repositories in release.repositories(value["metadata"]).items():
            repo = repositories[0]
            value["steps"]["signed:" + repo + ":" + value["metadata"]["displayVersion"]] = value["indexes"][component]
            if channel == "dev" or component == "core":
                backend.images[repo, channel] = value["indexes"][component]
        backend.save(value)
        return backend, value, {"draft": False, "prerelease": channel == "dev"}

    def test_completed_channels_use_coordinated_digests_without_agent_latest(self):
        for channel in ("dev", "latest"):
            with self.subTest(channel=channel):
                backend, value, published = self.published(channel)
                with patch.object(backend, "release", return_value=published):
                    payload = demo.deployment_payload(value["metadata"], backend, channel)
                self.assertEqual(payload["channel"], channel)
                for component in ("core", "agent"):
                    self.assertTrue(payload[component].endswith("@" + value["indexes"][component]))
                self.assertEqual(payload["compose"], (ROOT / "deploy/install/docker-compose.yml").read_text())
                self.assertNotIn(("ghcr.io/citadel-p/citadel.agent", "latest"), backend.images)

    def test_public_manifest_deploys_both_channels_without_private_journal_access(self):
        for channel in ("dev", "latest"):
            with self.subTest(channel=channel), tempfile.TemporaryDirectory() as temporary:
                backend, value, published = self.published(channel)
                value["artifacts"]["release-notes.md"] = "a" * 64
                value["signingIdentity"] = f"https://github.com/{backend.repository}/.github/workflows/ci.yml@refs/tags/{value['tag']}"
                for component, repos in release.repositories(value["metadata"]).items():
                    for repo in repos:
                        value["steps"]["signed:" + repo + ":" + value["metadata"]["displayVersion"]] = value["indexes"][component]
                paths = release.public_files(value, Path(temporary))
                for path in paths:
                    backend.upload(value["tag"], path)
                published.update(tag_name=value["tag"], assets=[dict(name=p.name) for p in paths])
                with patch.object(backend, "release", return_value=published), \
                     patch.object(backend, "load", side_effect=AssertionError("Read-only deployment cannot read recovery drafts")):
                    payload = demo.deployment_payload(value["metadata"], backend, channel)
                    self.assertEqual(payload["core"], "ghcr.io/citadel-p/citadel@" + value["indexes"]["core"])
                    key = value["tag"], "release-manifest.json"
                    backend.assets[key] = b"tampered"
                    with self.assertRaisesRegex(ValueError, "checksum"):
                        demo.deployment_payload(value["metadata"], backend, channel)
                    # Even a matching checksum cannot substitute an unsigned digest.
                    manifest = json.loads(paths[0].read_text())
                    manifest["verifiedSignatures"] = {}
                    raw = json.dumps(manifest).encode()
                    backend.assets[key] = raw
                    backend.assets[value["tag"], "SHA256SUMS"] = (release.digest(raw).split(":")[1] + "  release-manifest.json\n").encode()
                    with self.assertRaisesRegex(ValueError, "signature"):
                        demo.deployment_payload(value["metadata"], backend, channel)

    def test_rejects_unpublished_mismatched_incomplete_or_unsigned_records(self):
        for channel in ("dev", "latest"):
            for case in ("draft", "wrong-prerelease", "missing-release", "incomplete", "missing-record",
                         "metadata", "unsigned-core", "unsigned-agent", "bad-digest"):
                with self.subTest(channel=channel, case=case):
                    backend, value, published = self.published(channel)
                    expected = copy.deepcopy(value["metadata"])
                    if case == "draft": published["draft"] = True
                    if case == "wrong-prerelease": published["prerelease"] = not published["prerelease"]
                    if case == "missing-release": published = None
                    if case == "incomplete": value["status"] = "images-verified"
                    if case == "metadata": value["metadata"]["sourceRevision"] = "b" * 40
                    if case.startswith("unsigned-"):
                        component = case.removeprefix("unsigned-")
                        repo = release.repositories(expected)[component][0]
                        del value["steps"]["signed:" + repo + ":" + expected["displayVersion"]]
                    if case == "bad-digest": value["indexes"]["core"] = "invalid"
                    backend.save(value)
                    if case == "missing-record": backend.records.clear()
                    with patch.object(backend, "release", return_value=published), self.assertRaises(ValueError):
                        demo.deployment_payload(expected, backend, channel)

    def test_changed_alias_skips_but_missing_alias_or_registry_failure_fails(self):
        for channel, component in (("dev", "core"), ("dev", "agent"), ("latest", "core")):
            with self.subTest(channel=channel, component=component):
                backend, value, published = self.published(channel)
                repo = release.repositories(value["metadata"])[component][0]
                with patch.object(backend, "release", return_value=published):
                    backend.images[repo, channel] = "sha256:" + "f" * 64
                    result = demo.deployment_payload(value["metadata"], backend, channel)
                    self.assertEqual(result["status"], "skipped-stale-alias")
                    self.assertNotIn("compose", result)
                    del backend.images[repo, channel]
                    with self.assertRaisesRegex(ValueError, "alias"):
                        demo.deployment_payload(value["metadata"], backend, channel)
                    with patch.object(backend, "existing", side_effect=RuntimeError("denied")), self.assertRaises(RuntimeError):
                        demo.deployment_payload(value["metadata"], backend, channel)

    def test_published_catalog_must_match_release_checkout(self):
        for channel in ("dev", "latest"):
            backend, value, published = self.published(channel)
            for evidence in value["evidence"].values():
                evidence["upgradeDescriptor"]["targetCatalogSha256"] = "0"*64
            backend.save(value)
            with patch.object(backend, "release", return_value=published), self.assertRaises(ValueError):
                demo.deployment_payload(value["metadata"], backend, channel)

    def test_channel_must_match_release_type(self):
        for channel, value in (("dev", record()), ("latest", dev_record()), ("other", dev_record())):
            with self.subTest(channel=channel), self.assertRaises(ValueError):
                demo.deployment_payload(value["metadata"], FakeBackend(), channel)


@unittest.skipUnless(os.environ.get("CITADEL_PREFLIGHT_PG19_CONTAINER"), "requires disposable PG19")
class JournalTests(unittest.TestCase):
    def test_read_only_pg19_inspection(self):
        container = os.environ["CITADEL_PREFLIGHT_PG19_CONTAINER"]
        user = os.environ.get("CITADEL_PREFLIGHT_PG19_USER", "postgres")
        name = "citadel_preflight_" + uuid.uuid4().hex
        docker = ["docker", "exec", "-i", container]
        subprocess.run([*docker, "createdb", "-U", user, name], check=True)
        self.addCleanup(subprocess.run, [*docker, "dropdb", "-U", user, name], check=True)
        descriptor = release.expected_upgrade_descriptor({"displayVersion": "1.2.3"})
        descriptor.update(core="fixture", agent="fixture")
        checksum = remote.target_entries(descriptor)[0][1]

        def query(sql):
            return subprocess.run([*docker, "psql", "-XAtqw", "-v", "ON_ERROR_STOP=1",
                                   "-U", user, "-d", name], input=sql, text=True,
                                  check=True, capture_output=True).stdout.strip()

        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp)
            (path / "docker-compose.yml").touch()

            def inspect(expected, previous=False, registered=False):
                result = query(remote.JOURNAL_QUERY)
                with patch.object(remote.subprocess, "check_output", side_effect=[
                        "db", "postgres (PostgreSQL) 19.0", "citadel_postgres_data", result]):
                    _, refusal = remote.database_preflight(path, [], [], {}, {}, descriptor, previous, registered)
                self.assertEqual(refusal, expected)
                self.assertEqual(query(remote.JOURNAL_QUERY), result)

            blocked = {"status": "skipped-incompatible-catalog"}
            unavailable = {"status": "skipped-database-inspection-unavailable"}
            inspect(None)
            inspect(unavailable, previous=True)
            inspect(unavailable, registered=True)
            query("CREATE TABLE unrelated (id int)")
            inspect(blocked)
            query("""CREATE TABLE citadel_schema_migrations (
                  id text PRIMARY KEY, checksum text, completed_at timestamptz, failure text)""")
            inspect(blocked)
            query("DROP TABLE unrelated")
            inspect(None)
            query(f"INSERT INTO citadel_schema_migrations VALUES ('0001','{checksum}',NULL,NULL)")
            inspect(blocked)
            query("UPDATE citadel_schema_migrations SET completed_at=now()")
            inspect(unavailable)
            query("CREATE TABLE instanceupdates (ownsinstallation boolean NOT NULL)")
            inspect(None, previous=True)
            query("INSERT INTO instanceupdates VALUES (true)")
            inspect({"status": "skipped-update-owned"})
            query("UPDATE instanceupdates SET ownsinstallation=false")
            inspect(None, previous=True)
            query("UPDATE citadel_schema_migrations SET checksum=repeat('0',64)")
            inspect(blocked)
            query("INSERT INTO citadel_schema_migrations SELECT lpad(i::text,4,'0'),repeat('f',64),now(),NULL FROM generate_series(2,15) i")
            inspect(blocked)


class DemoTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name) / 'installation'
        self.directory.mkdir(mode=0o700)
        (self.directory / ".env").write_text("PG_PASSWORD=private\n")
        (self.directory / ".env").chmod(0o600)
        self.setup = remote.load_update_setup((ROOT / 'deploy/install/enable-updates.py').read_text())
        self.setup.enable = unittest.mock.Mock()
        loader = patch.object(remote, 'load_update_setup', return_value=self.setup)
        loader.start()
        self.addCleanup(loader.stop)
        inspection = patch.object(remote.subprocess, 'check_output', return_value='')
        inspection.start()
        self.addCleanup(inspection.stop)
        self.payload = dict(channel="dev", version="1.2.3-dev.10", core="ghcr.io/citadel-p/citadel@sha256:" + "a" * 64,
                            agent="ghcr.io/citadel-p/citadel.agent@sha256:" + "b" * 64, compose="services: {}\n")

        descriptor = release.expected_upgrade_descriptor({"displayVersion": self.payload["version"]})
        for key in ("migrationCatalog", "targetCatalogSha256"):
            self.payload[key] = descriptor[key]

    def test_journal_guard_precedes_all_replacement_and_registration_writes(self):
        expected = remote.target_entries(self.payload)
        incompatible = "skipped-incompatible-catalog"
        unavailable = "skipped-database-inspection-unavailable"
        cases = [
            ([[expected[0][0], "0" * 64, True]], "available", incompatible),
            (expected + [[f"{len(expected) + 1:04d}", "b" * 64, True]], "available", incompatible),
            ([[expected[0][0], expected[0][1], False]], "available", incompatible),
            ([[f"{i:04d}", "f"*64, True] for i in range(1,16)], "available", incompatible),
            (None, None, unavailable),
            (expected, "missing", unavailable),
            (expected, "owned", "skipped-update-owned"),
            ([], "missing", unavailable),
        ]
        for channel, version in (("dev", self.payload["version"]), ("latest", "1.2.3")):
            for entries, update_state, status in cases:
                with self.subTest(channel=channel, entries=entries, update_state=update_state):
                    payload = dict(self.payload, channel=channel, version=version)
                    target = dict(user="citadel-preview", uid=1101) if channel == "dev" else None
                    with tempfile.TemporaryDirectory() as temp:
                        directory = Path(temp)
                        (directory / ".env").write_text("PG_PASSWORD=private\n")
                        (directory / ".env").chmod(0o600)
                        for filename in ("deployment-attempt.json", "deployment.json"):
                            (directory / filename).write_text(json.dumps({k: payload[k] for k in remote.IDENTITY}))
                        (directory / "docker-compose.yml").write_text("existing")
                        before = {p.name:p.read_bytes() for p in directory.iterdir()}
                        result = (json.dumps(dict(major=19, entries=entries, empty=not entries,
                                                  updateState=update_state)) if entries is not None
                                  else subprocess.CalledProcessError(1, "private"))
                        with patch.object(remote, "rootless_target", return_value=target), \
                             patch.object(remote.subprocess, "check_output", side_effect=[
                                "database", "postgres (PostgreSQL) 19.0", "citadel_postgres_data", result]), \
                             patch.object(remote.subprocess, "run") as run, \
                             patch.object(self.setup, "prepare_state_directory") as prepare:
                            outcome = remote.deploy(directory, payload)
                        self.assertEqual(outcome["status"], status)
                        self.assertNotIn("private", json.dumps(outcome))
                        self.assertEqual({p.name:p.read_bytes() for p in directory.iterdir()
                                          if not p.name.endswith(".lock")}, before)
                        prepare.assert_not_called()
                        self.setup.enable.assert_not_called()
                        run.assert_not_called()

    def test_missing_database_with_existing_volume_blocks_provisioning(self):
        with patch.object(remote.subprocess, "check_output", return_value="citadel_postgres_data"), \
             patch.object(remote.subprocess, "run") as run:
            self.assertEqual(remote.deploy(self.directory,self.payload)["status"],
                             "skipped-database-inspection-unavailable")
            run.assert_not_called()
            self.setup.enable.assert_not_called()
            self.assertFalse((self.directory / "docker-compose.yml").exists())

    def test_catalog_integrity_and_additive_prefix(self):
        import hashlib
        catalog = json.loads(self.payload["migrationCatalog"])
        migrations = catalog["migrations"]
        migrations.append(dict(id=f"{len(migrations) + 1:04d}", sha256="b" * 64))
        raw = json.dumps(catalog)
        payload = dict(self.payload, migrationCatalog=raw)
        with self.assertRaisesRegex(ValueError, "integrity"):
            remote.target_entries(payload)
        payload["targetCatalogSha256"] = hashlib.sha256(raw.encode()).hexdigest()
        with self.assertRaisesRegex(ValueError, "Invalid deployment migration catalog"):
            remote.target_entries(payload)
        catalog["schemaVersion"] = len(migrations)
        raw = json.dumps(catalog)
        payload.update(migrationCatalog=raw, targetCatalogSha256=hashlib.sha256(raw.encode()).hexdigest())
        (self.directory / "docker-compose.yml").write_text("existing")
        with patch.object(remote.subprocess, "check_output", side_effect=[
                "database", "postgres (PostgreSQL) 19.0", "citadel_postgres_data",
                json.dumps(dict(major=19, updateState="available", entries=remote.target_entries(self.payload)))]):
            self.assertEqual(remote.database_preflight(self.directory, [], [], {}, {}, payload, True, True),
                             ("database", None))

    def test_rootless_deployment_pins_engine_and_account(self):
        target = dict(user="citadel-preview", uid=1101, dockerId="preview-engine")
        (self.directory / ".rootless-deployment.json").write_text(json.dumps(target))
        info = dict(ID="preview-engine", SecurityOptions=["name=rootless"],
                    DockerRootDir="/home/citadel-preview/.local/share/docker")
        with patch.object(remote.os, "geteuid", return_value=1101), \
             patch.object(remote.pwd, "getpwuid") as account, \
             patch.object(self.setup, "private_path", side_effect=lambda path, **kwargs: path), \
             patch.object(self.setup, "prepare_state_directory") as prepare, \
             patch.object(remote.subprocess, "check_output", side_effect=[json.dumps(info), "", "", ""]) as inspect, \
             patch.object(remote.subprocess, "run") as run:
            account.return_value.pw_name = "citadel-preview"
            remote.deploy(self.directory, self.payload)
            self.assertEqual(self.setup.enable.call_args.args[0].state_directory,
                             f'/home/citadel-preview/{self.directory.name}-update-state')
            prepare.assert_called_once_with(Path(f'/home/citadel-preview/{self.directory.name}-update-state'))
            self.assertEqual(inspect.call_args.args[0][:3], ["docker", "--host", "unix:///run/user/1101/docker.sock"])
            for call in run.call_args_list:
                self.assertEqual(call.args[0][:4], ["docker", "--host", "unix:///run/user/1101/docker.sock", "compose"])
            self.assertIn("PG_PASSWORD=private\n", (self.directory / ".env").read_text())
            for changes in [dict(ID="different-engine"), dict(SecurityOptions=[]), dict(DockerRootDir="/var/lib/docker")]:
                run.reset_mock()
                inspect.side_effect = None
                inspect.return_value = json.dumps(dict(info, **changes))
                with self.assertRaisesRegex(ValueError, "pinned rootless target"):
                    remote.deploy(self.directory, self.payload)
                run.assert_not_called()
            account.return_value.pw_name = "citadel-demo"
            with self.assertRaisesRegex(ValueError, "account does not match"):
                remote.deploy(self.directory, self.payload)

    def test_rootless_account_cannot_fall_back_to_host_engine(self):
        with patch.object(remote.pwd, "getpwuid") as account, patch.object(remote.subprocess, "run") as run:
            account.return_value.pw_name = "citadel-preview"
            with self.assertRaisesRegex(ValueError, "Missing rootless deployment"):
                remote.deploy(self.directory, self.payload)
            run.assert_not_called()

    def test_rootless_network_gateway_must_belong_to_private_subnet(self):
        target = dict(user="citadel-preview", uid=1101, dockerId="preview-engine")
        for network in [dict(subnet="172.18.0.0/16", gateway="172.19.0.1"),
                        dict(subnet="172.18.0.0/16", gateway="172.18.0.0"),
                        dict(subnet="8.8.8.0/24", gateway="8.8.8.1"),
                        dict(subnet="127.0.0.0/8", gateway="127.0.0.1")]:
            with self.subTest(network=network):
                (self.directory / ".rootless-deployment.json").write_text(json.dumps(dict(target, network=network)))
                with patch.object(remote.os, "geteuid", return_value=1101), \
                     patch.object(remote.pwd, "getpwuid") as account, \
                     patch.object(remote.subprocess, "check_output") as inspect:
                    account.return_value.pw_name = "citadel-preview"
                    with self.assertRaisesRegex(ValueError, "network gateway"):
                        remote.rootless_target(self.directory, "dev")
                    inspect.assert_not_called()

    def test_deploy_pins_both_images_and_preserves_env_and_newer_version(self):
        with patch.object(remote.subprocess, "run") as run:
            self.assertEqual(remote.deploy(self.directory, self.payload)["status"], "deployed")
            command = run.call_args.args[0]
            self.assertIn("--wait", command)
            self.assertEqual(command[4:6], ["--env-file", ".env"])
            self.assertNotIn(".release.env", command)
            self.assertIn(self.payload["agent"], (self.directory / ".release.env").read_text())
            self.assertNotIn("CITADEL_IMAGE", run.call_args.kwargs["env"])
            self.assertIn("CITADEL_IMAGE=" + self.payload["core"], (self.directory / ".env").read_text())
            self.setup.enable.assert_called_once()
            self.assertIn("PG_PASSWORD=private\n", (self.directory / ".env").read_text())
            run.reset_mock()
            older = dict(self.payload, version="1.2.3-dev.2")
            self.assertEqual(remote.deploy(self.directory, older)["status"], "skipped-older-release")
            run.assert_not_called()
            with self.assertRaisesRegex(ValueError, "different image"):
                remote.deploy(self.directory, dict(self.payload, core=self.payload["core"].replace("a" * 64, "f" * 64)))

    def test_deployment_setup_failure_does_not_record_success(self):
        self.setup.enable.side_effect = self.setup.SetupError('fixture setup failure')
        with patch.object(remote.subprocess, 'run'), self.assertRaisesRegex(ValueError, 'setup failure'):
            remote.deploy(self.directory, self.payload)
        self.assertTrue((self.directory / 'deployment-attempt.json').exists())
        self.assertFalse((self.directory / 'deployment.json').exists())

    def test_unwritable_update_state_blocks_before_replacement(self):
        original = (self.directory / '.env').read_bytes()
        with patch.object(self.setup.tempfile, 'TemporaryFile', side_effect=PermissionError('fixture')), \
             patch.object(remote.subprocess, 'run') as run, \
             self.assertRaisesRegex(ValueError, 'Cannot create or write'):
            remote.deploy(self.directory, self.payload)
        run.assert_not_called()
        self.setup.enable.assert_not_called()
        self.assertEqual((self.directory / '.env').read_bytes(), original)
        for name in ('docker-compose.yml', 'demo.override.yml', '.release.env', 'deployment-attempt.json', 'deployment.json'):
            self.assertFalse((self.directory / name).exists(), name)

    def test_cannot_create_update_state_blocks_before_replacement(self):
        state = self.directory.with_name(self.directory.name + '-update-state')
        original_mkdir = Path.mkdir
        def denied(path, *args, **kwargs):
            if path == state:
                raise PermissionError('fixture parent is not writable')
            return original_mkdir(path, *args, **kwargs)
        with patch.object(Path, 'mkdir', denied), patch.object(remote.subprocess, 'run') as run, \
             self.assertRaisesRegex(ValueError, 'Cannot create or write'):
            remote.deploy(self.directory, self.payload)
        run.assert_not_called()
        self.setup.enable.assert_not_called()
        self.assertFalse(state.exists())

    def test_registered_deployment_runs_inside_verified_replacement(self):
        state = Path(self.temp.name) / 'configured-state'
        state.mkdir(mode=0o700)
        evidence = state / 'installation.json'
        evidence.write_text('existing registration')
        with (self.directory / '.env').open('a') as output:
            output.write(f'CITADEL_UPDATE_STATE_DIRECTORY={state}\n')
        self.setup.enable.side_effect = lambda args, replace: replace()
        (self.directory / 'docker-compose.yml').write_text('existing')
        with patch.object(remote.subprocess, 'check_output', side_effect=[
                'existing', 'postgres (PostgreSQL) 19.0', 'citadel_postgres_data',
                json.dumps(dict(major=19, updateState="available", entries=remote.target_entries(self.payload))), 'postgres@sha256:' + 'f'*64]), \
             patch.object(remote.subprocess, 'run'), \
             patch.object(remote, 'rootless_target', return_value={'user': 'citadel-demo', 'uid': 1004}):
            remote.deploy(self.directory, self.payload)
        self.assertIsNotNone(self.setup.enable.call_args.kwargs['replace'])
        self.assertIn(f'CITADEL_UPDATE_STATE_DIRECTORY={state}', (self.directory / '.env').read_text())
        self.assertEqual(evidence.read_text(), 'existing registration')
        self.assertEqual(list(state.iterdir()), [evidence])

    def test_rootless_deployment_preserves_interrupted_sibling_state(self):
        state = self.directory.with_name(self.directory.name + '-update-state')
        state.mkdir(mode=0o700)
        evidence = state / 'installation.lock'
        evidence.write_text('preserve')
        with patch.object(remote.subprocess, 'run'), \
             patch.object(remote, 'rootless_target', return_value={'user': 'citadel-demo', 'uid': 1004}):
            remote.deploy(self.directory, self.payload)
        self.assertIsNone(self.setup.enable.call_args.args[0].state_directory)
        self.assertEqual(evidence.read_text(), 'preserve')
        self.assertEqual(list(state.iterdir()), [evidence])

    def test_existing_postgres_image_is_preserved_and_only_core_is_replaced(self):
        (self.directory / 'docker-compose.yml').write_text('existing')
        digest = 'postgres@sha256:' + 'c' * 64
        with patch.object(remote.subprocess, 'check_output',
                          side_effect=['db-existing', 'postgres (PostgreSQL) 19.0', 'citadel_postgres_data',
                                       json.dumps(dict(major=19, updateState="available", entries=remote.target_entries(self.payload))), digest]), \
             patch.object(remote.subprocess, 'run') as run:
            remote.deploy(self.directory, self.payload)
        command = run.call_args.args[0]
        self.assertIn('--no-deps', command)
        self.assertEqual(command[-1], 'server')
        self.assertIn('PG_IMAGE=' + digest, (self.directory / '.env').read_text())

    def test_older_postgres_skips_deployment_before_core_replacement(self):
        compose = self.directory / 'docker-compose.yml'
        compose.write_text('existing')
        env = self.directory / '.env'
        original = env.read_text()
        with patch.object(remote.subprocess, 'check_output',
                          side_effect=['db-existing', 'postgres (PostgreSQL) 18.6']), \
             patch.object(remote.subprocess, 'run') as run:
            result = remote.deploy(self.directory, self.payload)
        self.assertEqual(result['status'], 'skipped-incompatible-database')
        self.assertEqual(result['postgresMajor'], 18)
        self.assertEqual(result['requiredPostgresMajor'], 19)
        run.assert_not_called()
        self.setup.enable.assert_not_called()
        self.assertEqual(env.read_text(), original)
        self.assertEqual(compose.read_text(), 'existing')
        self.assertFalse((self.directory / 'deployment-attempt.json').exists())

    def test_failed_upgrade_blocks_older_deploy_but_allows_same_version_retry(self):
        def fail_up(args, **kwargs):
            if "up" in args:
                raise subprocess.CalledProcessError(1, args)
        with patch.object(remote.subprocess, "run", side_effect=fail_up):
            with self.assertRaises(subprocess.CalledProcessError):
                remote.deploy(self.directory, self.payload)
        self.assertFalse((self.directory / "deployment.json").exists())
        with patch.object(remote.subprocess, "run") as run:
            self.assertEqual(remote.deploy(self.directory, dict(self.payload, version="1.2.3-dev.2"))["status"], "skipped-older-release")
            run.assert_not_called()
            self.assertEqual(remote.deploy(self.directory, self.payload)["status"], "deployed")

    def test_rejects_floating_images_and_unsafe_ssh_settings(self):
        with patch.object(remote.subprocess, "run") as run:
            with self.assertRaises(ValueError):
                remote.deploy(self.directory, dict(self.payload, core="ghcr.io/citadel-p/citadel:dev"))
            run.assert_not_called()
        env = dict(CITADEL_DEMO_HOST="demo.example.com", CITADEL_DEMO_USER="citadel",
                   CITADEL_DEMO_DIRECTORY="/opt/citadel-demo", CITADEL_DEMO_URL="https://demo.example.com")
        self.assertEqual(demo.settings(env)[2], "22")
        for change in [dict(CITADEL_DEMO_HOST="-oProxyCommand=bad"), dict(CITADEL_DEMO_USER="user;bad"),
                       dict(CITADEL_DEMO_PORT="0"), dict(CITADEL_DEMO_URL="http://demo.example.com"),
                       dict(CITADEL_DEMO_DIRECTORY="/")]:
            with self.assertRaises(ValueError):
                demo.settings(dict(env, **change))

    def test_demo_dry_run_and_manual_context_cannot_write(self):
        value = dev_record()
        metadata_file = self.directory / "version.json"
        metadata_file.write_text(json.dumps(value["metadata"]))
        argv = ["demo.py", "--channel", "dev", "--repository", "Citadel-P/Citadel", "--metadata", str(metadata_file),
                "--identity", "/unused/key", "--known-hosts", "/unused/known_hosts"]
        env = dict(CITADEL_DEMO_HOST="demo.example.com", CITADEL_DEMO_USER="citadel",
                   CITADEL_DEMO_DIRECTORY="/opt/citadel-demo", CITADEL_DEMO_URL="https://demo.example.com",
                   GITHUB_EVENT_NAME="workflow_dispatch", GITHUB_REF="refs/tags/" + value["tag"],
                   GITHUB_SHA=value["metadata"]["sourceRevision"])
        with patch.dict(demo.os.environ, env, clear=True), patch.object(demo.sys, "argv", argv), \
             patch.object(demo, "deployment_payload", return_value=self.payload), \
             patch.object(demo.subprocess, "run") as run, patch("builtins.print") as output:
            demo.main()
            self.assertTrue(json.loads(output.call_args.args[0])["dryRun"])
            run.assert_not_called()
            argv.append("--apply")
            with self.assertRaisesRegex(ValueError, "tag push context"):
                demo.main()
            run.assert_not_called()

    def test_remote_channel_and_version_validation(self):
        for channel, version in (("dev", "1.2.3-dev.10"), ("latest", "1.2.3")):
            remote.validate(dict(self.payload, channel=channel, version=version))
        for change in (dict(channel="latest"), dict(version="1.2.3"), dict(channel="other"),
                       dict(version="1.2.3-dev.01"), dict(version="1.2.3-dev.0"),
                       dict(channel="latest", version="1.2.3-rc.1"), dict(version="1.2.3-dev.x"),
                       dict(core="ghcr.io/citadel-p/citadel:latest"),
                       dict(agent="ghcr.io/citadel-p/citadel.agent:dev"),
                       dict(core="ghcr.io/other/citadel@sha256:" + "a" * 64)):
            with self.subTest(change=change), self.assertRaises(ValueError):
                remote.validate(dict(self.payload, **change))

    def test_stable_ordering_and_channel_pinning(self):
        stable = dict(self.payload, channel="latest", version="1.10.0")
        self.assertGreater(remote.order("1.2.3-dev.10", "dev"), remote.order("1.2.3-dev.9", "dev"))
        self.assertGreater(remote.order("1.10.0", "latest"), remote.order("1.9.9", "latest"))
        with patch.object(remote.subprocess, "run") as run:
            remote.deploy(self.directory, stable)
            self.assertEqual((self.directory / ".deployment-channel").read_text(), "latest\n")
            run.reset_mock()
            self.assertEqual(remote.deploy(self.directory, dict(stable, version="1.9.9"))["status"], "skipped-older-release")
            run.assert_not_called()
            with self.assertRaisesRegex(ValueError, "pinned to channel"):
                remote.deploy(self.directory, self.payload)
            run.assert_not_called()

    def test_invalid_channel_guard_blocks_before_compose_mutation(self):
        for content in ("", "invalid\n", "dev\n\n", " dev\n"):
            (self.directory / ".deployment-channel").write_text(content)
            with self.subTest(content=content), patch.object(remote.subprocess, "run") as run:
                with self.assertRaisesRegex(ValueError, "Invalid .deployment-channel"):
                    remote.deploy(self.directory, self.payload)
                run.assert_not_called()
                self.assertFalse((self.directory / "docker-compose.yml").exists())

    def test_legacy_dev_attempt_is_preserved_and_cannot_initialize_stable(self):
        legacy = {k: self.payload[k] for k in ("version", "core", "agent")}
        path = self.directory / "deployment-attempt.json"
        path.write_text(json.dumps(legacy))
        with patch.object(remote.subprocess, "run") as run:
            with self.assertRaisesRegex(ValueError, "pinned to channel"):
                remote.deploy(self.directory, dict(self.payload, channel="latest", version="1.2.3"))
            self.assertEqual(json.loads(path.read_text()), legacy)
            self.assertFalse((self.directory / ".deployment-channel").exists())
            self.assertEqual(remote.deploy(self.directory, dict(self.payload, version="1.2.3-dev.9"))["status"], "skipped-older-release")
            run.assert_not_called()
        self.assertEqual(json.loads(path.read_text()), {"channel": "dev", **legacy})

    def test_inconsistent_history_cannot_reset_attempt_guard(self):
        identity = {k: self.payload[k] for k in remote.IDENTITY}
        attempt = self.directory / "deployment-attempt.json"
        completed = self.directory / "deployment.json"
        for value in ({"bad": "state"}, dict(identity, version="1.2.3-dev.11"),
                      dict(identity, core=identity["core"].replace("a" * 64, "c" * 64)),
                      dict(identity, channel="latest", version="1.2.3")):
            attempt.write_text(json.dumps(identity))
            completed.write_text(json.dumps(value))
            with self.subTest(value=value), patch.object(remote.subprocess, "run") as run:
                with self.assertRaises(ValueError):
                    remote.deploy(self.directory, self.payload)
                run.assert_not_called()
                self.assertFalse((self.directory / ".deployment-channel").exists())
                self.assertEqual(json.loads(attempt.read_text()), identity)

    def test_compose_failure_before_up_does_not_advance_attempt(self):
        with patch.object(remote.subprocess, "run", side_effect=subprocess.CalledProcessError(1, ["docker"])):
            with self.assertRaises(subprocess.CalledProcessError):
                remote.deploy(self.directory, self.payload)
        self.assertFalse((self.directory / "deployment-attempt.json").exists())
        self.assertIn("PG_PASSWORD=private\n", (self.directory / ".env").read_text())

    def test_lock_wait_is_bounded(self):
        with patch.object(remote.fcntl, "flock", side_effect=BlockingIOError), \
             patch.object(remote.time, "monotonic", side_effect=[0, 121]), self.assertRaises(TimeoutError):
            remote.acquire_lock(object())

    def test_public_health_requires_ok_object(self):
        for data, accepted in (({"status": "ok"}, True), ({"status": "error"}, False), ([], False)):
            response = io.StringIO(json.dumps(data))
            response.status = 200
            with self.subTest(data=data), patch.object(demo.urllib.request, "urlopen", return_value=response) as request, \
                 patch.object(demo.time, "sleep"):
                if accepted:
                    demo.verify_health("https://demo.example.com")
                    self.assertEqual(request.call_args.args[0].get_header("User-agent"), "Citadel-Release-Healthcheck/1.0")
                else:
                    with self.assertRaisesRegex(ValueError, "health check failed"):
                        demo.verify_health("https://demo.example.com")

    def test_runner_reports_failures_and_checks_source_before_ssh(self):
        value = dev_record(10)
        metadata_file = self.directory / "version.json"
        metadata_file.write_text(json.dumps(value["metadata"]))
        summary = self.directory / "summary.md"
        env = dict(CITADEL_DEMO_HOST="demo.example.com", CITADEL_DEMO_USER="citadel",
                   CITADEL_DEMO_DIRECTORY="/opt/citadel", CITADEL_DEMO_URL="https://demo.example.com",
                   GITHUB_EVENT_NAME="push", GITHUB_REF="refs/tags/" + value["tag"],
                   GITHUB_SHA=value["metadata"]["sourceRevision"], GITHUB_STEP_SUMMARY=str(summary))
        argv = ["demo.py", "--channel", "dev", "--apply", "--repository", "Citadel-P/Citadel",
                "--metadata", str(metadata_file), "--identity", "/unused", "--known-hosts", "/unused"]
        with patch.dict(demo.os.environ, env, clear=True), patch.object(demo.sys, "argv", argv), \
             patch.object(demo, "deployment_payload", return_value=self.payload) as payload, \
             patch.object(demo.subprocess, "check_output", return_value="wrong") as head, \
             patch.object(demo.subprocess, "run") as run:
            with self.assertRaisesRegex(ValueError, "checkout"):
                demo.main()
            run.assert_not_called()
            self.assertIn("failed-preflight", summary.read_text())
            head.return_value = value["metadata"]["sourceRevision"]
            run.side_effect = subprocess.CalledProcessError(1, ["ssh"])
            with self.assertRaises(subprocess.CalledProcessError):
                demo.main()
            self.assertIn("failed-remote-deployment", summary.read_text())
            run.side_effect = None
            for status in ("skipped-incompatible-catalog", "skipped-database-inspection-unavailable", "skipped-update-owned"):
                run.return_value = subprocess.CompletedProcess([], 0, json.dumps({
                    "status": status, **{k: self.payload[k] for k in remote.IDENTITY}}))
                with patch.object(demo, "verify_health") as health, patch("builtins.print"), self.assertRaisesRegex(ValueError, "blocked"):
                    demo.main()
                health.assert_not_called()
                self.assertIn(status, summary.read_text())
            run.return_value = subprocess.CompletedProcess([], 0, json.dumps({"status": "deployed", **{k: self.payload[k] for k in remote.IDENTITY}}))
            with patch.object(demo, "verify_health", side_effect=ValueError("health check failed")), self.assertRaises(ValueError):
                demo.main()
            self.assertIn("failed-public-health", summary.read_text())
            self.assertIn(self.payload["core"], summary.read_text())
            self.assertNotIn("private", summary.read_text())
            with patch.object(demo, "verify_health") as health, patch("builtins.print"):
                demo.main()
                health.assert_called_once_with(env["CITADEL_DEMO_URL"])
                run.reset_mock()
                payload.return_value = {"status": "skipped-stale-alias", **self.payload}
                demo.main()
                run.assert_not_called()
                self.assertIn("skipped-stale-alias", summary.read_text())
            payload.return_value = self.payload
            with patch.object(demo, "verify_health"), patch("builtins.print"):
                demo.main()
            ssh = run.call_args.args[0]
            for option in ("BatchMode=yes", "IdentitiesOnly=yes", "StrictHostKeyChecking=yes"):
                self.assertIn(option, ssh)

    def test_failed_https_health_check_fails_job(self):
        with patch.object(demo.urllib.request, "urlopen", side_effect=OSError("unreachable")), \
             patch.object(demo.time, "sleep"):
            with self.assertRaisesRegex(ValueError, "health check failed"):
                demo.verify_health("https://demo.example.com")


class DeploymentWorkflowTests(unittest.TestCase):
    def test_publication_dependencies_channel_gates_and_shared_lock(self):
        source = (ROOT / ".github/workflows/ci.yml").read_text()
        jobs = dict(re.findall(r"^  ([a-z][a-z0-9-]*):\n(.*?)(?=^  [a-z][a-z0-9-]*:|\Z)", source, re.M | re.S))
        for job in ("publish", "publish-development", "deploy-preview", "deploy-demo-stable"):
            with self.subTest(job=job):
                self.assertIn("group: citadel-product-publication", jobs[job])
                self.assertIn("cancel-in-progress: false", jobs[job])
                self.assertIn("queue: max", jobs[job])
        for job, channel, output, dependency, environment, toggle in (
            ("deploy-preview", "dev", "development", "publish-development", "preview", "CITADEL_PREVIEW_DEPLOY_ENABLED"),
            ("deploy-demo-stable", "latest", "release", "publish", "demo", "CITADEL_DEMO_DEPLOY_ENABLED"),
        ):
            block = jobs[job]
            self.assertIn(f"needs: [version, {dependency}]", block)
            condition = re.search(r"^    if: (.+)$", block, re.M).group(1)
            self.assertEqual(condition, f"always() && !cancelled() && needs.version.result == 'success' && needs.version.outputs.{output} == 'true' && vars.{toggle} == 'true' && (needs.{dependency}.result == 'success' || needs.version.outputs.completed == 'true')")
            self.assertIn(f"environment:\n      name: {environment}\n", block)
            self.assertNotIn("CITADEL_DEMO_CHANNEL", block)
            self.assertIn("ref: ${{ needs.version.outputs.revision }}", block)
            self.assertIn("uses: ./.github/actions/deploy-demo", block)
            self.assertIn(f"channel: {channel}", block)
            self.assertNotIn("ssh ", block)
        for job in ('rust-checks', 'rust-tests', 'rust-openapi', 'frontend-tests', 'candidates', 'documentation', 'publish', 'publish-development'):
            condition = re.search(r"^    if: (.+)$", jobs[job], re.M).group(1)
            self.assertIn("needs.version.outputs.completed != 'true'", condition)
        self.assertIn('completed: ${{ steps.preflight.outputs.completed }}', jobs['version'])
        action = (ROOT / ".github/actions/deploy-demo/action.yml").read_text()
        self.assertIn('--channel "$CHANNEL"', action)
        self.assertIn("if: always()", action)
        self.assertIn("rm -rf \"$RUNNER_TEMP/demo-ssh\"", action)


if __name__ == "__main__":
    unittest.main()
