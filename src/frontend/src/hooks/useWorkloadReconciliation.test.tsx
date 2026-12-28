import {
  ResourceDeletionBoundary,
  ResourceRemovalActions,
  ResourceDetailContent,
} from '@/components/custom/resource-deletion';
import { ResourceBindingScope } from '@/api/generated/api.types';
import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { useDeploymentGroup } from '@/features/deployments/form/hooks/useDeploymentGroup';
import { StackGroupActions } from '@/features/stacks/actions';
import { createStack } from '@/test/factories/resources';
import { useStackGroup } from '@/features/stacks/form/hooks/useStackGroup';
import { useSwarmServiceGroup } from '@/features/swarm-services/hooks/useSwarmServiceGroup';
import { useWorkloadProtections } from '@/features/platforms/forms/platform-security';
import { useMutate, useRead } from '@/lib/hooks';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { useStackReconciliation, useWorkloadReconciliation } from './useWorkloadReconciliation';

function liveGroups(fake: FakeRealtimeConnection) {
  return {
    connectionFactory: () => fake.asRealtimeConnection(),
    startConnection: () => fake.start(),
  };
}

it('reconciles all selected Stacks after a partial command failure without live groups', async () => {
  const submitted = vi.fn();
  server.use(
    http.post('*/api/v1/stacks/pause', async ({ request }) => {
      submitted(await request.json());
      return HttpResponse.json({ detail: 'One Stack could not be paused.' }, { status: 409 });
    }),
  );
  const stacks = ['s1', 's2'].map((id) => createStack({ id }));
  const { queryClient, user } = renderCitadel(<StackGroupActions.pauseToggle resources={stacks} />);
  const key = (stackId: string) => ['getStack', { stackId }];
  for (const id of ['s1', 's2', 'other']) queryClient.setQueryData(key(id), {});
  await user.click(screen.getByRole('button', { name: 'Pause' }));
  await waitFor(() => expect(queryClient.getQueryState(key('s2'))?.isInvalidated).toBe(true));
  expect(submitted).toHaveBeenCalledWith(['s1', 's2']);
  expect(queryClient.getQueryState(key('s1'))?.isInvalidated).toBe(true);
  expect(queryClient.getQueryState(key('other'))?.isInvalidated).toBe(false);
});

it('falls back separately for the catalog and Services when only the Stack detail is live', async () => {
  const fake = new FakeRealtimeConnection();
  server.use(http.get('*/api/v1/stacks/s1', () => HttpResponse.json({ id: 's1', rowVersion: 1 })));
  function Probe() {
    const { stack } = useStackGroup('s1');
    const reconcile = useStackReconciliation();
    return <button onClick={() => reconcile(['s1'])}>{stack?.id}</button>;
  }
  const { queryClient, user } = renderCitadel(<Probe />, { groups: liveGroups(fake) });
  const button = await screen.findByText('s1');
  await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', 'stack:s1'));
  const services = ['getContainersData', { stackId: 's1' }];
  const unrelated = ['getContainersData', { stackId: 's2' }];
  const config = ['getStackConfig', { stackId: 's1' }];
  const catalog = ['listStacks', { query: { catalog: true } }];
  for (const key of [services, unrelated, config, catalog]) queryClient.setQueryData(key, {});
  await user.click(button);
  await waitFor(() => expect(queryClient.getQueryState(services)?.isInvalidated).toBe(true));
  expect(queryClient.getQueryState(catalog)?.isInvalidated).toBe(true);
  expect(queryClient.getQueryState(unrelated)?.isInvalidated).toBe(false);
  expect(queryClient.getQueryState(config)?.isInvalidated).toBe(false);
  expect(queryClient.getQueryState(['getStack', { stackId: 's1' }])?.isInvalidated).toBe(false);
});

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

