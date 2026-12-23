import { screen } from '@testing-library/react';
import { type BackupSourceSpec, type PlatformView } from '@/api/generated/api.types';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { renderCitadel } from '@/test/render-citadel';
import type { BackupPolicyDetails } from './form';
import { BackupPolicySummary } from './backup-policy-summary';

vi.mock('@/lib/hooks', async (original) => ({
  ...(await original<typeof import('@/lib/hooks')>()),
  useRead: (operation: string) => ({
    data:
      operation === 'getStackBackupSourcePreview'
        ? { data: { stackId: 'stack', stackName: 'Voting app', platformId: 'platform', platformName: 'Docker' } }
        : undefined,
  }),
}));

function policy(source: BackupSourceSpec) {
  return {
    id: 'policy',
    firstSuccessfulRunAt: '2026-01-03T08:03:00Z',
    source,
    backupRepositoryId: 'repo',
    repositories: [{ id: 'repo', name: 'Offsite' }],
    latestRun: { status: 'Failed', startedAt: '2026-01-04T08:00:00Z', completedAt: '2026-01-04T08:01:07Z' },
  } as BackupPolicyDetails;
}

it('links the saved platform, exact node volume and repository even when the latest run failed', () => {
  const platform = { id: 'platform', name: 'Docker', status: 'Online' } as PlatformView;
  const resource = policy({
    $type: 'DockerVolume',
    platformId: 'platform',
    volumeName: 'votes',
    dockerNodeId: 'node-1',
  });
  renderCitadel(
    <PlatformInventoryContext.Provider value={{ platformsLive: true, isLoading: false, platforms: [platform] }}>
      <BackupPolicySummary resource={resource} />
    </PlatformInventoryContext.Provider>,
  );
  expect(screen.getByRole('link', { name: 'Docker' })).toHaveAttribute('href', '/platforms/edit/platform');
  expect(screen.getByRole('link', { name: 'votes' })).toHaveAttribute(
    'href',
    '/platforms/platform/volumes/votes?dockerNodeId=node-1',
  );
  expect(screen.getByText('node-1')).toBeVisible();
  expect(screen.getByRole('link', { name: 'Offsite' })).toHaveAttribute('href', '/backup-repositories/edit/repo');
  expect(screen.getByRole('img', { name: 'Last run: Failed' })).toBeVisible();
  expect(screen.getByText('1m 7s')).toBeVisible();
});

it('keeps selectors in Config until success and never reuses a previous duration', () => {
  const resource = policy({ $type: 'CitadelSystem' });
  const view = renderCitadel(<BackupPolicySummary resource={{ ...resource, firstSuccessfulRunAt: null }} />);
  expect(screen.queryByText('Citadel system')).not.toBeInTheDocument();
  expect(screen.queryByText('Repository')).not.toBeInTheDocument();
  view.rerender(<BackupPolicySummary resource={{ ...resource, latestRun: null }} />);
  expect(screen.getByText('Citadel system')).toBeVisible();
  expect(screen.queryByText('Platform')).not.toBeInTheDocument();
  expect(screen.getByText('No runs')).toBeVisible();
  expect(screen.queryByText('1m 7s')).not.toBeInTheDocument();
});

it('uses the workload preview and omits unavailable links', () => {
  const resource = policy({ $type: 'Stack', stackId: 'stack' });
  const view = renderCitadel(<BackupPolicySummary resource={{ ...resource, repositories: [] }} />);
  expect(screen.getByRole('link', { name: 'Voting app' })).toHaveAttribute('href', '/stacks/edit/stack');
  expect(screen.getByText('Docker')).toBeVisible();
  expect(screen.getAllByRole('link')).toHaveLength(1);
  view.rerender(
    <BackupPolicySummary
      resource={{
        ...resource,
        source: { $type: 'BindMount', platformId: 'platform', hostPath: '/srv/data' },
        repositories: [],
      }}
    />,
  );
  expect(screen.getByText('/srv/data')).toBeVisible();
  expect(screen.queryByRole('link')).not.toBeInTheDocument();
});
