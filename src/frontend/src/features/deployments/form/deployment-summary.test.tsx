import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import {
  CheckConfiguration,
  DeploymentStatus,
  HealthStatus,
  PlatformStatus,
  ResourceControlState,
  type DeploymentView,
} from '@/api/generated/api.types';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { createPlatform, createWorkloadHealth } from '@/test/factories/resources';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { DeploymentSummary } from './deployment-summary';
import { useDeploymentGroup } from './hooks/useDeploymentGroup';

vi.mock('@/lib/use-profile-date-time', () => ({
  useProfileDateTimeFormatter: () => (value: Date | string) => new Date(value).toISOString(),
}));

function runningDeployment(now: number): DeploymentView {
  return {
    id: 'web',
    name: 'web',
    createdAt: '2025-01-01T10:00:00Z',
    createdByActorId: 'actor',
    hasPendingDesiredChanges: false,
    rowVersion: 1,
    controlState: ResourceControlState.Idle,
    status: DeploymentStatus.Healthy,
    platformId: 'host',
    platformName: 'edge-01',
    platformStatus: PlatformStatus.Online,
    containerId: 'container',
    dockerContainerId: 'docker',
    dockerImageId: 'sha256:7f7d30b7fdd0abcd',
    imageName: 'nginx:stable',
    tags: [],
    spec: { image: { $type: 'Local', imageId: 'image' } },
    probeHealth: createWorkloadHealth({
      evaluatedAt: now,
      observedAt: now,
      members: [
        {
          name: 'web',
          service: '',
          status: HealthStatus.NoCheck,
          available: true,
          containerId: 'container',
          dockerContainerId: 'docker',
          platformId: 'host',
          state: 'Running',
          observation: {
            configuration: CheckConfiguration.NoCheck,
            observedAt: now,
            startedAt: new Date(now - 50 * 3600_000).toISOString(),
            restartCount: 0,
          },
        },
      ],
    }),
  };
}

function LiveHeader() {
  const { deployment } = useDeploymentGroup('web');
  return deployment && <DeploymentSummary resource={deployment} />;
}

function value(label: string) {
  return screen.getByText(label, { selector: 'dt' }).nextElementSibling;
}

it('follows same-version restart snapshots and disconnects without fetching container or platform details', async () => {
  const fake = new FakeRealtimeConnection();
  const now = Date.now();
  const initial = runningDeployment(now);
  const reads: string[] = [];
  server.use(
    http.get('*/api/v1/*', ({ request }) => {
      const path = new URL(request.url).pathname;
      reads.push(path);
      return path === '/api/v1/deployments/web' ? HttpResponse.json(initial) : new HttpResponse(null, { status: 404 });
    }),
  );
  const platforms = [createPlatform({ id: 'host', name: 'edge-01' })];
  renderCitadel(
    <PlatformInventoryContext value={{ platforms, platformsLive: true, isLoading: false }}>
      <LiveHeader />
    </PlatformInventoryContext>,
    {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    },
  );
  expect(await screen.findByText('2d 2h')).toHaveAttribute(
    'title',
    `Started ${initial.probeHealth.members[0].observation!.startedAt}`,
  );
  expect(value('Restarts')).toHaveTextContent('0');
  expect(screen.getByRole('link', { name: 'nginx:stable' })).toHaveAttribute(
    'href',
    '/platforms/host/images/7f7d30b7fdd0/',
  );
  expect(value('Published ports')).toHaveTextContent('-');
  const restarted = runningDeployment(now);
  restarted.publishedPorts = { bindings: [{ hostPort: 8080, containerPort: '80/tcp' }], truncated: false };
  restarted.dockerImageId = 'sha256:123456abcdef7890';
  restarted.probeHealth.members[0].observation!.restartCount = 2;
  restarted.probeHealth.members[0].observation!.startedAt = new Date(now - 300_000).toISOString();
  await waitFor(() => expect(fake.listenerCount('DeploymentInfoUpdated')).toBe(1));
  act(() => fake.emit('DeploymentInfoUpdated', restarted, 'update'));
  expect(await screen.findByText('5m')).toBeVisible();
  expect(screen.getByRole('link', { name: 'nginx:stable' })).toHaveAttribute(
    'href',
    '/platforms/host/images/123456abcdef/',
  );
  expect(value('Restarts')).toHaveTextContent('2');
  expect(value('Published ports')).toHaveTextContent('8080');
  act(() => fake.reconnecting());
  await waitFor(() => expect(value('Uptime')).toHaveTextContent('-'));
  expect(value('Restarts')).toHaveTextContent('-');
  expect(value('Published ports')).toHaveTextContent('-');
  act(() => fake.reconnected());
  await waitFor(() => expect(fake.listenerCount('DeploymentInfoUpdated')).toBe(1));
  const recovered = runningDeployment(Date.now());
  recovered.probeHealth.members[0].state = 'running';
  recovered.probeHealth.members[0].observation!.restartCount = 3;
  act(() => fake.emit('DeploymentInfoUpdated', recovered, 'update'));
  await waitFor(() => expect(value('Restarts')).toHaveTextContent('3'));
  expect(reads).toEqual(['/api/v1/deployments/web']);
});

