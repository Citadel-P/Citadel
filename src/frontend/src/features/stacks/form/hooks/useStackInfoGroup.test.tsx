import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import {
  ContainerRuntimeView,
  ContainerStateStatus,
  ContainerView,
  ResourceControlState,
} from '@/api/generated/api.types';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { PlatformContext } from '@/lib/context/app-context';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { useStackInfoGroup } from './useStackInfoGroup';

const stackId = '00000000-0000-0000-0000-000000000001';
const platformId = '00000000-0000-0000-0000-000000000200';
const containerId = '0123456789abcdef';

function StackContainersProbe() {
  const { containersInfo, error } = useStackInfoGroup(stackId, platformId);
  const container = containersInfo[0];

  return (
    <>
      {error && <span role="alert">{error}</span>}
      <span data-testid="name">{container?.name}</span>
      <span data-testid="state">{container?.state}</span>
      <span data-testid="control-state">{container?.controlState}</span>
      <span data-testid="cpu">{container?.containerStat?.cpuUsage ?? '-'}</span>
      <span data-testid="swarm-task">{String(container?.isSwarmTask ?? false)}</span>
      <span data-testid="docker-node">{container?.dockerNodeId ?? '-'}</span>
      <span data-testid="count">{containersInfo.length}</span>
    </>
  );
}

function renderProbe(fake: FakeRealtimeConnection) {
  return renderCitadel(
    <PlatformContext.Provider
      value={{
        isLoading: false,
        currentPlatform: undefined,
      }}>
      <StackContainersProbe />
    </PlatformContext.Provider>,
    {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    },
  );
}

