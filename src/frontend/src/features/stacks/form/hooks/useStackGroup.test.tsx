import { act, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { toast } from 'sonner';
import {
  ActivityEventType,
  ActivityResourceType,
  ActivityStatus,
  type StackCapabilities,
  StackReleaseStatus,
  StackSource,
  StackUpdateBehavior,
  PlatformStatus,
} from '@/api/generated/api.types';
import { ResourceDeletionBoundary, ResourceDetailContent } from '@/components/custom/resource-deletion';
import { renderCitadel, renderCitadelRoutes } from '@/test/render-citadel';
import { server } from '@/test/server';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { createStack } from '@/test/factories/resources';
import { StackFormComponents } from '..';
import { HostStatus } from '../host-actions';
import { hostFromPath } from '@/lib/compose-files';
import { useStackGroup } from './useStackGroup';
import { useHTTPErrorHandler, useRead } from '@/lib/hooks';

const initial = createStack();
const activity = {
  id: '00000000-0000-0000-0000-000000000002',
  resourceType: ActivityResourceType.Stack,
  eventType: ActivityEventType.StackDegraded,
  status: ActivityStatus.Warning,
  createdAt: '2026-09-09T12:00:00Z',
};
const info = { $type: 'StackDegraded', reason: 'Service is unavailable' };

function Probe() {
  const { stack } = useStackGroup(initial.id);
  return (
    <>
      <output data-testid="status">{stack?.status ?? 'Loading'}</output>
      <output data-testid="activity">{JSON.stringify(stack?.latestActivityView ?? null)}</output>
    </>
  );
}

describe('useStackGroup activity updates', () => {
  it.each([
    ['Rust JSON', info],
    ['no activity', null],
  ])('preserves %s activity details', async (_format, wireInfo) => {
    const fake = new FakeRealtimeConnection();
    server.use(http.get('http://localhost/api/v1/stacks/:id', () => HttpResponse.json(initial)));
    renderCitadel(<Probe />, {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    });
    await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(1));
    await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent(initial.status));
    const event = {
      ...initial,
      latestActivityView: wireInfo ? { ...activity, info: structuredClone(wireInfo) } : null,
    };
    const originalEvent = structuredClone(event);
    act(() => fake.emit('StackInfoUpdated', event));
    await waitFor(() =>
      expect(JSON.parse(screen.getByTestId('activity').textContent!)).toEqual(wireInfo ? { ...activity, info } : null),
    );
    expect(event).toEqual(originalEvent);
  });
});

