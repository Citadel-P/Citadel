#!/usr/bin/env python3
"""Check each candidate's embedded versions and emit acceptance evidence."""
import argparse
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

sys.path.insert(0, str(Path(__file__).parent))
import release


# Every runner independently loads and verifies the same pair before testing it.
IDENTITY = ["independent-binary-and-oci-versions", "embedded-upgrade-descriptor"]
SUITES = {
    "runtime": ["core-runtime", "agent-image", "agent-compatibility", "update-registration"],
    "agent": ["candidate-acceptance"],
    "upgrade": ["update-lifecycle"],
}


def run_suite(suite, core, agent, version):
    if suite == "runtime":
        subprocess.run(["bash", "test/scripts/test-runtime-image.sh", core], check=True)
        subprocess.run(["bash", "test/scripts/test-agent-image.sh", agent, core, version], check=True)
        subprocess.run(["bash", "test/scripts/test-agent-compatibility.sh", agent], check=True)
        subprocess.run([sys.executable, "test/scripts/test-update-registration.py", core], check=True)
        subprocess.run([sys.executable, "test/scripts/test-update-registration.py", core, "--automatic"], check=True)
    elif suite == "agent":
        subprocess.run(["bash", "test/scripts/test-agent-acceptance.sh", core, agent], check=True)
    elif suite == "upgrade":
        subprocess.run([sys.executable, "test/scripts/test-instance-upgrade-local.py", "--runtime-image", core], check=True)
    else:
        raise ValueError(f"Unknown candidate suite: {suite}")


def archive_hashes(directory, arch):
    return {c: release.version.sha256(directory / f"{c}-{arch}.oci.tar") for c in ("agent", "core")}


def combine(directory, arch, metadata):
    expected = dict(schemaVersion=1, passed=True, metadata=metadata,
                    artifacts=archive_hashes(directory, arch), architecture=arch,
                    upgradeDescriptor=release.expected_upgrade_descriptor(metadata))
    completed = set()
    for suite, checks in SUITES.items():
        report = json.loads((directory / f"{suite}-{arch}.json").read_text())
        if report["passed"] is not True or report["checks"] != IDENTITY + checks:
            raise ValueError(f"Missing or failed {suite} checks for {arch}")
        if any(report[key] != value for key, value in expected.items()):
            raise ValueError(f"Mismatched {suite} acceptance evidence for {arch}")
        if set(report["testedImages"]) != set(expected["artifacts"]):
            raise ValueError(f"Incomplete {suite} image identities for {arch}")
        expected["testedImages"] = report["testedImages"]
        completed.update(report["checks"])
    if completed != set(release.CANDIDATE_CHECKS):
        raise ValueError("Incomplete candidate checks")
    # Keep the original JSON field and check order for byte-identical recovery.
    return dict(schemaVersion=1, passed=True, metadata=metadata, artifacts=expected["artifacts"],
                architecture=arch, testedImages=expected["testedImages"],
                upgradeDescriptor=expected["upgradeDescriptor"], checks=release.CANDIDATE_CHECKS)


def loaded_config_digest(image_id):
    # Containerd-backed Docker stores expose a manifest digest as ImageInspect.Id.
    # Export that immutable image ID and hash its config bytes, rather than
    # mistaking the manifest ID for the original candidate's config digest.
    with tempfile.TemporaryDirectory() as temporary:
        archive = Path(temporary) / "loaded.tar"
        release.version.run("docker", "image", "save", "--output", str(archive), image_id)
        with tarfile.open(archive) as source:
            def read(name):
                member = source.getmember(name)
                if not member.isfile() or member.size > 16 * 1024 * 1024:
                    raise ValueError("Invalid loaded candidate metadata")
                return source.extractfile(member).read()
            try:
                manifests = json.loads(read("manifest.json"))
                if not isinstance(manifests, list) or len(manifests) != 1:
                    raise ValueError("Expected one loaded candidate image")
                return release.digest(read(manifests[0]["Config"]))
            except (KeyError, TypeError, tarfile.TarError) as error:
                raise ValueError("Cannot verify loaded candidate config") from error


def check_image(image, metadata, arch, config_digest):
    actual = json.loads(release.version.run("docker", "run", "--rm", "--network=none", image, "version-json"))
    if actual.get("qualificationBuild"):
        raise ValueError("Test-only qualification executables cannot be published")
    for field, embedded in [("displayVersion", "version"), ("informationalVersion", "informationalVersion")]:
        if actual.get(embedded) != metadata[field]:
            raise ValueError(f"{image}: wrong embedded {embedded}")
    info = json.loads(release.version.run("docker", "image", "inspect", image))[0]
    labels = info["Config"]["Labels"]
    expected = {"org.opencontainers.image.version": metadata["productVersion"],
                "org.opencontainers.image.revision": metadata["sourceRevision"],
                "com.citadel.informational-version": metadata["informationalVersion"]}
    if (any(labels.get(k) != v for k, v in expected.items()) or info["Architecture"] != arch
            or actual.get("protocolVersion") != release.POLICY["protocolVersion"]):
        raise ValueError(f"{image}: OCI metadata differs from resolved identity")
    if info["Id"] != config_digest and loaded_config_digest(info["Id"]) != config_digest:
        raise ValueError(f"{image}: loaded config differs from the candidate archive")
    return dict(identity=actual, configDigest=config_digest, architecture=arch)


def check_upgrade_descriptor(image, metadata):
    descriptor = json.loads(release.version.run(
        "docker", "run", "--rm", "--network=none", image, "upgrade-descriptor-json"))
    if descriptor != release.expected_upgrade_descriptor(metadata):
        raise ValueError(f"{image}: embedded upgrade descriptor differs from the build contract")
    return descriptor


def exercise(directory, arch, metadata, suite):
    images = {component: f"citadel-{component}:candidate" for component in ["agent", "core"]}
    tested = {}
    before = archive_hashes(directory, arch)
    for component, image in images.items():
        with tempfile.TemporaryDirectory() as temporary:
            layout = Path(temporary)
            release.unpack(directory / f"{component}-{arch}.oci.tar", layout)
            _, config_digest = release.platform_manifest(layout, arch)
            release.version.run("skopeo", "copy", "oci:" + str(layout), "docker-daemon:" + image)
        tested[component] = check_image(image, metadata, arch, config_digest)
    descriptor = check_upgrade_descriptor(images["core"], metadata)
    run_suite(suite, images["core"], images["agent"], metadata["informationalVersion"])
    if archive_hashes(directory, arch) != before:
        raise ValueError("Candidate archive changed during acceptance")
    return dict(schemaVersion=1, passed=True, metadata=metadata,
                artifacts=before, architecture=arch, testedImages=tested,
                upgradeDescriptor=descriptor, checks=IDENTITY + SUITES[suite])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directory", required=True, type=Path)
    parser.add_argument("--arch", required=True, choices=release.POLICY["architectures"])
    parser.add_argument("--suite", choices=[*SUITES, "combine"], required=True)
    args = parser.parse_args()
    directory, arch = args.directory, args.arch
    metadata = json.loads((directory / "version.json").read_text())
    if args.suite == "combine":
        result = combine(directory, arch, metadata)
        output = directory / f"evidence-{arch}.json"
    else:
        result = exercise(directory, arch, metadata, args.suite)
        output = directory / f"{args.suite}-{arch}.json"
    output.write_text(json.dumps(result, indent=2) + "\n")


if __name__ == "__main__":
    main()
