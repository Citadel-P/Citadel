import { useGitReposGroup } from '@/features/git-repos/hooks/useGitReposGroup';
import { useBuildsGroup } from '@/features/builds/hooks/useBuildsGroup';
import { useBackupPoliciesGroup } from '@/features/backup-policies/hooks/useBackupPoliciesGroup';
import { collectionGroup, collectionEventKey } from '@/lib/collection-scope';
import { act, screen, waitFor } from '@testing-library/react';
import type { AuthorizedProject } from '@/api/generated/api.types';
import { http, HttpResponse } from 'msw';
import { createQueryClient } from '@/query-client-wrapper';
import { notifyManager } from '@tanstack/react-query';
import { resources } from '@/api/generated/resources';
import { createManagedSwarmService } from '@/test/factories/resources';
import { useStacksGroup } from '@/features/stacks/hooks/useStacksGroup';
import { useSwarmServicesGroup } from '@/features/swarm-services/hooks/useSwarmServicesGroup';
import { useBuildPoolsGroup } from '@/features/build-pools/useBuildPoolsGroup';
import { useScriptsGroup } from '@/features/scripts/hooks/useScriptsGroup';
import { useRegistriesGroup } from '@/features/registries/useRegistriesGroup';
import { useCredentialsGroup } from '@/features/credentials/useCredentialsGroup';
import { useBackupRepositoriesGroup } from '@/features/backup-repositories/hooks/useBackupRepositoriesGroup';
import { useDeploymentsGroup } from '@/features/deployments/hooks/useDeploymentsGroup';
import { renderCitadel, renderCitadelRoutes } from '@/test/render-citadel';
import { server } from '@/test/server';
import { FakeWebSocket } from '@/test/fakes/websocket';
import { useVolumesGroup } from '@/features/docker-resources/volumes/hooks/useVolumesGroup';
import { useNetworksGroup } from '@/features/docker-resources/networks/hooks/useNetworksGroup';
import { useDeploymentGroup } from '@/features/deployments/form/hooks/useDeploymentGroup';
import { usePlatformGroup } from '@/features/platforms/forms/hooks/usePlatformGroup';
import { PlatformInventoryContext } from './app-context';
import { ResourcePlatformFilter } from '@/features/platforms/platform-filter';
import { usePlatformsGroup } from '@/features/platforms/hooks/usePlatformsGroup';

import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { useGitRepoGroup } from '@/features/git-repos/form/hooks/useGitRepoGroup';
import { useStackGroup } from '@/features/stacks/form/hooks/useStackGroup';
import { useRead } from '@/lib/hooks';
import { BuildFormComponents } from '@/features/builds/form';
import { BuildPoolFormComponents } from '@/features/build-pools/form';
import { useActivitiesGroup } from '@/features/activities/hooks/useActivitiesGroup';
import { Route, Routes, useSearchParams } from 'react-router';
import { ComponentProps, startTransition, useCallback, useState } from 'react';
import { Platforms } from '@/features/platforms/platforms';
import { useQueryReconciliation } from '@/hooks/useQueryReconciliation';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { GROUP_CAPACITY_ERROR, type RealtimeConnection } from '@/lib/realtime-connection';

afterEach(() => vi.useRealTimers());

function connect(socket: FakeWebSocket) {
  socket.send.mockImplementation((text: string) => {
    const request = JSON.parse(text);
    if (request.kind === 'invoke')
      queueMicrotask(() =>
        socket.message({
          protocolVersion: 1,
          kind: 'completion',
          invocationId: request.invocationId,
        }),
      );
  });
  act(() => socket.message({ protocolVersion: 1, kind: 'subscribed' }));
}
const deliver = (socket: FakeWebSocket, target: string, ...args: unknown[]) =>
  act(() => socket.message({ protocolVersion: 1, kind: 'event', target, arguments: args }));

it('updates an open Build activity tab and project status when a webhook queues a run', async () => {
  const project = { id: 'b1', name: 'Build', enabled: true, controlState: 'Idle', latestRun: null };
  const read = vi.fn(() => HttpResponse.json(project));
  const activities = vi.fn(() =>
    HttpResponse.json({ pagedResult: { items: [], totalCount: 0, page: 1, pageSize: 20 } }),
  );
  server.use(http.get('*/api/v1/buildProjects/b1', read), http.get('*/api/v1/activities', activities));
  function Probe() {
    const { item } = BuildFormComponents.EditForm!.useData('b1');
    const build = item as AuthorizedProject | undefined;
    const { pagedActivities } = useActivitiesGroup('b1', 'Build', 20);
    return (
      <>
        <output>{build?.latestRun?.status ?? 'Idle'}</output>
        {pagedActivities?.items.map((activity) => (
          <output key={activity.id}>{activity.eventType}</output>
        ))}
      </>
    );
  }
  const socket = new FakeWebSocket();
  const { queryClient } = renderCitadel(<Probe />, {
    groups: { realtimeTransport: 'WebSocketV1', webSocketFactory: () => socket.asWebSocket() },
  });
  expect(await screen.findByText('Idle')).toBeVisible();
  await waitFor(() => expect(activities).toHaveBeenCalledTimes(1));
  connect(socket);
  await waitFor(() => {
    const joins = socket.send.mock.calls
      .map(([text]) => JSON.parse(text))
      .filter((message) => message.kind === 'invoke');
    expect(joins).toEqual(
      expect.arrayContaining([
        expect.objectContaining({ arguments: ['build-project:b1'] }),
        expect.objectContaining({ arguments: ['activity:Build:b1'] }),
      ]),
    );
  });
  // Connecting reconciles activity history before streamed updates take over.
  await waitFor(() => {
    expect(activities).toHaveBeenCalledTimes(2);
    expect(queryClient.isFetching()).toBe(0);
  });
  const activity = {
    id: 'a1',
    resourceId: 'b1',
    resourceType: 'Build',
    eventType: 'BuildWebhookReceived',
    status: 'Success',
  };
  deliver(socket, 'ActivityEventReceived', activity);
  deliver(socket, 'ActivityEventReceived', activity);
  deliver(
    socket,
    'BuildProjectInfoUpdated',
    {
      ...project,
      controlState: 'Processing',
      currentRunId: 'run1',
      latestRun: { id: 'run1', buildProjectId: 'b1', status: 'Queued', trigger: 'Webhook' },
    },
    'update',
  );
  expect(await screen.findByText('Queued')).toBeVisible();
  expect(screen.getAllByText('BuildWebhookReceived')).toHaveLength(1);
  expect(read).toHaveBeenCalledTimes(1);
  expect(activities).toHaveBeenCalledTimes(2);
});