describe('useStackInfoGroup', () => {
  it('applies compact statistics only to known containers and removes its listener on unmount', async () => {
    const fake = new FakeRealtimeConnection();
    const initial = createContainer(ContainerStateStatus.Exited);
    server.use(
      http.get(`http://localhost/api/v1/stacks/${stackId}/data`, () => HttpResponse.json({ containers: [initial] })),
    );
    const view = renderProbe(fake);
    await waitFor(() => expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Exited));
    await waitFor(() => expect(fake.listenerCount('ReceiveStackContainerStats')).toBe(1));
    act(() =>
      fake.emit(
        'ReceiveStackContainerStats',
        [
          { id: containerId, containerStat: { cpuUsage: 23 } },
          { id: 'unknown', containerStat: { cpuUsage: 99 } },
        ],
        stackId,
      ),
    );
    expect(screen.getByTestId('cpu')).toHaveTextContent('23');
    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Exited);
    expect(screen.getByTestId('count')).toHaveTextContent('1');
    act(() => {
      fake.emit('ContainerEventReceived', { containerId, stackId }, 'destroy');
      fake.emit('ReceiveStackContainerStats', [{ id: containerId, containerStat: { cpuUsage: 42 } }], stackId);
    });
    expect(screen.getByTestId('count')).toHaveTextContent('0');
    view.unmount();
    expect(fake.listenerCount('ReceiveStackContainerStats')).toBe(0);
  });

  it('replaces Services membership for this Stack only, including an empty snapshot', async () => {
    const fake = new FakeRealtimeConnection();
    const running = createContainer(ContainerStateStatus.Running);
    server.use(http.get(`*/api/v1/stacks/${stackId}/data`, () => HttpResponse.json({ containers: [running] })));
    renderProbe(fake);
    await waitFor(() => expect(screen.getByTestId('count')).toHaveTextContent('1'));
    await waitFor(() => expect(fake.listenerCount('ReceiveStackContainersInfo')).toBe(1));
    act(() => {
      fake.emit('ReceiveStackContainersInfo', [], 'another-stack');
      fake.emit('ReceiveStackContainerStats', [{ id: containerId, containerStat: { cpuUsage: 91 } }], 'another-stack');
    });
    expect(screen.getByTestId('count')).toHaveTextContent('1');
    expect(screen.getByTestId('cpu')).toHaveTextContent('-');
    act(() =>
      fake.emit(
        'ReceiveStackContainersInfo',
        [{ ...running, id: 'replacement', state: ContainerStateStatus.Exited }],
        stackId,
      ),
    );
    await waitFor(() => expect(screen.getByTestId('state')).toHaveTextContent('Exited'));
    expect(screen.getByTestId('count')).toHaveTextContent('1');
    act(() => fake.emit('ReceiveStackContainersInfo', [], stackId));
    await waitFor(() => expect(screen.getByTestId('count')).toHaveTextContent('0'));
  });

  it('keeps state changes without pinning the old name or control state', async () => {
    const fake = new FakeRealtimeConnection();
    const initial = createContainer(ContainerStateStatus.Running);
    server.use(http.get(`*/api/v1/stacks/${stackId}/data`, () => HttpResponse.json({ containers: [initial] })));
    renderProbe(fake);
    await screen.findByText(initial.name);
    await waitFor(() => expect(fake.listenerCount('ContainerStateChanged')).toBe(1));
    act(() => fake.emit('ContainerStateChanged', [{ containerId, state: ContainerStateStatus.Exited }]));
    act(() =>
      fake.emit(
        'ReceiveStackContainersInfo',
        [{ ...initial, name: '/renamed', controlState: ResourceControlState.Processing }],
        stackId,
      ),
    );
    await screen.findByText('/renamed');
    expect(screen.getByTestId('state')).toHaveTextContent('Exited');
    expect(screen.getByTestId('control-state')).toHaveTextContent('Processing');
    act(() => fake.emit('ReceiveStackContainersInfo', [{ ...initial, state: ContainerStateStatus.Exited }], stackId));
    await screen.findByText(initial.name);
    act(() => fake.emit('ReceiveStackContainersInfo', [initial], stackId));
    await screen.findByText('Running');
  });

  it('retires old Docker events when a disconnected Services tab gets a fresh HTTP baseline', async () => {
    const fake = new FakeRealtimeConnection();
    const initial = createContainer(ContainerStateStatus.Running);
    const read = vi.fn(() => HttpResponse.json({ containers: [initial] }));
    server.use(http.get(`*/api/v1/stacks/${stackId}/data`, read));
    const { queryClient } = renderProbe(fake);
    await screen.findByText('Running');
    await waitFor(() => expect(fake.listenerCount('ContainerStateChanged')).toBe(1));
    act(() => fake.emit('ContainerStateChanged', [{ containerId, state: ContainerStateStatus.Exited }]));
    expect(screen.getByTestId('state')).toHaveTextContent('Exited');
    act(() => fake.reconnecting());
    await waitFor(() => expect(fake.listenerCount('ReceiveStackContainersInfo')).toBe(0));
    await act(async () => queryClient.refetchQueries({ queryKey: ['getContainersData', { stackId }] }));
    expect(read).toHaveBeenCalledTimes(2);
    await screen.findByText('Running');
  });

  it('clears inaccessible Services and distinguishes a denied fallback from an empty Stack', async () => {
    const fake = new FakeRealtimeConnection();
    const initial = createContainer(ContainerStateStatus.Running);
    const path = `*/api/v1/stacks/${stackId}/data`;
    server.use(http.get(path, () => HttpResponse.json({ containers: [initial] })));
    const { queryClient } = renderProbe(fake);
    await screen.findByText('Running');
    act(() => fake.reconnecting());
    server.use(http.get(path, () => HttpResponse.json({}, { status: 403 })));
    await act(async () => queryClient.refetchQueries({ queryKey: ['getContainersData', { stackId }] }));
    expect(await screen.findByRole('alert')).toHaveTextContent('permission');
    expect(screen.getByTestId('count')).toHaveTextContent('0');
  });

  it('accepts matching Swarm lifecycle patches after HTTP-only compact statistics', async () => {
    const fake = new FakeRealtimeConnection();
    const initial = {
      ...createContainer(ContainerStateStatus.Running),
      dockerNodeId: 'worker-1',
      isSwarmTask: true,
      controlState: ResourceControlState.Idle,
    };
    server.use(
      http.get(`http://localhost/api/v1/stacks/${stackId}/data`, () => HttpResponse.json({ containers: [initial] })),
    );
    renderProbe(fake);
    await waitFor(() => expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Running));
    await waitFor(() => expect(fake.listenerCount('ReceiveStackContainerStats')).toBe(1));
    await waitFor(() => expect(fake.listenerCount('ContainerStateChanged')).toBe(1));

    act(() => fake.emit('ReceiveStackContainerStats', [{ id: containerId, containerStat: { cpuUsage: 23 } }], stackId));
    act(() =>
      fake.emit('ContainerStateChanged', [
        {
          id: 'database-id',
          containerId,
          dockerNodeId: 'worker-1',
          state: ContainerStateStatus.Exited,
          controlState: ResourceControlState.Processing,
        },
      ]),
    );
    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Exited);
    expect(screen.getByTestId('control-state')).toHaveTextContent(ResourceControlState.Processing);
    expect(screen.getByTestId('docker-node')).toHaveTextContent('worker-1');
    expect(screen.getByTestId('cpu')).toHaveTextContent('23');

    act(() =>
      fake.emit('ContainerStateChanged', [
        {
          id: 'database-id',
          containerId,
          dockerNodeId: 'worker-2',
          state: ContainerStateStatus.Running,
          controlState: ResourceControlState.Idle,
        },
      ]),
    );
    act(() =>
      fake.emit(
        'ReceiveStackContainerStats',
        [
          { id: containerId, containerStat: { cpuUsage: 42 } },
          { id: 'unknown', containerStat: { cpuUsage: 99 } },
        ],
        stackId,
      ),
    );
    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Exited);
    expect(screen.getByTestId('control-state')).toHaveTextContent(ResourceControlState.Processing);
    expect(screen.getByTestId('cpu')).toHaveTextContent('42');
    expect(screen.getByTestId('count')).toHaveTextContent('1');
    act(() => fake.emit('ContainerEventReceived', { containerId, stackId }, 'destroy'));
    act(() => fake.emit('ReceiveStackContainerStats', [{ id: containerId, containerStat: { cpuUsage: 99 } }], stackId));
    act(() =>
      fake.emit('ContainerStateChanged', [
        {
          id: 'database-id',
          containerId,
          dockerNodeId: 'worker-1',
          state: ContainerStateStatus.Running,
        },
      ]),
    );
    expect(screen.getByTestId('count')).toHaveTextContent('0');
  });

  it('keeps a Docker lifecycle event when a stale stats snapshot follows it', async () => {
    const fake = new FakeRealtimeConnection();
    const initial = createContainer(ContainerStateStatus.Running);
    server.use(
      http.get(`http://localhost/api/v1/stacks/${stackId}/data`, () => HttpResponse.json({ containers: [initial] })),
    );

    renderProbe(fake);

    await waitFor(() => expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Running));
    await waitFor(() => {
      expect(fake.listenerCount('ContainerEventReceived')).toBe(1);
      expect(fake.listenerCount('ReceiveStackContainersInfo')).toBe(1);
    });

    act(() => {
      fake.emit(
        'ContainerEventReceived',
        {
          id: '00000000-0000-0000-0000-000000000300',
          platformId,
          containerId,
          name: '/demo-app-copy-demo-app-1',
          dockerImageId: 'image-id',
          created: 1,
          state: ContainerStateStatus.Exited,
          controlState: ResourceControlState.Idle,
          updated: 2,
          stack: 'different-compose-project',
          lastStats: null,
          ports: {},
          deploymentId: null,
          stackId,
          isSwarmTask: true,
          dockerNodeId: 'worker-1',
        } as ContainerView,
        'die',
      );
    });
    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Exited);
    expect(screen.getByTestId('swarm-task')).toHaveTextContent('true');
    expect(screen.getByTestId('docker-node')).toHaveTextContent('worker-1');

    act(() => {
      fake.emit(
        'ReceiveStackContainersInfo',
        [
          {
            ...initial,
            state: ContainerStateStatus.Running,
            containerStat: { cpuUsage: 42 },
          },
        ],
        stackId,
      );
    });

    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Exited);
    expect(screen.getByTestId('cpu')).toHaveTextContent('42');
    expect(screen.getByTestId('swarm-task')).toHaveTextContent('true');

    // Start/stop now arrives as a compact patch rather than a full Docker event.
    act(() => {
      fake.emit('ContainerStateChanged', [
        {
          id: 'database-id',
          containerId,
          dockerNodeId: 'worker-1',
          state: ContainerStateStatus.Running,
        },
      ]);
    });
    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Running);
    act(() => {
      fake.emit('ContainerStateChanged', [
        { id: 'other', containerId: 'another-container', state: ContainerStateStatus.Exited },
        { id: 'other-node', containerId, dockerNodeId: 'worker-2', state: ContainerStateStatus.Exited },
      ]);
      fake.emit('ReceiveStackContainersInfo', [{ ...initial, state: ContainerStateStatus.Exited }], stackId);
    });
    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Running);
  });

  it('retains complete runtime metadata from a realtime snapshot and does not resurrect destroyed containers', async () => {
    const fake = new FakeRealtimeConnection();
    server.use(http.get(`http://localhost/api/v1/stacks/${stackId}/data`, () => HttpResponse.json({ containers: [] })));
    renderProbe(fake);
    await waitFor(() => expect(fake.listenerCount('ReceiveStackContainersInfo')).toBe(1));

    const running = createContainer(ContainerStateStatus.Running);
    act(() => fake.emit('ReceiveStackContainersInfo', [running], stackId));
    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Running);
    act(() =>
      fake.emit('ContainerStateChanged', [
        {
          id: 'database-id',
          containerId,
          state: ContainerStateStatus.Exited,
        },
      ]),
    );
    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Exited);
    act(() => {
      fake.emit('ContainerEventReceived', { containerId, stackId }, 'destroy');
      fake.emit('ReceiveStackContainersInfo', [running], stackId);
    });
    expect(screen.getByTestId('state')).toBeEmptyDOMElement();
  });
});

const createContainer = (state: ContainerStateStatus): ContainerRuntimeView =>
  ({
    name: '/demo-app-copy-demo-app-1',
    image: 'example/demo-app:latest',
    id: containerId,
    imageId: 'image-id',
    state,
    controlState: ResourceControlState.Idle,
    created: 1,
    stack: 'demo-app-copy',
    containerStat: null,
    ports: {},
    deploymentId: null,
    stackId,
  }) as ContainerRuntimeView;
