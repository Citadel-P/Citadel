import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { ActivityEventType, ActivityResourceType, ActivityStatus, StackReleaseStatus } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { createStack } from '@/test/factories/resources';
import { StackFormComponents } from '..';
import { useStackGroup } from './useStackGroup';
import { useRead } from '@/lib/hooks';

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
  it('keeps Redeploy pulsing across a failed first apply and a saved edit until full success', async () => {
    const fake = new FakeRealtimeConnection();
    const failed = createStack({ status: StackReleaseStatus.Failed, hasPendingDesiredChanges: true });
    server.use(http.get('http://localhost/api/v1/stacks/:id', () => HttpResponse.json(failed)));
    const Actions = StackFormComponents.EditForm!.Header.ActionButtons;
    function Redeploy() {
      const { stack } = useStackGroup(failed.id);
      return stack && <Actions resource={stack} />;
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
    await waitFor(() => expect(fake.listenerCount('StackInfoUpdated')).toBe(1));

    const edited = { ...failed, rowVersion: 2, status: StackReleaseStatus.Degraded };
    act(() => fake.emit('StackInfoUpdated', edited, 'update'));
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

  const invalidate = vi.spyOn(view.queryClient, 'invalidateQueries');
  await act(async () => fake.emit('StackInfoUpdated', { id: 'stack-1' }, 'delete'));
  expect(invalidate).not.toHaveBeenCalled();
  expect(drift).toHaveBeenCalledTimes(4);
  expect(screen.getByText('Demo stack: ready')).toBeVisible();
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