it('uses the unchanged Deployment hook to apply a named event without refetching', async () => {
  const read = vi.fn(() => HttpResponse.json({ id: 'd1', status: 'Applying' }));
  server.use(http.get('*/api/v1/deployments/d1', read));
  function Probe() {
    const { deployment } = useDeploymentGroup('d1');
    return <output>{deployment?.status}</output>;
  }
  const socket = new FakeWebSocket();
  const rendered = renderCitadel(<Probe />, {
    groups: { realtimeTransport: 'WebSocketV1', webSocketFactory: () => socket.asWebSocket() },
  });
  expect(await screen.findByText('Applying')).toBeVisible();
  connect(socket);
  await waitFor(() => expect(socket.send).toHaveBeenCalled());
  deliver(socket, 'DeploymentInfoUpdated', { id: 'other', status: 'Failed' }, 'update');
  expect(screen.getByText('Applying')).toBeVisible();
  deliver(socket, 'DeploymentInfoUpdated', { id: 'd1', status: 'Healthy' }, 'update');
  expect(await screen.findByText('Healthy')).toBeVisible();
  expect(read).toHaveBeenCalledTimes(1);
  rendered.unmount();
});

it('uses resource events to remove Volumes and Networks without refetching', async () => {
  const volumes = vi.fn(() =>
    HttpResponse.json({ volumes: [{ id: 'volume-one', name: 'volume-one' }], capabilities: {} }),
  );
  const networks = vi.fn(() => HttpResponse.json({ networks: [{ id: 'n1', name: 'network-one' }], capabilities: {} }));
  server.use(http.get('*/api/v1/volumes/p1', volumes), http.get('*/api/v1/networks/p1', networks));
  function Probe() {
    const { volumes } = useVolumesGroup('p1');
    const { networks } = useNetworksGroup('p1');
    return (
      <>
        <output>volumes: {volumes?.volumes.length}</output>
        <output>networks: {networks?.networks.length}</output>
      </>
    );
  }
  const socket = new FakeWebSocket();
  const rendered = renderCitadel(<Probe />, {
    groups: { realtimeTransport: 'WebSocketV1', webSocketFactory: () => socket.asWebSocket() },
  });
  expect(await screen.findByText('volumes: 1')).toBeVisible();
  expect(await screen.findByText('networks: 1')).toBeVisible();
  connect(socket);
  await waitFor(() => expect(socket.send).toHaveBeenCalled());
  deliver(socket, 'VolumesUpdated', { platformId: 'p1', scope: 'one', id: 'volume-one', volumes: [] });
  deliver(socket, 'NetworkEventReceived', null, 'destroy', 'n1');
  expect(await screen.findByText('volumes: 0')).toBeVisible();
  expect(await screen.findByText('networks: 0')).toBeVisible();
  expect(volumes).toHaveBeenCalledTimes(1);
  expect(networks).toHaveBeenCalledTimes(1);
  rendered.unmount();
});

function renderPlatformShell(fake: FakeRealtimeConnection, children: React.ReactNode, route = '/platforms') {
  function Shell() {
    const { platformsMessage, isConnected, retryJoin, error, isFetching } = usePlatformsGroup({ useTagFilter: false });
    const [page, setPage] = useState(false);
    return (
      <PlatformInventoryContext.Provider
        value={{
          platforms: platformsMessage,
          platformsLive: isConnected,
          retryPlatformsJoin: retryJoin,
          isLoading: false,
        }}>
        <div data-testid="inventory">
          {isFetching ? 'Loading' : error ? 'Failed' : 'Ready'} inventory{' '}
          {platformsMessage?.map((row) => row.name).join(', ')}
        </div>
        <button disabled={(!isConnected && !retryJoin) || !platformsMessage} onClick={() => setPage(!page)}>
          Toggle page
        </button>
        {page && children}
      </PlatformInventoryContext.Provider>
    );
  }
  return renderCitadel(<Shell />, {
    route,
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
}

function PlatformNames() {
  const { platformsMessage } = usePlatformsGroup();
  return <output>{platformsMessage?.map((row) => row.name).join(', ')}</output>;
}

function holdResponse() {
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { pending, release };
}

const listsWithRetryTests = [
  {
    route: '/git-repos',
    field: 'gitRepositories',
    key: 'listGitRepositories',
    event: 'GitRepositoryInfoUpdated',
    useRows: () => useGitReposGroup().gitRepos,
    cancel: false,
  },
  {
    route: '/backup-policies',
    field: 'policies',
    key: 'listBackupPolicies',
    event: 'BackupPolicyInfoUpdated',
    useRows: () => useBackupPoliciesGroup().policies,
    cancel: true,
  },
  {
    route: '/builds',
    field: 'projects',
    key: 'listBuildProjects',
    event: 'BuildProjectInfoUpdated',
    useRows: () => useBuildsGroup().projects,
    cancel: false,
  },
] as const;

const registryScope = collectionGroup('registries', [], undefined, true);

describe.each([
  ...listsWithRetryTests,
  {
    route: '/deployments',
    key: 'listDeployments',
    field: 'deployments',
    event: 'DeploymentInfoUpdated',
    useRows: () => useDeploymentsGroup().deployments,
  },
  {
    route: '/stacks',
    key: 'listStacks',
    field: 'stacks',
    event: 'StackCatalogUpdated',
    useRows: () => useStacksGroup().stacks,
  },
  {
    route: '/swarm-services',
    key: 'listManagedSwarmServices',
    field: 'swarmServices',
    event: 'ManagedSwarmServiceUpdated',
    useRows: () => useSwarmServicesGroup().services,
  },
  {
    route: '/build-pools',
    key: 'listBuildAgentPools',
    field: 'pools',
    event: 'BuildAgentPoolInfoUpdated',
    useRows: () => useBuildPoolsGroup().pools,
  },
  {
    route: '/scripts',
    key: 'listScripts',
    field: 'scripts',
    event: 'ScriptSummaryUpdated',
    useRows: () => useScriptsGroup().scripts,
  },
  {
    route: '/credentials',
    key: 'listCredentials',
    field: 'credentials',
    event: 'CredentialInfoUpdated',
    useRows: () => useCredentialsGroup([], true).credentials,
  },
  {
    route: '/backup-repositories',
    key: 'listBackupRepositories',
    field: 'repositories',
    event: 'BackupRepositoryInfoUpdated',
    useRows: () => useBackupRepositoriesGroup().repositories,
  },
  {
    route: '/registries',
    key: 'listRegistries',
    field: 'registries',
    event: collectionEventKey(registryScope, 'RegistryInfoUpdated'),
    useRows: () => useRegistriesGroup([], true).registries,
  },
] as const)('$route after leaving Platforms', ({ route, key, field, event, useRows }) => {
  it.each([
    { cached: false, settled: false },
    { cached: true, settled: false },
    { cached: false, settled: true },
    { cached: true, settled: true },
  ])('keeps live rows during the first read (cached: $cached, settled: $settled)', async ({ cached, settled }) => {
    const fake = new FakeRealtimeConnection();
    const first = holdResponse();
    const rows = [
      { id: 'a', name: 'Web' },
      { id: 'b', name: 'Worker' },
    ].map((row) => (key === 'listManagedSwarmServices' ? createManagedSwarmService(row) : row));
    const read = vi.fn(async () => {
      await first.pending;
      const snapshot = cached ? [] : [{ ...rows[0], name: 'Old' }, rows[1]];
      return HttpResponse.json({ [field]: snapshot, capabilities: {} });
    });
    server.use(
      http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [{ id: 'p1', name: 'Production' }] })),
      http.get('*' + resources[key].path, read),
    );
    function Names() {
      return (
        <output>
          {useRows()
            ?.map((row) => row.name)
            .join(', ')}
        </output>
      );
    }
    const queryClient = createQueryClient();
    const args =
      key === 'listStacks'
        ? { query: { catalog: true } }
        : key === 'listRegistries'
          ? { query: { includeDisabled: true } }
          : {};
    const queryKey = [key, args];
    if (cached) queryClient.setQueryData(queryKey, { data: { [field]: [rows[1]], capabilities: {} } });
    const { router } = renderCitadelRoutes(
      [
        { path: '/platforms', Component: PlatformNames },
        { path: route, Component: Names },
      ],
      {
        route: '/platforms',
        queryClient,
        groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
      },
    );
    expect(await screen.findByText('Production')).toBeVisible();
    await act(() => router.navigate(route));
    await waitFor(() => expect(read).toHaveBeenCalledOnce());
    expect(fake.listenerCount(event)).toBe(1);
    if (cached) expect(screen.getByText('Worker')).toBeVisible();
    // Exercise both an in-flight request and the gap between the cache write
    // and React Query notifying the page.
    await act(async () => {
      if (!settled) startTransition(() => fake.emit(event, rows[0], 'update'));
      first.release();
      await queryClient.getQueryCache().find({ queryKey })?.promise;
      if (settled) {
        expect(queryClient.getQueryState(queryKey)?.fetchStatus).toBe('idle');
        fake.emit(event, rows[0], 'update');
      }
      await new Promise<void>((resolve) => notifyManager.schedule(resolve));
    });
    expect(screen.getByText(cached ? 'Web' : 'Web, Worker')).toBeVisible();
    act(() => fake.emit(event, { ...rows[0], name: 'API' }, 'update'));
    expect(screen.getByText(cached ? 'API' : 'API, Worker')).toBeVisible();
    expect(read).toHaveBeenCalledOnce();
    if (cached) {
      await act(() => queryClient.refetchQueries({ queryKey }));
      await waitFor(() => expect(screen.getByRole('status')).toBeEmptyDOMElement());
    }
  });
});

