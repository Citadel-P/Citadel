import copy
import importlib.util
import io
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import call, patch

from test_release import fixture_oci

ROOT=Path(__file__).resolve().parents[2]
spec=importlib.util.spec_from_file_location('candidates',ROOT/'src/tools/release/candidates.py')
candidates=importlib.util.module_from_spec(spec)
spec.loader.exec_module(candidates)


class CandidateIdentityTests(unittest.TestCase):
    def test_upgrade_descriptor_is_read_from_core_without_network_or_database(self):
        metadata = dict(displayVersion='1.2.3')
        descriptor = candidates.release.expected_upgrade_descriptor(metadata)
        with patch.object(candidates.release.version, 'run', return_value=json.dumps(descriptor)) as run:
            self.assertEqual(candidates.check_upgrade_descriptor('core-candidate', metadata), descriptor)
            run.assert_called_once_with('docker', 'run', '--rm', '--network=none', 'core-candidate', 'upgrade-descriptor-json')
        for field, value in [('schemaVersion', 3), ('product', 'other'), ('targetVersion', '1.2.4'),
                             ('targetCatalogSha256', 'a'*64), ('installerFormat', 2), ('updateProtocol', 2),
                             ('migrationCatalog', '{}'), ('agentProtocol', 999)]:
            with self.subTest(field=field), patch.object(candidates.release.version, 'run',
                    return_value=json.dumps(dict(descriptor, **{field:value}))):
                with self.assertRaisesRegex(ValueError, 'upgrade descriptor'):
                    candidates.check_upgrade_descriptor('core-candidate', metadata)

    def test_suites_exercise_the_current_pair_and_propagate_every_failure(self):
        python = candidates.sys.executable
        expected = {
            'runtime': [
                ['bash', 'test/scripts/test-runtime-image.sh', 'core'],
                ['bash', 'test/scripts/test-agent-image.sh', 'agent', 'core', 'version'],
                ['bash', 'test/scripts/test-agent-compatibility.sh', 'agent'],
                [python, 'test/scripts/test-update-registration.py', 'core'],
                [python, 'test/scripts/test-update-registration.py', 'core', '--automatic'],
            ],
            'agent': [['bash', 'test/scripts/test-agent-acceptance.sh', 'core', 'agent']],
            'upgrade': [[python, 'test/scripts/test-instance-upgrade-local.py', '--runtime-image', 'core']],
        }
        self.assertEqual(set(expected), set(candidates.SUITES))
        for suite, commands in expected.items():
            with patch.object(candidates.subprocess, 'run') as run:
                candidates.run_suite(suite, 'core', 'agent', 'version')
                self.assertEqual(run.call_args_list, [call(cmd, check=True) for cmd in commands])
            for index, command in enumerate(commands):
                failure = candidates.subprocess.CalledProcessError(1, command)
                with self.subTest(command=command), patch.object(candidates.subprocess, 'run',
                        side_effect=[None] * index + [failure]), self.assertRaises(type(failure)):
                    candidates.run_suite(suite, 'core', 'agent', 'version')

    def test_parallel_suites_require_identical_images_and_complete_evidence(self):
        metadata = dict(displayVersion='1.2.3', informationalVersion='1.2.3+fixture')
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            for arch in candidates.release.POLICY['architectures']:
                for component in ('agent', 'core'):
                    fixture_oci(directory / f'{component}-{arch}.oci.tar', arch)
                for suite in candidates.SUITES:
                    with patch.object(candidates.release.version, 'run'), patch.object(candidates, 'run_suite'), \
                            patch.object(candidates, 'check_image', return_value={'configDigest': 'a'}), \
                            patch.object(candidates, 'check_upgrade_descriptor',
                                         return_value=candidates.release.expected_upgrade_descriptor(metadata)):
                        report = candidates.exercise(directory, arch, metadata, suite)
                    (directory / f'{suite}-{arch}.json').write_text(json.dumps(report))
                evidence = candidates.combine(directory, arch, metadata)
                (directory / f'evidence-{arch}.json').write_text(json.dumps(evidence))
            candidates.release.validate_evidence(directory, metadata)
            path = directory / 'upgrade-amd64.json'
            original = json.loads(path.read_text())
            path.unlink()
            with self.assertRaises(FileNotFoundError):
                candidates.combine(directory, 'amd64', metadata)
            for change in [dict(architecture='arm64'), dict(metadata={}), dict(passed=False),
                           dict(checks=candidates.IDENTITY), dict(upgradeDescriptor={}),
                           dict(testedImages={'core': {}, 'agent': {}}), dict(artifacts={})]:
                with self.subTest(change=change), self.assertRaises(ValueError):
                    path.write_text(json.dumps(dict(original, **change)))
                    candidates.combine(directory, 'amd64', metadata)
            path.write_text(json.dumps(original))
            (directory / 'core-amd64.oci.tar').write_bytes(b'replacement')
            with self.assertRaises(ValueError):
                candidates.combine(directory, 'amd64', metadata)

    def test_display_informational_revision_and_loaded_artifact_checked_independently(self):
        metadata=dict(productVersion='1.2.3',displayVersion='1.2.3-dev.5.g0123456789ab',
                      informationalVersion='1.2.3-dev.5.g0123456789ab+height.5.sha.'+'a'*40,
                      sourceRevision='a'*40)
        binary=dict(version=metadata['displayVersion'],informationalVersion=metadata['informationalVersion'],protocolVersion=3)
        image=dict(Architecture='amd64',Id='sha256:'+'b'*64,Config={'Labels':{
            'org.opencontainers.image.version':metadata['productVersion'],
            'org.opencontainers.image.revision':metadata['sourceRevision'],
            'com.citadel.informational-version':metadata['informationalVersion']}})
        with patch.object(candidates.release.version,'run',side_effect=[json.dumps(binary),json.dumps([image])]):
            candidates.check_image('candidate',metadata,'amd64',image['Id'])
        for failure in ['display','informational','revision','archive','architecture','protocol','qualification']:
            with self.subTest(failure=failure):
                actual=copy.deepcopy(binary); inspected=copy.deepcopy(image)
                if failure=='display': actual['version']='1.2.3'
                if failure=='informational': actual['informationalVersion']='1.2.3'
                if failure=='revision': inspected['Config']['Labels']['org.opencontainers.image.revision']+='-dirty'
                if failure=='archive': inspected['Id']='sha256:'+'c'*64
                if failure=='architecture': inspected['Architecture']='arm64'
                if failure=='protocol': actual['protocolVersion']=2
                if failure=='qualification': actual['qualificationBuild']=True
                with patch.object(candidates.release.version,'run',side_effect=[json.dumps(actual),json.dumps([inspected]), ValueError('Unverified export')]):
                    with self.assertRaises(ValueError): candidates.check_image('candidate',metadata,'amd64',image['Id'])

    def test_manifest_image_id_requires_matching_exported_config_bytes(self):
        metadata = dict(productVersion='1.2.3', displayVersion='1.2.3',
                        informationalVersion='1.2.3+fixture', sourceRevision='a'*40)
        binary = dict(version='1.2.3', informationalVersion='1.2.3+fixture', protocolVersion=3)
        config = b'{"architecture":"amd64","config":{"Labels":{}},"rootfs":{"diff_ids":["original"]}}'
        digest = candidates.release.digest(config)
        image = dict(Architecture='amd64', Id='sha256:'+'b'*64, Config={'Labels':{
            'org.opencontainers.image.version':'1.2.3',
            'org.opencontainers.image.revision':'a'*40,
            'com.citadel.informational-version':'1.2.3+fixture'}})
        for mode in ['exact', 'changed', 'ambiguous', 'missing', 'symlink']:
            with self.subTest(mode=mode):
                def command(*args):
                    if args[:2] == ('docker', 'run'):
                        return json.dumps(binary)
                    if args[:3] == ('docker', 'image', 'inspect'):
                        return json.dumps([image])
                    self.assertEqual(args[:4], ('docker', 'image', 'save', '--output'))
                    self.assertEqual(args[5], image['Id'])
                    # Retain a digest-looking filename even when its bytes differ.
                    name = 'blobs/sha256/' + digest.removeprefix('sha256:')
                    manifest = [{'Config':name}]
                    if mode == 'ambiguous': manifest *= 2
                    with tarfile.open(args[4], 'w') as output:
                        entries = [('manifest.json', json.dumps(manifest).encode())]
                        if mode != 'missing':
                            entries.append((name, config if mode != 'changed' else config.replace(b'original', b'changed')))
                        for filename, data in entries:
                            entry = tarfile.TarInfo(filename)
                            if filename == name and mode == 'symlink':
                                entry.type = tarfile.SYMTYPE
                                entry.linkname = 'manifest.json'
                                output.addfile(entry)
                            else:
                                entry.size = len(data)
                                output.addfile(entry, io.BytesIO(data))
                    return ''
                with patch.object(candidates.release.version, 'run', side_effect=command):
                    if mode == 'exact':
                        result = candidates.check_image('candidate', metadata, 'amd64', digest)
                        self.assertEqual(result['configDigest'], digest)
                    else:
                        with self.assertRaises(ValueError):
                            candidates.check_image('candidate', metadata, 'amd64', digest)