it.each([false, true])('replaces a stale Stack config read with detail pending = %s', async (pending) => {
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
    http.get('*/api/v1/stacks/s1', async () => {
      if (pending) await delayed;
      return HttpResponse.json(initial);
    }),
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
    if (!pending) await screen.findByText('1/');
    await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(1));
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

it.each([
  {
    scope: 'Deployment',
    path: 'deployments',
    operation: 'deleteDeployments',
    group: 'deployment',
    useDetail: useDeploymentGroup,
  },
  { scope: 'Stack', path: 'stacks', operation: 'deleteStacks', group: 'stack', useDetail: useStackGroup },
  {
    scope: 'SwarmService',
    path: 'swarmServices',
    operation: 'deleteSwarmServices',
    group: 'swarm-service',
    useDetail: useSwarmServiceGroup,
  },
] as const)(
  'pauses only the deleting $scope during live updates and resumes on failure',
  async ({ scope, path, operation, group, useDetail }) => {
    const fake = new FakeRealtimeConnection();
    const resource = { id: 'r1', rowVersion: 1, spec: { image: { $type: 'External' } } };
    const config = vi.fn(() => HttpResponse.json(resource));
    const protections = vi.fn(({ request }: { request: Request }) => {
      if (protections.mock.calls.length === 1) return HttpResponse.json({});
      // The refresh after a rejected delete is still in flight when the user retries.
      return new Promise<Response>((resolve) => {
        request.signal.addEventListener('abort', () => resolve(new HttpResponse(null, { status: 404 })));
      });
    });
    const bindings = vi.fn(() => HttpResponse.json({}));
    const other = vi.fn(() => HttpResponse.json({}));
    const replies: ((response: Response) => void)[] = [];
    server.use(
      http.get('*/api/v1/' + path + '/r1', () => HttpResponse.json(resource)),
      http.get('*/api/v1/' + path + '/r1/_cfg', config),
      http.get('*/api/v1/resourceBindings/' + scope + '/r1', bindings),
      http.get('*/api/v1/platforms/p1/security/workloads/' + scope + '/r1', protections),
      http.get('*/api/v1/platforms/p1/security/workloads/' + scope + '/r2', other),
      http.delete(
        '*/api/v1/' + path,
        () =>
          new Promise<Response>((resolve) => {
            replies.push(resolve);
          }),
      ),
    );
    function Panel() {
      useRead('getResourceBindings', { scope: ResourceBindingScope[scope], resourceId: 'r1' });
      useRead('getDeploymentConfig', { deploymentId: 'r1' }, { enabled: scope === 'Deployment' });
      useRead('getStackConfig', { stackId: 'r1' }, { enabled: scope === 'Stack' });
      useWorkloadProtections('p1', scope, 'r1');
      return <input aria-label="Draft" />;
    }
    function Delete() {
      const remove = useMutate(operation);
      return <button onClick={() => remove.mutate({ data: ['other', 'r1'] })}>{remove.status}</button>;
    }
    function Detail() {
      useDetail('r1');
      return (
        <>
          <ResourceRemovalActions>
            <Delete />
          </ResourceRemovalActions>
          <ResourceDetailContent>
            <Panel />
          </ResourceDetailContent>
        </>
      );
    }
    function Probe() {
      useWorkloadProtections('p1', scope, 'r2');
      return (
        <ResourceDeletionBoundary>
          <Detail />
        </ResourceDeletionBoundary>
      );
    }
    const { user, queryClient, rerender } = renderCitadel(<Probe />, { groups: liveGroups(fake) });
    const button = screen.getByRole('button');
    const membership = group + ':r1';
    await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', membership));
    await waitFor(() => expect(queryClient.isFetching()).toBe(0));
    const initialConfigReads = scope === 'SwarmService' ? 0 : 1;
    expect(config).toHaveBeenCalledTimes(initialConfigReads);
    await user.type(screen.getByLabelText('Draft'), 'edited');
    await user.click(button);
    await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('LeaveGroup', membership));
    act(() => fake.emit(scope + 'InfoUpdated', { ...resource, rowVersion: 2 }, 'update'));
    await act(() => queryClient.invalidateQueries());
    expect(bindings).toHaveBeenCalledOnce();
    expect(other).toHaveBeenCalledTimes(2);
    expect(protections).toHaveBeenCalledOnce();
    expect(config).toHaveBeenCalledTimes(initialConfigReads);
    await waitFor(() => expect(replies).toHaveLength(1));
    replies[0](HttpResponse.json({ detail: 'Busy' }, { status: 409 }));
    await screen.findByText('error');
    expect(screen.getByRole('textbox')).toHaveValue('edited');
    await waitFor(() => expect(protections).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(fake.listenerCount(scope + 'InfoUpdated')).toBe(1));
    await user.click(button);
    await waitFor(() => expect(fake.listenerCount(scope + 'InfoUpdated')).toBe(0));
    await waitFor(() => expect(replies).toHaveLength(2));
    await waitFor(() => expect(protections.mock.calls[1][0].request.signal.aborted).toBe(true));
    replies[1](new HttpResponse(null, { status: 204 }));
    await screen.findByText('success');
    await act(() => queryClient.invalidateQueries());
    expect(protections).toHaveBeenCalledTimes(2);
    expect(fake.listenerCount(scope + 'InfoUpdated')).toBe(0);

    // Reopening the URL must perform a fresh read even with the delete still in cache.
    rerender(<Probe key="reopened" />);
    await waitFor(() => expect(fake.listenerCount(scope + 'InfoUpdated')).toBe(1));
    expect(screen.getByRole('textbox')).toBeVisible();
  },
);

it('keeps the deployment subscribed when deleting one of its bindings', async () => {
  const args = { scope: ResourceBindingScope.Deployment, resourceId: 'r1' };
  const bindings = vi.fn(() => HttpResponse.json([]));
  server.use(
    http.get('*/api/v1/resourceBindings/Deployment/r1', bindings),
    http.delete('*/api/v1/resourceBindings/Deployment/r1/b1', () => new HttpResponse(null, { status: 204 })),
  );
  function BindingsTab() {
    useRead('getResourceBindings', args);
    const remove = useMutate('deleteResourceBinding');
    return (
      <button onClick={() => remove.mutate({ ...args, id: 'b1', data: { expected: 'revision' } })}>
        {remove.status}
      </button>
    );
  }
  const { user, queryClient } = renderCitadel(
    <ResourceDeletionBoundary>
      <ResourceDetailContent>
        <BindingsTab />
      </ResourceDetailContent>
    </ResourceDeletionBoundary>,
  );
  await waitFor(() => expect(bindings).toHaveBeenCalledOnce());
  await user.click(screen.getByRole('button'));
  await screen.findByText('success');
  await act(() => queryClient.invalidateQueries());
  expect(bindings).toHaveBeenCalledTimes(2);
  expect(screen.getByRole('button')).toBeVisible();
});