it('retains a pending live update when only permissions change during a list read', async () => {
  const fake = new FakeRealtimeConnection();
  const first = holdResponse();
  const deployments = [{ id: 'a', name: 'Cached' }];
  const queryClient = createQueryClient();
  const key = ['listDeployments', {}];
  queryClient.setQueryData(key, { data: { deployments, capabilities: { canWrite: true } } });
  server.use(
    http.get('*/api/v1/deployments', async () => {
      await first.pending;
      return HttpResponse.json({ deployments: [], capabilities: { canWrite: false } });
    }),
  );
  function Page() {
    const { capabilities, deployments, isFetching } = useDeploymentsGroup();
    return (
      <output>
        {isFetching ? 'Reading' : 'Ready'} {capabilities?.canWrite ? 'editable' : 'read only'} {deployments?.[0]?.name}
      </output>
    );
  }
  renderCitadel(<Page />, {
    queryClient,
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  await waitFor(() => expect(fake.listenerCount('DeploymentInfoUpdated')).toBe(1));
  act(() => fake.emit('DeploymentInfoUpdated', { id: 'a', name: 'Live' }, 'update'));
  expect(screen.getByText('Reading editable Live')).toBeVisible();
  act(() => {
    queryClient.setQueryData(key, { data: { deployments, capabilities: { canWrite: false } } });
  });
  expect(await screen.findByText('Reading read only Live')).toBeVisible();
  first.release();
  expect(await screen.findByText('Ready read only Live')).toBeVisible();
});

it('keeps the scoped registry snapshot when the initial HTTP response arrives late', async () => {
  const fake = new FakeRealtimeConnection();
  const first = holdResponse();
  server.use(
    http.get('*/api/v1/registries', async () => {
      await first.pending;
      return HttpResponse.json({ registries: [{ id: 'old', name: 'Old' }], capabilities: {} });
    }),
  );
  function Registries() {
    const { registries, isLoading } = useRegistriesGroup([], true);
    return <output>{isLoading ? 'Loading' : registries?.map((row) => row.name).join(', ')}</output>;
  }
  renderCitadel(<Registries />, {
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', registryScope));
  act(() => {
    fake.emit(collectionEventKey(registryScope, 'CollectionSnapshotStarted'));
    fake.emit(collectionEventKey(registryScope, 'RegistryInfoUpdated'), { id: 'new', name: 'Current' }, 'update');
  });
  first.release();
  expect(await screen.findByText('Current')).toBeVisible();
});

it.each(listsWithRetryTests)(
  'only carries creates from the successful $route request into its baseline',
  async ({ field, key, event, useRows, cancel }) => {
    const fake = new FakeRealtimeConnection();
    const first = holdResponse();
    const retry = holdResponse();
    const read = vi.fn(async () => {
      if (read.mock.calls.length === 1) {
        await first.pending;
        return HttpResponse.json({}, { status: 503 });
      }
      await retry.pending;
      return HttpResponse.json({ [field]: [], capabilities: {} });
    });
    server.use(http.get('*' + resources[key].path, read));
    function Probe() {
      return (
        <output>
          {useRows()
            ?.map((row) => row.name)
            .join(', ')}
        </output>
      );
    }
    const { queryClient } = renderCitadel(<Probe />, {
      groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
    });
    const queryKey = [key, {}];
    await waitFor(() => expect(read).toHaveBeenCalledOnce());
    await waitFor(() => expect(fake.listenerCount(event)).toBe(1));
    act(() => fake.emit(event, { id: 'a', name: 'Stale' }, 'create'));
    expect(screen.getByText('Stale')).toBeVisible();
    if (cancel) await act(() => queryClient.cancelQueries({ queryKey }));
    first.release();
    if (!cancel) await waitFor(() => expect(queryClient.getQueryState(queryKey)?.status).toBe('error'));
    await waitFor(() => expect(screen.queryByText('Stale')).not.toBeInTheDocument());
    const refresh = queryClient.refetchQueries({ queryKey });
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    if (key === 'listBuildProjects') act(() => fake.emit(event, { id: 'b', name: 'Fresh' }, 'create'));
    retry.release();
    await act(() => refresh);
    await waitFor(() =>
      expect(screen.getByRole('status').textContent).toBe(key === 'listBuildProjects' ? 'Fresh' : ''),
    );
  },
);

it('preserves a newer statistics sample while accepting refreshed platform metadata and later HTTP stats', async () => {
  const fake = new FakeRealtimeConnection();
  const refreshGate = holdResponse();
  const read = vi.fn(async () => {
    const n = read.mock.calls.length;
    if (n === 2) await refreshGate.pending;
    const stat = n === 4 ? { created: 300, cpuUsage: 41 } : { created: 100, cpuUsage: 3 };
    return HttpResponse.json({
      platforms: [{ id: 'p', name: n <= 2 ? 'Original' : 'Renamed', stats: [stat], memTotal: n === 4 ? 4096 : 1024 }],
      capabilities: {},
    });
  });
  server.use(http.get('*/api/v1/platforms', read));
  function Probe() {
    const { platformsMessage } = usePlatformsGroup({ useTagFilter: false });
    const p = platformsMessage?.[0];
    return (
      <output>
        {p?.name} {p?.stats?.[0].cpuUsage} {p?.memTotal}
      </output>
    );
  }
  const { queryClient } = renderCitadel(<Probe />, {
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  expect(await screen.findByText('Original 3 1024')).toBeVisible();
  const refresh = queryClient.refetchQueries({ queryKey: ['listPlatforms'] });
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  act(() =>
    fake.emit('PlatformStatsUpdated', { platformId: 'p', stat: { created: 200, cpuUsage: 73 }, memTotal: 2048 }),
  );
  expect(screen.getByText('Original 73 2048')).toBeVisible();
  refreshGate.release();
  await act(() => refresh);
  expect(screen.getByText('Original 73 2048')).toBeVisible();
  await act(() => queryClient.refetchQueries({ queryKey: ['listPlatforms'] }));
  expect(await screen.findByText('Renamed 73 2048')).toBeVisible();
  await act(() => queryClient.refetchQueries({ queryKey: ['listPlatforms'] }));
  expect(await screen.findByText('Renamed 41 4096')).toBeVisible();
});

it('keeps the picker usable and refreshes an empty HTTP inventory on disconnect', async () => {
  const fake = new FakeRealtimeConnection();
  const fallback = holdResponse();
  const read = vi.fn(async () => {
    const initial = read.mock.calls.length === 1;
    if (!initial) await fallback.pending;
    return HttpResponse.json({ platforms: initial ? [] : [{ id: 'p', name: 'Refreshed' }], capabilities: {} });
  });
  server.use(http.get('*/api/v1/platforms', read));
  const { user } = renderPlatformShell(fake, <ResourcePlatformFilter />);
  const toggle = screen.getByRole('button', { name: 'Toggle page' });
  await waitFor(() => expect(toggle).toBeEnabled());
  await user.click(toggle);
  act(() => fake.emit('PlatformUpdated', { id: 'p', name: 'Live' }));
  const filter = screen.getByRole('button', { name: 'Platform filter' });
  expect(filter).toBeEnabled();
  act(() => fake.reconnecting());
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  expect(filter).toBeEnabled();
  await user.click(filter);
  expect(await screen.findByText('Live')).toBeVisible();
  fallback.release();
  expect(await screen.findByText('Refreshed')).toBeVisible();
  expect(read).toHaveBeenCalledTimes(2);
});

it('keeps platform updates and deletions that precede the initial HTTP response', async () => {
  const fake = new FakeRealtimeConnection();
  const { pending, release } = holdResponse();
  const read = vi.fn(async () => {
    await pending;
    return HttpResponse.json({
      platforms: [
        { id: 'p1', name: 'Old' },
        { id: 'p2', name: 'Deleted' },
        { id: 'p3', name: 'Unchanged' },
      ],
      capabilities: {},
    });
  });
  server.use(http.get('*/api/v1/platforms', read));
  const { user } = renderPlatformShell(fake, <PlatformNames />);
  await waitFor(() => expect(read).toHaveBeenCalledOnce());
  await waitFor(() => expect(fake.listenerCount('PlatformStatsUpdated')).toBe(1));
  act(() => {
    fake.emit('PlatformUpdated', { id: 'p1', name: 'Renamed' });
    fake.emit('PlatformsDeleted', 'p2');
    fake.emit('PlatformUpdated', { id: 'p4', name: 'Created' });
  });
  release();
  const toggle = screen.getByRole('button', { name: 'Toggle page' });
  await waitFor(() => expect(toggle).toBeEnabled());
  await user.click(toggle);
  expect(await screen.findByText('Renamed, Unchanged, Created')).toBeVisible();
  expect(read).toHaveBeenCalledOnce();
});

it('discards updates from a failed initial read when the inventory is retried offline', async () => {
  const fake = new FakeRealtimeConnection();
  const { pending, release } = holdResponse();
  server.use(
    http.get(
      '*/api/v1/platforms',
      async () => {
        await pending;
        return HttpResponse.json({}, { status: 503 });
      },
      { once: true },
    ),
    http.get('*/api/v1/platforms', () =>
      HttpResponse.json({ platforms: [{ id: 'p1', name: 'Fresh' }], capabilities: {} }),
    ),
  );
  const { queryClient } = renderPlatformShell(fake, <PlatformNames />);
  await waitFor(() => expect(fake.listenerCount('PlatformStatsUpdated')).toBe(1));
  act(() => fake.emit('PlatformUpdated', { id: 'p1', name: 'Old' }));
  release();
  const inventory = screen.getByTestId('inventory');
  await waitFor(() => expect(inventory).toHaveTextContent('Failed inventory Old'));
  act(() => fake.reconnecting());
  await act(() => queryClient.refetchQueries({ queryKey: ['listPlatforms'] }));
  await waitFor(() => expect(inventory).toHaveTextContent('Ready inventory Fresh'));
});

it('keeps only updates overlapping a shared platform refresh and accepts the next fresh read', async () => {
  const fake = new FakeRealtimeConnection();
  const { pending, release } = holdResponse();
  const read = vi.fn(async () => {
    const count = read.mock.calls.length;
    if (count === 2) await pending;
    return HttpResponse.json({
      platforms: [
        { id: 'p1', name: 'First ' + count },
        { id: 'p2', name: 'Second ' + count },
      ],
      capabilities: {},
    });
  });
  server.use(http.get('*/api/v1/platforms', read));
  const { queryClient, user } = renderPlatformShell(fake, <PlatformNames />);
  const toggle = screen.getByRole('button', { name: 'Toggle page' });
  await waitFor(() => expect(toggle).toBeEnabled());
  act(() => fake.emit('PlatformUpdated', { id: 'p2', name: 'Before' }));
  const refresh = queryClient.refetchQueries({ queryKey: ['listPlatforms'] });
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  act(() => fake.emit('PlatformUpdated', { id: 'p1', name: 'During' }));
  release();
  await act(() => refresh);
  await waitFor(() => expect(screen.getByTestId('inventory')).toHaveTextContent('Ready inventory During, Second 2'));
  await user.click(toggle);
  expect(screen.getByText('During, Second 2')).toBeVisible();
  expect(read).toHaveBeenCalledTimes(2);
  await act(() => queryClient.refetchQueries({ queryKey: ['listPlatforms'] }));
  expect(await screen.findByText('First 3, Second 3')).toBeVisible();
});

it('restarts a failed shell subscription on navigation without a second live listener', async () => {
  const fake = new FakeRealtimeConnection();
  fake.invoke.mockRejectedValueOnce(new Error('busy')).mockRejectedValueOnce(new Error('still busy'));
  vi.spyOn(console, 'error').mockImplementation(() => {});
  server.use(http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [], capabilities: {} })));
  const { user, unmount } = renderPlatformShell(fake, <PlatformNames />);
  const toggle = screen.getByRole('button', { name: 'Toggle page' });
  await waitFor(() => expect(toggle).toBeEnabled());
  expect(fake.listenerCount('PlatformStatsUpdated')).toBe(0);
  await user.click(toggle);
  await waitFor(() => expect(fake.listenerCount('PlatformStatsUpdated')).toBe(1));
  act(() => fake.emit('PlatformUpdated', { id: 'p1', name: 'Rejoined' }));
  expect(await screen.findByText('Rejoined')).toBeVisible();
  expect(fake.invoke.mock.calls.filter(([method]) => method === 'JoinGroup')).toHaveLength(3);
  await user.click(toggle);
  expect(fake.listenerCount('PlatformStatsUpdated')).toBe(1);
  unmount();
  expect(fake.listenerCount('PlatformStatsUpdated')).toBe(0);
});

it('recovers the shell subscription after a transient join failure', async () => {
  const fake = new FakeRealtimeConnection();
  fake.invoke.mockRejectedValueOnce(new Error('temporary join failure'));
  vi.spyOn(console, 'error').mockImplementation(() => {});
  server.use(http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [], capabilities: {} })));
  const { user, unmount } = renderPlatformShell(fake, <PlatformNames />);
  const toggle = screen.getByRole('button', { name: 'Toggle page' });
  await waitFor(() => expect(toggle).toBeEnabled());
  await user.click(toggle);
  act(() => fake.emit('PlatformUpdated', { id: 'p1', name: 'Recovered' }));
  expect(screen.getByText('Recovered')).toBeVisible();
  expect(fake.invoke.mock.calls.filter(([method]) => method === 'JoinGroup')).toHaveLength(2);
  expect(fake.listenerCount('PlatformStatsUpdated')).toBe(1);
  unmount();
  expect(fake.listenerCount('PlatformStatsUpdated')).toBe(0);
});

