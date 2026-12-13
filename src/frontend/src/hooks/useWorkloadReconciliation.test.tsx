import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { useDeploymentGroup } from '@/features/deployments/form/hooks/useDeploymentGroup';
import { useStackGroup } from '@/features/stacks/form/hooks/useStackGroup';
import { useSwarmServiceGroup } from '@/features/swarm-services/hooks/useSwarmServiceGroup';
import { useRead } from '@/lib/hooks';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { useWorkloadReconciliation } from './useWorkloadReconciliation';

function liveGroups(fake: FakeRealtimeConnection) {
  return {
    connectionFactory: () => fake.asRealtimeConnection(),
    startConnection: () => fake.start(),
  };
}

it('uses the live Stack snapshot and reads file metadata only when the file set changes', async () => {
  const fake = new FakeRealtimeConnection();
  let stack = { id: 's1', rowVersion: 1, spec: { fileSetId: 'first' } };
  const detail = vi.fn(() => HttpResponse.json(stack));
  const config = vi.fn(() => HttpResponse.json(stack));
  const files = vi.fn((_url: string) => HttpResponse.json([{ path: stack.spec.fileSetId }]));
  server.use(
    http.get('*/api/v1/stacks/s1', detail),
    http.get('*/api/v1/stacks/s1/_cfg', config),
    http.get('*/api/v1/stacks/s1/files', ({ request }) => files(request.url)),
  );
  function Probe() {
    const { stack: snapshot } = useStackGroup('s1');
    const reconcile = useWorkloadReconciliation('Stack', 's1');
    const { data } = useRead('getStackConfig', { stackId: 's1' });
    const revision = data?.data.spec.fileSetId;
    const metadata = useRead(
      'getStackFiles',
      { stackId: 's1' },
      { enabled: !!revision, cacheRevision: revision ?? undefined },
    );
    return (
      <button onClick={() => reconcile()}>
        {snapshot?.rowVersion}/{data?.data.rowVersion}/{metadata.data?.data[0]?.path}
      </button>
    );
  }
  const { user } = renderCitadel(<Probe />, { groups: liveGroups(fake) });
  const save = await screen.findByText('1/1/first');
  await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', 'stack:s1'));
  await user.click(save);
  expect(detail).toHaveBeenCalledOnce();
  expect(config).toHaveBeenCalledOnce();
  stack = { ...stack, rowVersion: 2 };
  act(() => fake.emit('StackInfoUpdated', stack, 'update'));
  await screen.findByText('2/2/first');
  expect(files).toHaveBeenCalledOnce();
  stack = { ...stack, rowVersion: 3, spec: { fileSetId: 'second' } };
  act(() => fake.emit('StackInfoUpdated', stack, 'update'));
  await screen.findByText('3/3/second');
  act(() => {
    fake.emit('StackInfoUpdated', stack, 'update');
    fake.emit('StackInfoUpdated', { ...stack, rowVersion: 2 }, 'update');
  });
  expect(save).toHaveTextContent('3/3/second');
  expect(detail).toHaveBeenCalledOnce();
  expect(config).toHaveBeenCalledTimes(3);
  expect(files.mock.calls.map(([url]) => new URL(url).search)).toEqual(['', '']);
});

