import { screen } from '@testing-library/react';
import { BackupSourcePreview, PlatformStatus } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { WorkloadSourcePreview } from './workload-source-preview';

const preview = {
  deploymentId: 'deployment',
  platformId: 'platform',
  platformName: 'Docker',
  platformStatus: PlatformStatus.Online,
  deploymentName: 'App',
  volumes: [
    { name: 'app-data', kind: 'DeclaredNamed', hasBackupCoverage: true, isExternal: false, isShared: false },
    {
      name: 'generated-runtime-name',
      kind: 'AnonymousNamed',
      hasBackupCoverage: true,
      isExternal: false,
      isShared: false,
    },
    { name: '/srv/app', kind: 'BindMount', hasBackupCoverage: false, isExternal: false, isShared: false },
  ],
  warnings: [],
} satisfies BackupSourcePreview;

it('previews only volumes the deployment policy includes and distinguishes policy existence from protection', () => {
  renderCitadel(<WorkloadSourcePreview kind="Deployment" preview={preview} isLoading={false} hasSelection />);
  expect(screen.getByText('app-data')).toBeVisible();
  expect(screen.getByText('/srv/app')).toBeVisible();
  expect(screen.getByText('Bind mount')).toBeVisible();
  expect(screen.queryByText('generated-runtime-name')).not.toBeInTheDocument();
  expect(screen.getByText(/1 Docker volume is not included/)).toBeVisible();
  expect(screen.getByText('Volume policy configured')).toBeVisible();
  expect(screen.queryByText('Protected')).not.toBeInTheDocument();
});

it('explains when runtime volumes leave a deployment policy with no eligible data', () => {
  renderCitadel(
    <WorkloadSourcePreview
      kind="Deployment"
      preview={{ ...preview, volumes: [preview.volumes[1]] }}
      isLoading={false}
      hasSelection
    />,
  );
  expect(screen.getByText('No supported volumes or bind mounts were resolved for this deployment.')).toBeVisible();
  expect(screen.getByText(/Configure a separate Docker volume policy/)).toBeVisible();
});

it('shows shared stack volumes and warnings including runtime mounts', () => {
  const stack = {
    platformName: preview.platformName,
    platformId: preview.platformId,
    platformStatus: preview.platformStatus,
    stackName: 'Blog',
    stackId: 'stack',
    volumes: [{ ...preview.volumes[1], isShared: true }],
    warnings: ['Shared storage'],
  };
  renderCitadel(<WorkloadSourcePreview kind="Stack" preview={stack} isLoading={false} hasSelection />);
  expect(screen.getByText('Blog')).toBeVisible();
  expect(screen.getByText('Runtime')).toBeVisible();
  expect(screen.getByText('Shared')).toBeVisible();
  expect(screen.getByText('Shared storage')).toBeVisible();
  expect(screen.queryByText(/deployment backup/)).not.toBeInTheDocument();
});

it('distinguishes Swarm task storage by hostname or node ID', () => {
  const swarm = {
    platformId: preview.platformId,
    platformName: preview.platformName,
    platformStatus: preview.platformStatus,
    swarmServiceName: 'App',
    swarmServiceId: 'swarm',
    warnings: [],
    volumes: [
      { ...preview.volumes[0], dockerNodeId: 'node-1' },
      { ...preview.volumes[0], dockerNodeId: 'node-2', nodeHostname: 'worker' },
    ],
  };
  renderCitadel(<WorkloadSourcePreview kind="SwarmService" preview={swarm} isLoading={false} hasSelection />);
  expect(screen.getByText('node-1')).toBeVisible();
  expect(screen.getByText('worker')).toBeVisible();
  expect(screen.queryByText('node-2')).not.toBeInTheDocument();
  expect(screen.getAllByText('app-data')).toHaveLength(2);
});