it('skips unrelated shell statistics on a tagged Platforms page', async () => {
  const fake = new FakeRealtimeConnection();
  server.use(
    http.get('*/api/v1/tags/_filter', () => HttpResponse.json({ prod: 'prod' })),
    http.get('*/api/v1/platforms', ({ request }) =>
      HttpResponse.json({
        platforms: [
          new URL(request.url).searchParams.has('tags') ? { id: 'p2', name: 'Tagged' } : { id: 'p1', name: 'Outside' },
        ],
        capabilities: {},
      }),
    ),
  );
  const rendered = vi.fn();
  function Page() {
    const { platformsMessage } = usePlatformsGroup();
    rendered();
    return <output>{platformsMessage?.[0]?.name}</output>;
  }
  const { user } = renderPlatformShell(fake, <Page />, '/platforms?tags=prod');
  const toggle = screen.getByRole('button', { name: 'Toggle page' });
  await waitFor(() => expect(toggle).toBeEnabled());
  await user.click(toggle);
  expect(await screen.findByText('Tagged')).toBeVisible();
  rendered.mockClear();
  act(() => fake.emit('PlatformStatsUpdated', { platformId: 'p1', stat: { created: 1, cpuUsage: 5 } }));
  expect(rendered).not.toHaveBeenCalled();
});

