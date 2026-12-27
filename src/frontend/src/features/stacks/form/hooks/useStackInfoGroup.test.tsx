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

function StackContainersProbe({ host }: { host: boolean }) {
  const { containersInfo } = useStackInfoGroup(stackId, platformId, host);
  const container = containersInfo[0];

  return (
    <>
      <span data-testid="state">{container?.state}</span>
      <span data-testid="control-state">{container?.controlState}</span>
      <span data-testid="cpu">{container?.containerStat?.cpuUsage ?? '-'}</span>
      <span data-testid="swarm-task">{String(container?.isSwarmTask ?? false)}</span>
      <span data-testid="docker-node">{container?.dockerNodeId ?? '-'}</span>
      <span data-testid="count">{containersInfo.length}</span>
    </>
  );
}

function renderProbe(fake: FakeRealtimeConnection, host = false) {
  return renderCitadel(
    <PlatformContext.Provider
      value={{
        isLoading: false,
        currentPlatform: undefined,
      }}>
      <StackContainersProbe host={host} />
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
  it('replaces the full Host set without reviving prior IDs through prefixes or stale statistics', async () => {
    const fake = new FakeRealtimeConnection();
    const first = { ...createContainer(ContainerStateStatus.Running), platformId, id: 'a'.repeat(64) };
    const next = { ...first, id: 'a'.repeat(63) + 'b', state: ContainerStateStatus.Exited };
    server.use(
      http.get(`http://localhost/api/v1/stacks/${stackId}/data`, () => HttpResponse.json({ containers: [first] })),
    );
    renderProbe(fake, true);
    await waitFor(() => expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Running));
    await waitFor(() => expect(fake.listenerCount('ReceiveStackContainersInfo')).toBe(1));
    act(() => fake.emit('ReceiveStackContainersInfo', [next, { ...first, stackId: null }]));
    act(() => fake.emit('ReceiveStackContainerStats', [{ id: first.id, containerStat: { cpuUsage: 99 } }]));
    expect(screen.getByTestId('count')).toHaveTextContent('1');
    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Exited);
    expect(screen.getByTestId('cpu')).toHaveTextContent('-');
    act(() => fake.reconnecting());
    await waitFor(() => expect(screen.getByTestId('count')).toHaveTextContent('0'));
    act(() => fake.reconnected());
    await waitFor(() => expect(fake.listenerCount('ReceiveStackContainersInfo')).toBe(1));
    act(() => fake.emit('ReceiveStackContainerStats', [{ id: next.id, containerStat: { cpuUsage: 42 } }]));
    expect(screen.getByTestId('count')).toHaveTextContent('0');
    act(() => fake.emit('ReceiveStackContainersInfo', [next]));
    await waitFor(() => expect(screen.getByTestId('count')).toHaveTextContent('1'));
    act(() => {
      fake.emit('ReceiveStackContainersInfo', []);
      fake.emit('ReceiveStackContainerStats', [{ id: next.id, containerStat: { cpuUsage: 42 } }]);
    });
    expect(screen.getByTestId('count')).toHaveTextContent('0');
  });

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
      fake.emit('ReceiveStackContainerStats', [
        { id: containerId, containerStat: { cpuUsage: 23 } },
        { id: 'unknown', containerStat: { cpuUsage: 99 } },
      ]),
    );
    expect(screen.getByTestId('cpu')).toHaveTextContent('23');
    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Exited);
    expect(screen.getByTestId('count')).toHaveTextContent('1');
    act(() => {
      fake.emit('ContainerEventReceived', { containerId, stackId }, 'destroy');
      fake.emit('ReceiveStackContainerStats', [{ id: containerId, containerStat: { cpuUsage: 42 } }]);
    });
    expect(screen.getByTestId('count')).toHaveTextContent('0');
    view.unmount();
    expect(fake.listenerCount('ReceiveStackContainerStats')).toBe(0);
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

    act(() => fake.emit('ReceiveStackContainerStats', [{ id: containerId, containerStat: { cpuUsage: 23 } }]));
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
      fake.emit('ReceiveStackContainerStats', [
        { id: containerId, containerStat: { cpuUsage: 42 } },
        { id: 'unknown', containerStat: { cpuUsage: 99 } },
      ]),
    );
    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Exited);
    expect(screen.getByTestId('control-state')).toHaveTextContent(ResourceControlState.Processing);
    expect(screen.getByTestId('cpu')).toHaveTextContent('42');
    expect(screen.getByTestId('count')).toHaveTextContent('1');
    act(() => fake.emit('ContainerEventReceived', { containerId, stackId }, 'destroy'));
    act(() => fake.emit('ReceiveStackContainerStats', [{ id: containerId, containerStat: { cpuUsage: 99 } }]));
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
      fake.emit('ReceiveStackContainersInfo', [
        {
          ...initial,
          state: ContainerStateStatus.Running,
          containerStat: { cpuUsage: 42 },
        },
      ]);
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
      fake.emit('ReceiveStackContainersInfo', [{ ...initial, state: ContainerStateStatus.Exited }]);
    });
    expect(screen.getByTestId('state')).toHaveTextContent(ContainerStateStatus.Running);
  });

  it('retains complete runtime metadata from a realtime snapshot and does not resurrect destroyed containers', async () => {
    const fake = new FakeRealtimeConnection();
    server.use(http.get(`http://localhost/api/v1/stacks/${stackId}/data`, () => HttpResponse.json({ containers: [] })));
    renderProbe(fake);
    await waitFor(() => expect(fake.listenerCount('ReceiveStackContainersInfo')).toBe(1));

    const running = createContainer(ContainerStateStatus.Running);
    act(() => fake.emit('ReceiveStackContainersInfo', [running]));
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
      fake.emit('ReceiveStackContainersInfo', [running]);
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