describe('useStackGroup recovery', () => {
  it('pauses detail reads during Stop managing and restores the draft only on rejection', async () => {
    const fake = new FakeRealtimeConnection();
    const errors = vi.spyOn(toast, 'error');
    const host = createStack({
      platformId: 'p',
      stackSource: StackSource.Host,
      capabilities: { canDelete: true } as StackCapabilities,
      spec: {
        $type: 'Host',
        projectName: 'photos',
        host: hostFromPath('/opt/photos/compose.yaml'),
        applied: true,
        revision: 'original',
        updateBehavior: StackUpdateBehavior.Disabled,
      },
    });
    const replies: ((response: Response) => void)[] = [];
    let removed = false;
    const read = vi.fn(() => HttpResponse.json({}, { status: removed ? 404 : 200 }));
    server.use(
      http.get('*/api/v1/stacks/:id', () => HttpResponse.json(host)),
      http.get('*/api/v1/stacks/:id/_cfg', read),
      http.get('*/api/v1/stacks/:id/drift', read),
      http.post(
        '*/api/v1/stacks/:id/detach',
        () =>
          new Promise<Response>((resolve) => {
            replies.push(resolve);
          }),
      ),
    );
    const Secondary = StackFormComponents.EditForm!.Header.SecondaryActions!;
    function Panel() {
      useRead('getStackConfig', { stackId: host.id });
      useRead('getStackDrift', { stackId: host.id });
      return <input aria-label="Draft" />;
    }
    function Page() {
      useHTTPErrorHandler();
      const { stack } = useStackGroup(host.id);
      return (
        stack && (
          <>
            <Secondary resource={stack} />
            <ResourceDetailContent>
              <Panel />
            </ResourceDetailContent>
          </>
        )
      );
    }
    const { user, queryClient } = renderCitadelRoutes(
      [
        {
          path: '/',
          element: (
            <ResourceDeletionBoundary>
              <Page />
            </ResourceDeletionBoundary>
          ),
        },
        { path: '/stacks', element: <div>Stack list</div> },
      ],
      {
        groups: {
          connectionFactory: () => fake.asRealtimeConnection(),
          startConnection: (connection) => connection.start(),
        },
      },
    );
    await user.type(await screen.findByLabelText('Draft'), 'edited');
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    await user.click(screen.getByRole('button', { name: 'Stop managing' }));
    const dialog = within(await screen.findByRole('dialog'));
    await user.type(dialog.getByRole('textbox'), 'photos');
    const confirm = dialog.getByRole('button', { name: 'Stop managing' });
    await user.click(confirm);
    await waitFor(() => expect(replies).toHaveLength(1));
    await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(0));
    replies[0](HttpResponse.json({ detail: 'Busy' }, { status: 409 }));
    await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(1));
    expect(screen.getByLabelText('Draft')).toHaveValue('edited');
    expect(errors).toHaveBeenCalledOnce();
    errors.mockClear();

    await user.click(confirm);
    await waitFor(() => expect(replies).toHaveLength(2));
    await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(0));
    const readsBeforeRemoval = read.mock.calls.length;
    removed = true;
    await act(() => queryClient.invalidateQueries());
    replies[1](new HttpResponse(null, { status: 204 }));
    await screen.findByText('Stack list');
    expect(read).toHaveBeenCalledTimes(readsBeforeRemoval);
    expect(errors).not.toHaveBeenCalled();
    errors.mockRestore();
  });

  it('shows and clears pending host changes at the same row version without a refresh', async () => {
    const fake = new FakeRealtimeConnection();
    const spec = {
      $type: 'Host' as const,
      host: hostFromPath('/opt/demo/compose.yaml'),
      applied: true,
      revision: 'original',
      updateBehavior: StackUpdateBehavior.Disabled,
    };
    const host = createStack({ stackSource: StackSource.Host, spec, rowVersion: 2 });
    server.use(http.get('http://localhost/api/v1/stacks/:id', () => HttpResponse.json(host)));
    const Primary = StackFormComponents.EditForm!.Header.PrimaryAction!;
    function HostHeader() {
      const { stack } = useStackGroup(host.id);
      return (
        stack && (
          <>
            <Primary resource={stack} />
            <HostStatus stack={stack} />
          </>
        )
      );
    }
    const { queryClient } = renderCitadel(<HostHeader />, {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    });
    const button = () => screen.getByRole('button', { name: 'Redeploy' });
    await screen.findByRole('button', { name: 'Redeploy' });
    const pulse = 'motion-safe:animate-pending-action';
    await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(1));
    expect(button()).not.toHaveClass(pulse);
    expect(button()).toHaveAttribute('data-variant', 'outline');
    const changed = { ...host, hasPendingDesiredChanges: true, spec: { ...spec, changedFiles: ['compose.yaml'] } };
    const snapshot = () =>
      queryClient.getQueryState<{ hostFilesUpdatedAt?: number }>(['getStack', { stackId: host.id }]);
    const baseline = snapshot()?.dataUpdatedAt;
    act(() => fake.emit('StackInfoUpdated', host, 'update'));
    expect(snapshot()?.data?.hostFilesUpdatedAt).toBe(baseline);
    act(() => fake.emit('StackInfoUpdated', changed, 'update', 'hostFiles'));
    const firstEdit = snapshot()?.data?.hostFilesUpdatedAt;
    expect(firstEdit).toBeGreaterThan(baseline!);
    act(() => fake.emit('StackInfoUpdated', changed, 'update', 'hostFiles'));
    expect(snapshot()?.data?.hostFilesUpdatedAt).toBeGreaterThan(firstEdit!);
    const notice = await screen.findByText('Pending host changes');
    expect(screen.getByText('compose.yaml').parentElement).toHaveTextContent(
      'compose.yaml differs from the last deployment. Redeploy to apply the changes.',
    );
    expect(button()).toHaveClass(pulse);
    expect(button()).toHaveAttribute('data-variant', 'default');
    act(() => fake.emit('StackInfoUpdated', { ...changed, platformStatus: PlatformStatus.Offline }, 'update'));
    await waitFor(() => expect(button()).not.toHaveClass(pulse));
    expect(button()).toHaveAttribute('data-variant', 'outline');
    expect(screen.queryByText(/Redeploy to apply/)).not.toBeInTheDocument();
    act(() => fake.emit('StackInfoUpdated', changed, 'update'));
    await waitFor(() => expect(button()).toHaveClass(pulse));
    act(() => fake.emit('StackInfoUpdated', host, 'update'));
    await waitFor(() => expect(notice).not.toBeInTheDocument());
    expect(button()).not.toHaveClass(pulse);
    expect(button()).toHaveAttribute('data-variant', 'outline');
    act(() => fake.emit('StackInfoUpdated', { ...host, spec: { ...spec, needsContainerReview: true } }, 'update'));
    const review = await screen.findByText('Compose containers changed');
    expect(screen.queryByRole('button', { name: 'Review containers' })).toBeNull();
    expect(button()).toBeDisabled();
    act(() => fake.emit('StackInfoUpdated', host, 'update'));
    await waitFor(() => expect(review).not.toBeInTheDocument());
    expect(button()).toBeEnabled();
    act(() => fake.emit('StackInfoUpdated', { ...changed, rowVersion: 1 }, 'update'));
    expect(screen.queryByText('Pending host changes')).not.toBeInTheDocument();
  });

  it.each([StackSource.WebEditor, StackSource.Host])('clears %s emphasis after success', async (stackSource) => {
    const fake = new FakeRealtimeConnection();
    const failed = createStack({ stackSource, status: StackReleaseStatus.Failed, hasPendingDesiredChanges: true });
    server.use(http.get('http://localhost/api/v1/stacks/:id', () => HttpResponse.json(failed)));
    const Actions = StackFormComponents.EditForm!.Header.PrimaryAction!;
    function Redeploy() {
      const { stack } = useStackGroup(failed.id);
      return (
        stack && (
          <>
            <output>{stack.status}</output>
            <Actions resource={stack} />
          </>
        )
      );
    }
    const { user } = renderCitadel(<Redeploy />, {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    });
    const button = () => screen.getByRole('button', { name: 'Redeploy' });
    const pulse = 'motion-safe:animate-pending-action';
    await waitFor(() => expect(button()).toHaveClass(pulse));
    expect(button()).toHaveAttribute('data-variant', 'default');
    await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(1));

    const edited = { ...failed, rowVersion: 2, status: StackReleaseStatus.Degraded };
    act(() => fake.emit('StackInfoUpdated', edited, 'update'));
    await screen.findByText(StackReleaseStatus.Degraded);
    await user.hover(button());
    expect(await screen.findByRole('tooltip')).toHaveTextContent('Redeploy to apply the saved stack configuration');
    await user.unhover(button());
    expect(button()).toHaveClass(pulse);

    act(() =>
      fake.emit('StackInfoUpdated', { ...edited, rowVersion: 3, status: StackReleaseStatus.Applying }, 'update'),
    );
    await waitFor(() => expect(button()).toBeDisabled());
    expect(button()).not.toHaveClass(pulse);
    const healthy = { ...edited, rowVersion: 4, status: StackReleaseStatus.Healthy };
    act(() => fake.emit('StackInfoUpdated', healthy, 'update'));
    await waitFor(() => expect(button()).toHaveClass(pulse));
    act(() => fake.emit('StackInfoUpdated', { ...healthy, rowVersion: 5, hasPendingDesiredChanges: false }, 'update'));
    await waitFor(() => expect(button()).not.toHaveClass(pulse));
    expect(button()).toHaveAttribute('data-variant', 'outline');
    act(() => fake.emit('StackInfoUpdated', edited, 'update'));
    expect(button()).not.toHaveClass(pulse);
  });

  it.each(['HTTP refresh', 'realtime update'])('clears stale failures after a successful %s', async (source) => {
    let response = initial;
    server.use(http.get('http://localhost/api/v1/stacks/:id', () => HttpResponse.json(response)));
    const fake = new FakeRealtimeConnection();
    const { queryClient } = renderCitadel(<Probe />, {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    });
    await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(1));
    await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent(initial.status));
    act(() =>
      fake.emit('StackInfoUpdated', {
        ...initial,
        status: StackReleaseStatus.Degraded,
        latestActivityView: { ...activity, info },
      }),
    );
    await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent('Degraded'));
    expect(screen.getByTestId('activity')).toHaveTextContent(info.reason);

    response = { ...initial, status: StackReleaseStatus.Healthy, latestActivityView: null };
    if (source === 'HTTP refresh') {
      await act(async () => {
        await queryClient.refetchQueries({ queryKey: ['getStack', { stackId: initial.id }] });
      });
    } else {
      act(() => fake.emit('StackInfoUpdated', response));
    }
    await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent('Healthy'));
    expect(screen.getByTestId('activity')).toHaveTextContent('null');
  });
});

