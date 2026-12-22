import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import {
  HealthAttention,
  HealthStatus,
  PlatformType,
  SchedulingMode,
  StackReleaseStatus,
  StackSource,
  SwarmServiceSynchronizationState,
  type StackView,
  type ManagedSwarmServiceView,
} from '@/api/generated/api.types';
import { useStackGroup } from '@/features/stacks/form/hooks/useStackGroup';
import { StackSummary } from '@/features/stacks/form/stack-summary';
import { SwarmServiceSummary } from '@/features/swarm-services/form/swarm-service-summary';
import { useSwarmServiceGroup } from '@/features/swarm-services/hooks/useSwarmServiceGroup';
import { createManagedSwarmService, createStack, createWorkloadHealth } from '@/test/factories/resources';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';

vi.mock('@/lib/use-profile-date-time', () => ({ useProfileDateTimeFormatter: () => String }));

function StackHeader() {
  const { stack } = useStackGroup('web');
  return stack && <StackSummary resource={stack} />;
}

function ServiceHeader() {
  const { service } = useSwarmServiceGroup('web');
  return service && <SwarmServiceSummary resource={service} />;
}

function renderHeader(resource: StackView | ManagedSwarmServiceView) {
  const fake = new FakeRealtimeConnection();
  const reads: string[] = [];
  server.use(
    http.get('*/api/v1/*', ({ request }) => {
      reads.push(new URL(request.url).pathname);
      return HttpResponse.json(resource);
    }),
  );
  renderCitadel('stackSource' in resource ? <StackHeader /> : <ServiceHeader />, {
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  return { fake, reads };
}

function value(label: string) {
  return screen.getByText(label, { selector: 'dt' }).nextElementSibling;
}

const member = {
  name: 'web-1',
  service: 'web',
  platformId: 'host',
  available: true,
  state: 'Running',
  status: HealthStatus.NoCheck,
};

it('updates Stack counts from same-version events and clears partial or stale observations', async () => {
  const stack = createStack({
    id: 'web',
    platformId: 'host',
    platformName: 'edge-01',
    version: '3',
    publishedPorts: { bindings: [{ service: 'web', hostPort: 8080, containerPort: '80/tcp' }], truncated: false },
    probeHealth: createWorkloadHealth({ expected: 2, members: [member] }),
  });
  const { fake, reads } = renderHeader(stack);
  expect(await screen.findByText('1/2 running')).toBeVisible();
  expect(value('Deployed on')).toHaveTextContent('edge-01');
  expect(value('Configuration source')).toHaveTextContent('Web Editor');
  expect(value('Release version')).toHaveTextContent('v3');
  await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(1));
  expect(value('Published ports')).toHaveTextContent('8080');
  const health = createWorkloadHealth({ expected: 2, members: [member, { ...member, name: 'web-2' }] });
  const updated = createStack({ id: 'web', platformId: 'host', platformName: 'edge-01', version: '3' });
  const update = (probeHealth: StackView['probeHealth']) =>
    act(() => fake.emit('StackInfoUpdated', { ...updated, probeHealth }, 'update'));
  update(health);
  expect(await screen.findByText('2/2 running')).toBeVisible();
  expect(value('Published ports')).toHaveTextContent('-');
  update({ ...health, membersTruncated: true });
  await waitFor(() => expect(value('Containers')).toHaveTextContent('-'));
  update({ ...health, expected: null });
  expect(await screen.findByText('2 running')).toBeVisible();
  update({ ...health, attention: [HealthAttention.ObservationStale] });
  await waitFor(() => expect(value('Containers')).toHaveTextContent('-'));
  update(createWorkloadHealth({ expected: 0 }));
  expect(await screen.findByText('0/0 running')).toBeVisible();
  expect(reads).toEqual(['/api/v1/stacks/web']);
});

it('labels Swarm Stack members as tasks and keeps Git draft metadata visible before apply', async () => {
  const stack = createStack({
    id: 'web',
    platformType: PlatformType.DockerSwarm,
    stackSource: StackSource.Git,
    catalogGit: { branch: 'main', isPinned: false, hasMatchingAppliedCommit: false },
    status: StackReleaseStatus.Created,
  });
  renderHeader(stack);
  expect(await screen.findByText('Git · main')).toBeVisible();
  expect(value('Release version')).toHaveTextContent('Draft');
  expect(value('Tasks')).toHaveTextContent('-');
});

it('uses Swarm runtime counts independently of saved replicas, including zero and missing services', async () => {
  const service = createManagedSwarmService({
    id: 'web',
    dockerServiceId: 'docker',
    synchronizationState: SwarmServiceSynchronizationState.DesiredChangesPending,
    spec: {
      image: { $type: 'External', imageTag: 'nginx:stable', registryId: 'registry' },
      schedulingMode: SchedulingMode.Replicated,
      replicas: 5,
    },
    hasPendingDesiredChanges: true,
    runningTaskCount: 0,
    desiredTaskCount: 0,
  });
  const { fake, reads } = renderHeader(service);
  expect(await screen.findByText('0/0 running')).toBeVisible();
  expect(value('Deployed on')).toHaveTextContent('Swarm');
  expect(value('Configured image')).toHaveTextContent('nginx:stable');
  expect(value('Scheduling mode')).toHaveTextContent('Replicated');
  await waitFor(() => expect(fake.listenerCount('SwarmServiceInfoUpdated')).toBe(1));
  const running = {
    ...service,
    runningTaskCount: 2,
    desiredTaskCount: 3,
    publishedPorts: { bindings: [{ hostPort: 5353, containerPort: '53/udp' }], truncated: false },
  };
  act(() => fake.emit('SwarmServiceInfoUpdated', running, 'update'));
  expect(await screen.findByText('2/3 running')).toBeVisible();
  expect(value('Published ports')).toHaveTextContent('5353/udp');
  act(() =>
    fake.emit(
      'SwarmServiceInfoUpdated',
      { ...running, synchronizationState: SwarmServiceSynchronizationState.RuntimeMissing },
      'update',
    ),
  );
  await waitFor(() => expect(value('Replicas')).toHaveTextContent('-'));
  expect(value('Published ports')).toHaveTextContent('-');
  expect(reads).toEqual(['/api/v1/swarmServices/web']);
});

it('shows global Swarm tasks only while connected', async () => {
  const service = createManagedSwarmService({
    id: 'web',
    dockerServiceId: 'docker',
    synchronizationState: SwarmServiceSynchronizationState.InSync,
    spec: { ...createManagedSwarmService().spec, schedulingMode: SchedulingMode.Global },
    runningTaskCount: 3,
    desiredTaskCount: 3,
  });
  const { fake } = renderHeader(service);
  expect(await screen.findByText('3/3 running')).toBeVisible();
  act(() => fake.reconnecting());
  await waitFor(() => expect(value('Tasks')).toHaveTextContent('-'));
  expect(value('Scheduling mode')).toHaveTextContent('Global');
});