it('shares the live shell inventory with an unfiltered page and its platform picker', async () => {
  const fake = new FakeRealtimeConnection();
  const read = vi.fn(() =>
    HttpResponse.json({ platforms: [{ id: 'p1', name: 'Original' }], capabilities: { canWrite: true } }),
  );
  server.use(
    http.get('*/api/v1/platforms', read),
    http.get('*/api/v1/tags/_filter', () => HttpResponse.json({ prod: 'prod' })),
  );
  function Page() {
    const [, setSearchParams] = useSearchParams();
    const { platformsMessage, capabilities } = usePlatformsGroup();
    return (
      <>
        <output>
          {platformsMessage?.[0]?.name} {capabilities?.canWrite ? 'editable' : ''}
        </output>
        <ResourcePlatformFilter />
        <button onClick={() => setSearchParams({ tags: 'prod' })}>Tagged</button>
        <button onClick={() => setSearchParams({})}>All</button>
      </>
    );
  }
  const { user, unmount } = renderPlatformShell(fake, <Page />, '/platforms?platformId=p1');
  const toggle = screen.getByRole('button', { name: 'Toggle page' });
  await waitFor(() => expect(toggle).toBeEnabled());
  act(() => fake.emit('PlatformUpdated', { id: 'p1', name: 'Current' }));
  await user.click(toggle);
  expect(screen.getByText('Current editable')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Clear Current platform filter' })).toBeVisible();
  expect(fake.listenerCount('PlatformStatsUpdated')).toBe(1);
  expect(read).toHaveBeenCalledTimes(1);
  act(() => fake.emit('PlatformUpdated', { id: 'p1', name: 'Updated' }));
  expect(screen.getByText('Updated editable')).toBeVisible();
  const scope = collectionGroup('platforms', ['prod']);
  await user.click(screen.getByText('Tagged'));
  await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', scope));
  act(() => {
    fake.emit(collectionEventKey(scope, 'CollectionSnapshotStarted'));
    fake.emit(collectionEventKey(scope, 'PlatformUpdated'), { id: 'p2', name: 'Scoped' });
    fake.emit('PlatformUpdated', { id: 'p1', name: 'Unfiltered' });
  });
  expect(await screen.findByText('Scoped editable')).toBeVisible();
  await user.click(screen.getByText('All'));
  expect(await screen.findByText('Unfiltered editable')).toBeVisible();
  expect(read).toHaveBeenCalledTimes(2);
  act(() => fake.reconnecting());
  expect(screen.getByText('Unfiltered editable')).toBeVisible();
  act(() => fake.reconnected());
  await waitFor(() => expect(fake.listenerCount('PlatformStatsUpdated')).toBe(1));
  await waitFor(() => expect(toggle).toBeEnabled());
  await waitFor(() => expect(screen.getByText('Original editable')).toBeVisible());
  expect(read).toHaveBeenCalledTimes(3);
  await user.click(toggle);
  expect(fake.listenerCount('PlatformStatsUpdated')).toBe(1);
  unmount();
  expect(fake.listenerCount('PlatformStatsUpdated')).toBe(0);
});

it('recovers the shared Platforms list after capacity rejection while another group stays live', async () => {
  const fake = new FakeRealtimeConnection();
  let oversized = false;
  fake.invoke.mockImplementation(async (method, name) => {
    if (method === 'JoinGroup' && name === 'platforms' && oversized) throw new Error(GROUP_CAPACITY_ERROR);
  });
  server.use(http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [], capabilities: {} })));
  function PlatformOwner({ page = false }: { page?: boolean }) {
    const { platformsMessage } = usePlatformsGroup({ useTagFilter: false });
    return (
      <>
        <output>
          {page ? 'page' : 'global'}: {platformsMessage?.[0]?.name}
        </output>
        {page && <Platforms items={[]} actions={{}} isLoading={false} />}
      </>
    );
  }
  function App() {
    const [page, setPage] = useState(true);
    const [other, setOther] = useState('waiting');
    useRealtimeGroup({
      groupName: 'alert-events',
      setupEventListeners: useCallback((conn: RealtimeConnection) => conn.on('OtherUpdate', setOther), []),
      removeEventListeners: useCallback((conn: RealtimeConnection) => conn.off('OtherUpdate', setOther), []),
    });
    return (
      <>
        <PlatformOwner />
        {page && <PlatformOwner page />}
        <button onClick={() => setPage(!page)}>toggle page</button>
        <output>{other}</output>
      </>
    );
  }
  const { user, rerender } = renderCitadel(<App />, {
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  const wireCount = (method: string, name: string) =>
    fake.invoke.mock.calls.filter(([m, n]) => m === method && n === name).length;
  await waitFor(() => expect(wireCount('JoinGroup', 'platforms')).toBe(1));
  oversized = true;
  act(() => fake.emit('RealtimeGroupCapacity', 'platforms'));
  expect(await screen.findByRole('button', { name: 'Retry live updates' })).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'toggle page' }));
  expect(wireCount('LeaveGroup', 'platforms')).toBe(0);
  await user.click(screen.getByRole('button', { name: 'toggle page' }));
  await waitFor(() => expect(wireCount('JoinGroup', 'platforms')).toBe(2));
  act(() => fake.emit('OtherUpdate', 'still live'));
  expect(screen.getByText('still live')).toBeVisible();
  oversized = false;
  await user.click(screen.getByRole('button', { name: 'Retry live updates' }));
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Retry live updates' })).toBeNull());
  act(() => fake.emit('PlatformsUpdated', [{ id: 'p1', name: 'Recovered' }]));
  expect(screen.getByText('global: Recovered')).toBeVisible();
  expect(screen.getByText('page: Recovered')).toBeVisible();
  expect(wireCount('JoinGroup', 'platforms')).toBe(3);
  expect(wireCount('JoinGroup', 'alert-events')).toBe(1);
  expect(wireCount('LeaveGroup', 'alert-events')).toBe(0);
  await user.click(screen.getByRole('button', { name: 'toggle page' }));
  expect(wireCount('LeaveGroup', 'platforms')).toBe(0);
  rerender(<></>);
  expect(wireCount('LeaveGroup', 'platforms')).toBe(1);
});
it('delivers Platform statistics through the existing PlatformStatsUpdated handler', async () => {
  const read = vi.fn(() =>
    HttpResponse.json({
      platforms: [{ id: 'p1', type: 'Docker', stats: [{ cpuUsage: 10 }], platformDescriptor: {} }],
      capabilities: {},
    }),
  );
  server.use(http.get('*/api/v1/platforms', read));
  function Probe() {
    const { platformsMessage } = usePlatformsGroup({ useTagFilter: false });
    return <output>cpu: {platformsMessage?.[0].stats?.[0].cpuUsage}</output>;
  }
  const socket = new FakeWebSocket();
  const rendered = renderCitadel(<Probe />, {
    groups: { realtimeTransport: 'WebSocketV1', webSocketFactory: () => socket.asWebSocket() },
  });
  expect(await screen.findByText('cpu: 10')).toBeVisible();
  connect(socket);
  await waitFor(() => expect(socket.send).toHaveBeenCalled());
  deliver(socket, 'PlatformStatsUpdated', {
    platformId: 'p1',
    stat: { cpuUsage: 35 },
    memTotal: 1024,
    networkCount: 1,
    volumeCount: 2,
    imageCount: 3,
  });
  expect(await screen.findByText('cpu: 35')).toBeVisible();
  deliver(socket, 'PlatformStatsUpdated', {
    platformId: 'p1',
    ioOnly: true,
    ioNodeId: 'worker',
    stat: { created: 100, cpuUsage: null, containerIo: [{ containerId: 'task', rxBytes: 10, txBytes: 20 }] },
  });
  expect(screen.getByText('cpu: 35')).toBeVisible();
  expect(read).toHaveBeenCalledTimes(1);
  rendered.unmount();
});