it('refreshes drift only for relevant changes and recovers after reconnect', async () => {
  const stack = { id: 'stack-1', name: 'Demo stack', status: 'Healthy', controlState: 'Idle' };
  const drift = vi.fn(() => HttpResponse.json({ hasDrift: false, drifts: [] }));
  server.use(
    http.get('*/api/v1/stacks/stack-1', () => HttpResponse.json(stack)),
    http.get('*/api/v1/stacks/stack-1/drift', drift),
  );
  function Probe() {
    const { stack } = useStackGroup('stack-1');
    const report = useRead('getStackDrift', { stackId: 'stack-1' });
    return (
      <output>
        {stack?.name}: {report.isFetching ? 'checking' : 'ready'}
      </output>
    );
  }
  const fake = new FakeRealtimeConnection();
  const view = renderCitadel(<Probe />, {
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  expect(await screen.findByText('Demo stack: ready')).toBeVisible();
  await waitFor(() => expect(drift).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', 'stack:stack-1'));

  await act(async () => fake.emit('StackInfoUpdated', { ...stack, description: 'Changed description' }, 'update'));
  expect(drift).toHaveBeenCalledTimes(1);
  await act(async () => fake.emit('StackInfoUpdated', { ...stack, controlState: 'Processing' }, 'update'));
  expect(drift).toHaveBeenCalledTimes(1);

  await act(async () => fake.emit('StackInfoUpdated', stack, 'update'));
  await waitFor(() => expect(drift).toHaveBeenCalledTimes(2));
  await screen.findByText('Demo stack: ready');

  await act(async () =>
    fake.emit(
      'StackInfoUpdated',
      {
        ...stack,
        latestActivityView: { id: 'drift-activity', eventType: 'StackDriftDetected' },
      },
      'update',
    ),
  );
  await waitFor(() => expect(drift).toHaveBeenCalledTimes(3));
  await screen.findByText('Demo stack: ready');
  act(() => {
    fake.reconnecting();
    fake.reconnected();
  });
  await waitFor(() => expect(drift).toHaveBeenCalledTimes(4));
  await screen.findByText('Demo stack: ready');

  await act(async () => fake.emit('StackInfoUpdated', stack, 'update', 'drift'));
  await waitFor(() => expect(drift).toHaveBeenCalledTimes(5));
  await screen.findByText('Demo stack: ready');

  const invalidate = vi.spyOn(view.queryClient, 'invalidateQueries');
  await act(async () => fake.emit('StackInfoUpdated', { id: 'stack-1' }, 'delete'));
  expect(invalidate).not.toHaveBeenCalled();
  expect(drift).toHaveBeenCalledTimes(5);
  expect(screen.getByText('Demo stack: ready')).toBeVisible();
});

it('replaces an initial drift read started before the Stack changed status', async () => {
  const fake = new FakeRealtimeConnection();
  let release!: () => void;
  const delayed = new Promise<void>((resolve) => {
    release = resolve;
  });
  const drift = vi
    .fn(async () => HttpResponse.json({ hasDrift: false }))
    .mockImplementationOnce(async () => {
      await delayed;
      return HttpResponse.json({ hasDrift: true });
    });
  server.use(
    http.get('*/api/v1/stacks/:id', () => HttpResponse.json(initial)),
    http.get('*/api/v1/stacks/:id/drift', drift),
  );
  function DriftProbe() {
    const { stack } = useStackGroup(initial.id);
    const { data } = useRead('getStackDrift', { stackId: initial.id });
    return (
      <output>
        {stack?.status}/{String(data?.data.hasDrift)}
      </output>
    );
  }
  renderCitadel(<DriftProbe />, {
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: () => fake.start(),
    },
  });
  try {
    await screen.findByText('Healthy/undefined');
    await waitFor(() => expect(drift).toHaveBeenCalledOnce());
    act(() => fake.emit('StackInfoUpdated', { ...initial, status: StackReleaseStatus.Degraded }, 'update'));
    await screen.findByText('Degraded/false');
    expect(drift).toHaveBeenCalledTimes(2);
  } finally {
    release();
  }
});

it('updates backup coverage from the stack snapshot without a preview request', async () => {
  const fake = new FakeRealtimeConnection();
  const preview = vi.fn(() => HttpResponse.json({}));
  server.use(
    http.get('http://localhost/api/v1/stacks/:id', () => HttpResponse.json(initial)),
    http.get('http://localhost/api/v1/stacks/:id/backup-source-preview', preview),
  );
  const { queryClient } = renderCitadel(<Probe />, {
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(1));
  await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent(initial.status));
  const coverage = {
    platformId: 'p',
    volumes: [],
    policies: [],
    warnings: ['No applied Swarm Stack was found.'],
    unavailable: false,
    canConfigure: false,
    hasResourcePolicy: false,
  };
  act(() => fake.emit('StackInfoUpdated', { ...initial, backupCoverage: coverage }, 'update'));
  expect(queryClient.getQueryData(['getStack', { stackId: initial.id }])).toMatchObject({
    data: { backupCoverage: coverage },
  });
  expect(preview).not.toHaveBeenCalled();
});

it('refreshes copy eligibility through the resource group and preserves it in partial updates', async () => {
  const fake = new FakeRealtimeConnection();
  server.use(http.get('http://localhost/api/v1/stacks/:id', () => HttpResponse.json(initial)));
  const { queryClient } = renderCitadel(<Probe />, {
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(1));
  await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent(initial.status));
  for (const eligibility of [
    { status: 'Available', reason: null },
    { status: 'Unavailable', reason: 'Each volume needs an available backup.' },
  ]) {
    act(() => fake.emit('StackInfoUpdated', { ...initial, copyEligibility: eligibility }, 'update'));
    expect(queryClient.getQueryData(['getStack', { stackId: initial.id }])).toMatchObject({
      data: { copyEligibility: eligibility },
    });
    act(() => fake.emit('StackInfoUpdated', initial, 'update'));
    expect(queryClient.getQueryData(['getStack', { stackId: initial.id }])).toMatchObject({
      data: { copyEligibility: eligibility },
    });
  }
});

it('applies a new release snapshot without a second stack read', async () => {
  const read = vi.fn(() => HttpResponse.json(initial));
  server.use(http.get('http://localhost/api/v1/stacks/:id', read));
  const fake = new FakeRealtimeConnection();
  const { queryClient } = renderCitadel(<Probe />, {
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent(initial.status));
  await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', `stack:${initial.id}`));
  const next = {
    ...initial,
    currentStackReleaseId: 'new-release',
    version: '2',
    spec: { ...initial.spec, name: 'updated' },
  };
  act(() => fake.emit('StackInfoUpdated', next, 'update'));
  expect(queryClient.getQueryData(['getStack', { stackId: initial.id }])).toMatchObject({ data: next });
  expect(read).toHaveBeenCalledTimes(1);
});

it('accepts binding-only snapshots at the same Stack version and clears omitted status', async () => {
  const fake = new FakeRealtimeConnection();
  server.use(http.get('http://localhost/api/v1/stacks/:id', () => HttpResponse.json(initial)));
  function BindingStatus() {
    const { stack } = useStackGroup(initial.id);
    return <output>{stack ? (stack.bindingStatus ?? 'Current') : 'Loading'}</output>;
  }
  renderCitadel(<BindingStatus />, {
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  await screen.findByText('Current');
  await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(1));
  act(() => fake.emit('StackInfoUpdated', { ...initial, bindingStatus: 'Changed', hasPendingDesiredChanges: true }));
  expect(await screen.findByText('Changed')).toBeVisible();
  act(() => fake.emit('StackInfoUpdated', initial));
  expect(await screen.findByText('Current')).toBeVisible();
});
