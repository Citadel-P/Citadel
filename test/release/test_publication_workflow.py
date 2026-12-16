"""Release workflow helpers with no registry or GitHub mutations."""
import json
from pathlib import Path
import subprocess
import sys
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'src/tools/release'))
import pages
import timing


class PublicationWorkflowTests(unittest.TestCase):
    artifact = dict(name='github-pages-2', id=42, expired=False)

    def wait(self):
        with patch.object(pages.time, 'sleep'):
            pages.wait_for_upload('owner/repo', '123', self.artifact['name'], '42')

    def test_pages_waits_for_current_attempt_only(self):
        action = (ROOT / '.github/actions/publish-docs/action.yml').read_text()
        self.assertIn('name: github-pages-${{ github.run_attempt }}', action)
        self.assertIn('artifact_name: github-pages-${{ github.run_attempt }}', action)
        self.assertLess(action.index('steps.upload.outputs.artifact_id'), action.index('actions/deploy-pages@'))
        replies = [subprocess.TimeoutExpired('gh', 10), json.dumps(dict(total_count=0, artifacts=[])),
                   json.dumps(dict(total_count=1, artifacts=[self.artifact]))]
        with patch.object(pages.subprocess, 'check_output', side_effect=replies) as api:
            self.wait()
            self.assertEqual(api.call_count, 3)
            self.assertEqual(api.call_args.args[0][-1], 'repos/owner/repo/actions/runs/123/artifacts?name=github-pages-2')

    def test_missing_ambiguous_expired_or_replaced_upload_blocks_deployment(self):
        for items in [[self.artifact] * 2, [dict(self.artifact, id=43)],
                      [dict(self.artifact, expired=True)], [dict(self.artifact, name='github-pages-1')]]:
            result = json.dumps(dict(total_count=len(items), artifacts=items))
            with self.subTest(items=items), patch.object(pages.subprocess, 'check_output', return_value=result), \
                    self.assertRaisesRegex(ValueError, 'ambiguous'):
                self.wait()
        with patch.object(pages.subprocess, 'check_output', return_value='{"total_count":0}') as api:
            with self.assertRaisesRegex(RuntimeError, 'did not become visible'):
                self.wait()
            self.assertLessEqual(api.call_count, 10)

    def test_timing_uses_wall_time_across_parallel_jobs_and_pages(self):
        job = dict(name='Agent', started_at='2026-01-01T10:00:00Z',
                   completed_at='2026-01-01T10:10:00Z', conclusion='success')
        result = timing.summary([dict(jobs=[job, dict(job, conclusion='skipped', name='Preview')]),
                                 dict(jobs=[dict(job, name='Core', conclusion='failure',
                                                 completed_at='2026-01-01T10:12:34Z'),
                                            dict(job, name='Timing', conclusion=None)])])
        self.assertIn('**12m 34s**', result)
        self.assertIn('Agent | success | 10m 00s', result)
        self.assertIn('Core | failure | 12m 34s', result)
        self.assertNotIn('Preview', result)
        self.assertNotIn('Timing', result)