it.each([
  {
    path: 'deployments',
    group: 'deployment',
    event: 'DeploymentInfoUpdated',
    useResource: (id: string) => useDeploymentGroup(id).deployment,
  },
  {
    path: 'gitRepositories',
    group: 'git-repo',
    event: 'GitRepositoryInfoUpdated',
    useResource: (id: string) => useGitRepoGroup(id).gitRepo,
  },
  {
    path: 'buildProjects',
    group: 'build-project',
    event: 'BuildProjectInfoUpdated',
    useResource: (id: string) => BuildFormComponents.EditForm!.useData(id).item,
  },
  {
    path: 'buildAgentPools',
    group: 'build-agent-pool',
    event: 'BuildAgentPoolInfoUpdated',
    useResource: (id: string) => BuildPoolFormComponents.EditForm!.useData(id).item,
  },
  {
    path: 'stacks',
    group: 'stack',
    event: 'StackInfoUpdated',
    useResource: (id: string) => useStackGroup(id).stack,
  },
])(
  'refreshes $group details from the rejoined group without another GET',
  async ({ path, group, event, useResource }) => {
    const read = vi.fn(() => HttpResponse.json({ id: 'r1', name: 'Resource', status: 'Healthy' }));
    const listRead = vi.fn(() => HttpResponse.json({ deployments: [] }));
    server.use(http.get(`*/api/v1/${path}/r1`, read), http.get('*/api/v1/deployments', listRead));
    const fake = new FakeRealtimeConnection();
    let snapshot = { id: 'r1', name: 'Resource', status: 'Healthy' };
    fake.invoke.mockImplementation(async (method, name) => {
      if (method === 'JoinGroup' && name === `${group}:r1`) fake.emit(event, snapshot, 'update');
    });
    function Probe() {
      const resource = useResource('r1');
      useRead('listDeployments');
      return <output>{resource?.name}</output>;
    }
    renderCitadel(<Probe />, {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    });
    expect(await screen.findByText('Resource')).toBeVisible();
    await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', `${group}:r1`));
    snapshot = { ...snapshot, name: 'Updated resource' };
    act(() => {
      fake.reconnecting();
      fake.reconnected();
    });
    expect(await screen.findByText('Updated resource')).toBeVisible();
    await waitFor(() => expect(listRead).toHaveBeenCalledTimes(2));
    expect(read).toHaveBeenCalledOnce();
  },
);