it.each([
  {
    scope: 'Deployment',
    group: 'deployment',
    event: 'DeploymentInfoUpdated',
    path: 'deployments',
    field: 'environmentVariables',
    useDetail: (id: string) => useDeploymentGroup(id).deployment,
  },
  {
    scope: 'SwarmService',
    group: 'swarm-service',
    event: 'SwarmServiceInfoUpdated',
    path: 'swarmServices',
    field: 'environment',
    useDetail: (id: string) => useSwarmServiceGroup(id).service,
  },
] as const)(
  'scopes $scope import refreshes to the updated resource and falls back on disconnect',
  async ({ scope, group, event, path, field, useDetail }) => {
    const fake = new FakeRealtimeConnection();
    const resource = { id: 'r1', rowVersion: 1, spec: { image: { $type: 'External' } } };
    const read = vi.fn(() => HttpResponse.json(resource));
    server.use(http.get(`*/api/v1/${path}/r1`, read));
    function Probe() {
      const detail = useDetail('r1');
      const reconcile = useWorkloadReconciliation(scope, 'r1');
      return <button onClick={() => reconcile(true)}>{detail?.rowVersion}</button>;
    }
    const { user, queryClient } = renderCitadel(<Probe />, { groups: liveGroups(fake) });
    const save = await screen.findByText('1');
    await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', group + ':r1'));
    const keys = (id: string) => [
      ['lookup', { query: { TargetResourceType: 'ResourceBinding', SourceResourceType: scope, SourceResourceId: id } }],
      ['getResourceBindings', { scope, resourceId: id }],
      ['listSecretDefinitions', { query: { scope, resourceId: id } }],
    ];
    const seed = () => {
      for (const key of [...keys('r1'), ...keys('r2')]) queryClient.setQueryData(key, { data: [] });
    };
    const stale = (id: string) => keys(id).map((key) => queryClient.getQueryState(key)?.isInvalidated);
    seed();
    await user.click(save);
    expect(stale('r1')).toEqual([false, false, false]);
    const literal = {
      ...resource,
      rowVersion: 2,
      spec: { ...resource.spec, [field]: ['# settings', '', 'KEY=value'] },
    };
    act(() => fake.emit(event, literal, 'update'));
    await screen.findByText('2');
    expect(stale('r1')).toEqual([false, false, false]);
    const updated = { ...resource, rowVersion: 3, spec: { ...resource.spec, [field]: ['KEY'] } };
    act(() => fake.emit(event, updated, 'update'));
    await screen.findByText('3');
    expect(stale('r1')).toEqual([true, true, true]);
    expect(stale('r2')).toEqual([false, false, false]);
    seed();
    act(() => {
      fake.emit(event, updated, 'update');
      fake.emit(event, resource, 'update');
    });
    expect(stale('r1')).toEqual([false, false, false]);
    expect(read).toHaveBeenCalledOnce();
    act(() => fake.reconnecting());
    await user.click(save);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    expect(stale('r1')).toEqual([true, true, true]);
    expect(stale('r2')).toEqual([false, false, false]);
  },
);

it('replaces an in-flight config read when a newer Stack snapshot arrives', async () => {
  const fake = new FakeRealtimeConnection();
  const initial = { id: 's1', rowVersion: 1 };
  const next = { ...initial, rowVersion: 2 };
  let release!: () => void;
  const delayed = new Promise<void>((resolve) => {
    release = resolve;
  });
  const config = vi
    .fn(async () => HttpResponse.json(next))
    .mockImplementationOnce(async () => {
      await delayed;
      return HttpResponse.json(initial);
    });
  server.use(
    http.get('*/api/v1/stacks/s1', () => HttpResponse.json(initial)),
    http.get('*/api/v1/stacks/s1/_cfg', config),
  );
  function Probe() {
    const { stack } = useStackGroup('s1');
    const { data } = useRead('getStackConfig', { stackId: 's1' });
    return (
      <output>
        {stack?.rowVersion}/{data?.data.rowVersion}
      </output>
    );
  }
  renderCitadel(<Probe />, { groups: liveGroups(fake) });
  try {
    await screen.findByText('1/');
    await waitFor(() => expect(config).toHaveBeenCalledOnce());
    act(() => {
      fake.emit('StackInfoUpdated', next, 'update');
      fake.emit('StackInfoUpdated', next, 'update');
    });
    await screen.findByText('2/2');
    expect(config).toHaveBeenCalledTimes(2);
  } finally {
    release();
  }
});

it.each([
  { event: 'DeploymentInfoUpdated', path: 'deployments', useDetail: (id: string) => useDeploymentGroup(id).deployment },
  {
    event: 'SwarmServiceInfoUpdated',
    path: 'swarmServices',
    useDetail: (id: string) => useSwarmServiceGroup(id).service,
  },
])('reuses unchanged config bodies and loads new revisions on $event', async ({ event, path, useDetail }) => {
  const fake = new FakeRealtimeConnection();
  const resource = (rowVersion: number, revision?: string, content?: string) => ({
    id: 'r1',
    rowVersion,
    spec: {
      image: { $type: 'External' },
      configFiles: revision ? [{ path: 'app.conf', target: '/app.conf', revision, content }] : [],
    },
  });
  let response = resource(1, 'first', 'one');
  const read = vi.fn(() => HttpResponse.json(response));
  server.use(http.get('*/api/v1/' + path + '/r1', read));
  function Probe() {
    const detail = useDetail('r1');
    return (
      <span>
        {detail?.rowVersion}/{detail?.spec.configFiles?.[0]?.content ?? 'none'}
      </span>
    );
  }
  renderCitadel(<Probe />, { groups: liveGroups(fake) });
  await screen.findByText('1/one');
  await waitFor(() => expect(fake.invoke).toHaveBeenCalled());
  act(() => fake.emit(event, resource(2, 'first'), 'update'));
  await screen.findByText('2/one');
  expect(read).toHaveBeenCalledOnce();
  response = resource(3, 'second', 'two');
  act(() => fake.emit(event, resource(3, 'second'), 'update'));
  await screen.findByText('3/two');
  act(() => fake.emit(event, resource(4), 'update'));
  await screen.findByText('4/none');
  expect(read).toHaveBeenCalledTimes(2);
});