it('keeps the image name as text without readable platform inventory or a Docker image ID', () => {
  const resource = runningDeployment(Date.now());
  const { rerender } = renderCitadel(<DeploymentSummary resource={resource} />);
  expect(screen.queryByRole('link', { name: 'edge-01' })).toBeNull();
  expect(screen.getByText('nginx:stable').closest('a')).toBeNull();
  const platforms = [createPlatform({ id: 'host', name: 'edge-01' })];
  rerender(
    <PlatformInventoryContext value={{ platforms, platformsLive: true, isLoading: false }}>
      <DeploymentSummary resource={{ ...resource, dockerImageId: null, imageId: 'catalog-id' }} />
    </PlatformInventoryContext>,
  );
  expect(screen.getByRole('link', { name: 'edge-01' })).toBeVisible();
  expect(screen.getByText('nginx:stable').closest('a')).toBeNull();
});

it.each<[string, (deployment: DeploymentView) => void]>([
  [
    'a replacement container',
    (d) => {
      d.dockerContainerId = 'other';
    },
  ],
  [
    'a different platform',
    (d) => {
      d.platformId = 'other';
    },
  ],
  [
    'a stopped deployment',
    (d) => {
      d.status = DeploymentStatus.Stopped;
    },
  ],
  [
    'an offline platform',
    (d) => {
      d.platformStatus = PlatformStatus.Offline;
    },
  ],
  [
    'a paused container',
    (d) => {
      d.probeHealth.members[0].state = 'Paused';
    },
  ],
  [
    'an unavailable member',
    (d) => {
      d.probeHealth.members[0].available = false;
    },
  ],
  [
    'an expired snapshot',
    (d) => {
      d.probeHealth.evaluatedAt -= 181_000;
    },
  ],
  [
    'an old inspection',
    (d) => {
      d.probeHealth.members[0].observation!.observedAt -= 181_000;
    },
  ],
  [
    'no observation',
    (d) => {
      d.probeHealth.members[0].observation = null;
    },
  ],
])('hides live metrics for %s', (_, change) => {
  const resource = runningDeployment(Date.now());
  change(resource);
  renderCitadel(<DeploymentSummary resource={resource} />);
  expect(value('Uptime')).toHaveTextContent('-');
  expect(value('Restarts')).toHaveTextContent('-');
  expect(value('Container image')).toHaveTextContent('nginx:stable');
  expect(screen.queryByText('Created', { selector: 'dt' })).toBeNull();
});

it('never uses creation time as uptime and expires metrics even without new events', () => {
  vi.useFakeTimers();
  try {
    const resource = runningDeployment(Date.now());
    resource.probeHealth.members[0].observation!.startedAt = null;
    renderCitadel(<DeploymentSummary resource={resource} />);
    expect(value('Uptime')).toHaveTextContent('-');
    expect(value('Restarts')).toHaveTextContent('0');
    act(() => {
      vi.advanceTimersByTime(210_000);
    });
    expect(value('Restarts')).toHaveTextContent('-');
  } finally {
    vi.useRealTimers();
  }
});

it('does not present a pending tag as the current container image', () => {
  const resource = runningDeployment(Date.now());
  resource.imageName = null;
  resource.spec.image = { $type: 'External', imageTag: 'nginx:next', registryId: 'registry' };
  resource.hasPendingDesiredChanges = true;
  const { rerender } = renderCitadel(<DeploymentSummary resource={resource} />);
  expect(value('Container image')).toHaveTextContent('-');
  rerender(<DeploymentSummary resource={{ ...resource, dockerContainerId: null, status: DeploymentStatus.Created }} />);
  expect(value('Container image')).toHaveTextContent('nginx:next');
  expect(value('Target platform')).toHaveTextContent('edge-01');
});