it('refreshes Edge details on connection changes and reconnect without polling on health snapshots', async () => {
  vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
  let connectionStatus = 'Connected';
  const read = vi.fn(() => HttpResponse.json({ connectionStatus }));
  const pool = {
    id: 'r1',
    name: 'Builder',
    connectionStatus,
    providerSpec: { $type: 'SelfManagedVm', connectionMode: 'EdgeAgent', architecture: 'Amd64' },
  };
  server.use(
    http.get('*/api/v1/buildAgentPools/r1', () => HttpResponse.json(pool)),
    http.get('*/api/v1/buildAgentPools/r1/edge/status', read),
  );
  const fake = new FakeRealtimeConnection();
  function Probe() {
    const { item } = BuildPoolFormComponents.EditForm!.useData('r1');
    const Content = BuildPoolFormComponents.EditForm!.Tabs[0].Content;
    return item && Content ? <Content resource={item as ComponentProps<typeof Content>['resource']} /> : null;
  }
  const rendered = renderCitadel(
    <Routes>
      <Route path="/build-pools/edit/:id" element={<Probe />} />
    </Routes>,
    {
      route: '/build-pools/edit/r1',
      groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
    },
  );
  expect(await screen.findByText('Connected')).toBeVisible();
  await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', 'build-agent-pool:r1'));
  await act(() => vi.advanceTimersByTimeAsync(90_000));
  expect(read).toHaveBeenCalledOnce();
  act(() => fake.emit('BuildAgentPoolInfoUpdated', { ...pool, lastValidationStatus: 'Ready' }, 'update'));
  await act(() => vi.advanceTimersByTimeAsync(10_000));
  expect(read).toHaveBeenCalledOnce();
  connectionStatus = 'Offline';
  act(() => fake.emit('BuildAgentPoolInfoUpdated', { ...pool, connectionStatus }, 'update'));
  expect(await screen.findByText('Offline')).toBeVisible();
  expect(read).toHaveBeenCalledTimes(2);
  connectionStatus = 'Connected';
  fake.invoke.mockImplementation(async (method, name) => {
    if (method === 'JoinGroup' && name === 'build-agent-pool:r1') {
      fake.emit('BuildAgentPoolInfoUpdated', { ...pool, connectionStatus }, 'update');
    }
  });
  act(() => {
    fake.reconnecting();
    fake.reconnected();
  });
  expect(await screen.findByText('Connected')).toBeVisible();
  expect(read).toHaveBeenCalledTimes(3);
  rendered.unmount();
});

