import {
  AutoUpdateStatus,
  DeploymentStatus,
  PlatformStatus,
  ResourceControlState,
  type DeploymentView,
} from '@/api/generated/api.types';
import { createWorkloadHealth } from '@/test/factories/resources';
import { renderCitadel } from '@/test/render-citadel';
import { screen, within } from '@testing-library/react';
import { DeploymentsTable } from './table';

const neverChecked = '0001-01-01T00:00:00+00:00';
const deployment: DeploymentView = {
  id: '019fba8b-3629-7553-8eb1-a7b011f9d5a0',
  name: 'web',
  imageName: 'nginx',
  platformId: 'host',
  platformName: 'prod-01',
  platformStatus: PlatformStatus.Online,
  tags: [],
  status: DeploymentStatus.Healthy,
  controlState: ResourceControlState.Idle,
  createdAt: '2026-01-01T00:00:00Z',
  createdByActorId: 'actor',
  hasPendingDesiredChanges: false,
  rowVersion: 1,
  spec: { image: { $type: 'Local', imageId: 'image' } },
  probeHealth: createWorkloadHealth(),
};

it('only links the deployment image when Docker has reported its ID', () => {
  const { rerender } = renderCitadel(<DeploymentsTable items={[deployment]} isLoading={false} actions={{}} />);
  expect(screen.getByText('nginx').closest('a')).toBeNull();
  const running = { ...deployment, dockerImageId: 'sha256:7f7d30b7fdd0abcd' };
  rerender(<DeploymentsTable items={[running]} isLoading={false} actions={{}} />);
  expect(screen.getByRole('link', { name: 'nginx' })).toHaveAttribute('href', '/platforms/host/images/7f7d30b7fdd0/');
});

it('shows the image comparison directly on hover over Update status', async () => {
  const item: DeploymentView = {
    ...deployment,
    spec: { image: { $type: 'External', imageTag: 'traefik:latest', registryId: 'docker-hub' } },
    autoUpdateState: {
      status: AutoUpdateStatus.UpdateAvailable,
      lastCheckedAt: '2026-12-29T13:00:00Z',
      currentDigest: 'sha256:abc',
      remoteDigest: 'sha256:def',
      imageDetails: [
        {
          os: 'linux',
          architecture: 'amd64',
          currentVersion: 'v3.8.0',
          availableVersion: 'v3.8.3',
          rebuilt: false,
          release: {
            repository: 'traefik/traefik',
            tag: 'v3.8.3',
            url: 'https://github.com/traefik/traefik/releases/tag/v3.8.3',
          },
        },
      ],
    },
  };
  const { user } = renderCitadel(<DeploymentsTable items={[item]} isLoading={false} actions={{}} />);
  const trigger = screen.getByRole('button', { name: 'Update Available' });
  expect(screen.queryByRole('dialog')).toBeNull();
  await user.hover(trigger);
  const card = within(await screen.findByRole('dialog', { name: 'Update Available' }));
  expect(card.getByText('traefik:latest')).toBeVisible();
  expect(card.getByText('Running').parentElement).toHaveTextContent('v3.8.0');
  expect(card.getByText('Available').parentElement).toHaveTextContent('v3.8.3');
  expect(card.getByText('linux/amd64')).toBeVisible();
  expect(card.queryByText('View release')).toBeNull();
  expect(card.getByRole('link', { name: 'traefik/traefik · v3.8.3' })).toHaveAttribute(
    'href',
    'https://github.com/traefik/traefik/releases/tag/v3.8.3',
  );
  expect(card.queryByRole('button', { name: 'Image details' })).toBeNull();
  await user.click(card.getByRole('button', { name: 'Copy available image digest' }));
  expect(await navigator.clipboard.readText()).toBe('sha256:def');
  await user.keyboard('{Escape}');
  expect(trigger).toHaveFocus();
});

it.each([
  [AutoUpdateStatus.UpToDate, 'Up to date', 'Not checked since deployment'],
  [AutoUpdateStatus.Failed, 'Failed', 'No update check recorded'],
])('explains a %s status that has no check time', async (status, label, text) => {
  const item: DeploymentView = {
    ...deployment,
    autoUpdateState: { status, lastCheckedAt: neverChecked, currentDigest: 'sha256:abc', remoteDigest: 'sha256:abc' },
  };
  const { user } = renderCitadel(<DeploymentsTable items={[item]} isLoading={false} actions={{}} />);

  await user.hover(await screen.findByText(label));

  expect(await screen.findByText(text)).toBeVisible();
});