it.each(['list', 'detail'] as const)(
  'merges platform statistics without losing newer counters or storage totals in the %s hook',
  async (view) => {
    const platform = {
      id: 'p1',
      type: 'Docker',
      memTotal: 1024,
      stats: [{ created: 100, cpuUsage: 10, containerIo: [{ containerId: 'host', rxBytes: 100, txBytes: 100 }] }],
      platformDescriptor: { $type: 'Docker', imageUsedBytes: 1, volumeUsedBytes: 2 },
    };
    server.use(
      http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [platform], capabilities: {} })),
      http.get('*/api/v1/platforms/p1', () => HttpResponse.json(platform)),
    );
    const Output = ({ value }: { value: typeof platform | undefined }) => (
      <output>
        cpu: {value?.stats?.[0]?.cpuUsage}, memory: {value?.memTotal}, storage:{' '}
        {value?.platformDescriptor.imageUsedBytes}/{value?.platformDescriptor.volumeUsedBytes}
      </output>
    );
    function ListProbe() {
      const { platformsMessage } = usePlatformsGroup({ useTagFilter: false });
      return <Output value={platformsMessage?.[0] as typeof platform | undefined} />;
    }
    function DetailProbe() {
      const { platform: current } = usePlatformGroup('p1');
      return <Output value={current as typeof platform | undefined} />;
    }
    const socket = new FakeWebSocket();
    const rendered = renderCitadel(view === 'list' ? <ListProbe /> : <DetailProbe />, {
      groups: { realtimeTransport: 'WebSocketV1', webSocketFactory: () => socket.asWebSocket() },
    });
    expect(await screen.findByText('cpu: 10, memory: 1024, storage: 1/2')).toBeVisible();
    connect(socket);
    await waitFor(() => expect(socket.send).toHaveBeenCalled());
    deliver(socket, 'PlatformStatsUpdated', {
      platformId: 'p1',
      stat: { created: 90, cpuUsage: 99, containerIo: [{ containerId: 'host', rxBytes: 90, txBytes: 90 }] },
      memTotal: 999,
      networkCount: 1,
      volumeCount: 2,
      imageCount: 3,
    });
    expect(screen.getByText('cpu: 10, memory: 1024, storage: 1/2')).toBeVisible();
    deliver(socket, 'PlatformStatsUpdated', {
      platformId: 'p1',
      stat: { created: 105, cpuUsage: 12 },
      memTotal: 1024,
      networkCount: 1,
      volumeCount: 2,
      imageCount: 3,
    });
    expect(screen.getByText('cpu: 12, memory: 1024, storage: 1/2')).toBeVisible();
    deliver(socket, 'PlatformStatsUpdated', {
      platformId: 'p1',
      stat: { created: 110, cpuUsage: 15 },
      memTotal: 2048,
      imageUsedBytes: 300,
      volumeUsedBytes: 400,
    });
    expect(screen.getByText('cpu: 15, memory: 2048, storage: 300/400')).toBeVisible();
    deliver(socket, 'PlatformStatsUpdated', {
      platformId: 'p1',
      stat: { created: 120, cpuUsage: 80 },
      ioOnly: true,
      ioNodeId: 'node-1',
    });
    expect(screen.getByText('cpu: 15, memory: 2048, storage: 300/400')).toBeVisible();
    rendered.unmount();
  },
);

it.each([false, true])(
  'repairs a capacity-limited platform filter (first recovery fails: %s)',
  async (failRecovery) => {
    const fake = new FakeRealtimeConnection();
    const scope = collectionGroup('platforms', ['prod']);
    let name = 'Initial';
    let failed = false;
    const read = vi.fn(() => {
      if (failRecovery && !failed && read.mock.calls.length === 3) {
        failed = true;
        return new HttpResponse(null, { status: 500 });
      }
      return HttpResponse.json({ platforms: [{ id: 'p', name }], capabilities: {} });
    });
    server.use(
      http.get('*/api/v1/platforms', read),
      http.get('*/api/v1/tags/_filter', () => HttpResponse.json({ prod: 'prod' })),
    );
    function Page() {
      const { platformsMessage, groupName, refetch, error } = usePlatformsGroup();
      return (
        <>
          {error && <span>Read failed</span>}
          <output>{platformsMessage?.[0]?.name}</output>
          <button onClick={() => void refetch()}>Read list</button>
          <Platforms items={[]} actions={{}} isLoading={false} groupName={groupName} />
        </>
      );
    }
    const { user } = renderCitadel(<Page />, {
      route: '/?tags=prod',
      groups: { connectionFactory: () => fake, startConnection: (c) => c.start() },
    });
    expect(await screen.findByText('Initial')).toBeVisible();
    await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', scope));
    act(() => {
      fake.emit(collectionEventKey(scope, 'CollectionSnapshotStarted'));
      fake.emit(collectionEventKey(scope, 'PlatformUpdated'), { id: 'p', name: 'Live' });
    });
    name = 'Fallback';
    await user.click(screen.getByText('Read list'));
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    expect(screen.getByText('Live')).toBeVisible();
    act(() => fake.emit('RealtimeGroupCapacity', scope));
    if (failRecovery) {
      expect(await screen.findByText('Read failed')).toBeVisible();
      expect(screen.getByText('Live')).toBeVisible();
      await user.click(screen.getByText('Read list'));
    }
    expect(await screen.findByText('Fallback')).toBeVisible();
    expect(read).toHaveBeenCalledTimes(failRecovery ? 4 : 3);
    await user.click(screen.getByRole('button', { name: 'Retry live updates' }));
    expect(fake.invoke.mock.calls.filter(([method, key]) => method === 'JoinGroup' && key === scope)).toHaveLength(2);
  },
);

it('reconciles each cached mutation result according to its own live collection scope', async () => {
  const fake = new FakeRealtimeConnection();
  const scope = collectionGroup('scripts', ['prod']);
  const listeners = () => {};
  function Page() {
    const { isConnected } = useRealtimeGroup({ groupName: scope, setupEventListeners: listeners });
    const reconcile = useQueryReconciliation();
    return (
      <button disabled={!isConnected} onClick={() => void reconcile('scripts', 'listScripts')}>
        Reconcile
      </button>
    );
  }
  const { user, queryClient } = renderCitadel(<Page />, {
    groups: { connectionFactory: () => fake, startConnection: (c) => c.start() },
  });
  const prod = ['listScripts', { query: { tags: ['prod'] } }];
  const stage = ['listScripts', { query: { tags: ['stage'] } }];
  const all = ['listScripts', {}];
  for (const key of [prod, stage, all]) queryClient.setQueryData(key, []);
  const button = screen.getByRole('button', { name: 'Reconcile' });
  await waitFor(() => expect(button).toBeEnabled());
  await user.click(button);
  await waitFor(() => expect(queryClient.getQueryState(all)?.isInvalidated).toBe(true));
  expect(queryClient.getQueryState(stage)?.isInvalidated).toBe(true);
  expect(queryClient.getQueryState(prod)?.isInvalidated).toBe(false);
});

it('refreshes an open tag usage count from the viewer’s authorized list on a committed change', async () => {
  const fake = new FakeRealtimeConnection();
  let count = 2;
  server.use(http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [{ id: 'tag', usageCount: count }] })));
  function Catalogue() {
    const { data } = useRead('listTags');
    return <output>{data?.data.tags[0]?.usageCount} resources</output>;
  }
  renderCitadel(<Catalogue />, { groups: { connectionFactory: () => fake, startConnection: (c) => c.start() } });
  expect(await screen.findByText('2 resources')).toBeVisible();
  await waitFor(() => expect(fake.listenerCount('TagCatalogChanged')).toBe(1));
  count = 1;
  act(() => fake.emit('TagCatalogChanged'));
  expect(await screen.findByText('1 resources')).toBeVisible();
});
