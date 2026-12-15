import { act, renderHook } from '@testing-library/react';
import type { NetworksResponse, NetworkView } from '@/api/generated/api.types';
import type { DockerDaemonListeners } from '@/features/platforms/hooks/useDockerDaemonGroup';
import { useNetworksGroup } from './useNetworksGroup';

const state = vi.hoisted(() => ({
  data: undefined as { data: NetworksResponse } | undefined,
  listeners: undefined as DockerDaemonListeners | undefined,
  refetch: vi.fn(),
  isFetching: false,
  dataUpdatedAt: 1,
}));
vi.mock('@/lib/hooks', () => ({
  useRead: () => ({
    data: state.data,
    refetch: state.refetch,
    isFetching: state.isFetching,
    dataUpdatedAt: state.dataUpdatedAt,
  }),
}));
vi.mock('@/features/platforms/hooks/useDockerDaemonGroup', () => ({
  useDockerDaemonGroup: (_: unknown, listeners: DockerDaemonListeners) => {
    state.listeners = listeners;
  },
}));
const response = (id: string) => ({
  data: {
    networks: [{ id, dockerNodeId: null } as NetworkView],
    capabilities: { canRead: true, canWrite: true, canExecute: true },
  },
});

const prefix = { id: 'db' + 'a'.repeat(62), name: 'counter_default', scope: 'local' } as NetworkView;
const named = { id: 'b'.repeat(64), name: 'db', scope: 'local' } as NetworkView;

it.each([
  { existing: prefix, incoming: named },
  { existing: named, incoming: prefix },
])('rechecks short-ID usage when $incoming.name arrives and db is removed', ({ existing, incoming }) => {
  vi.useFakeTimers();
  try {
    state.refetch.mockClear();
    state.data = response(existing.id);
    state.data.data.networks = [existing];
    const { result, rerender, unmount } = renderHook(() => useNetworksGroup('p'));
    act(() => {
      state.listeners?.onNetworkEvent?.({ network: incoming, eventType: 'create', actorId: incoming.id });
      state.listeners?.onNetworkEvent?.({ network: incoming, eventType: 'create', actorId: incoming.id });
    });
    act(() => vi.advanceTimersByTime(300));
    expect(state.refetch).toHaveBeenCalledTimes(1);
    state.data = response(prefix.id);
    state.data.data.networks = [{ ...prefix, canRemoveOrphan: true }, named];
    rerender();
    expect(result.current.networks?.networks[0].canRemoveOrphan).toBe(true);

    // Docker sends only the ID on removal. Use the previous row's name.
    act(() => state.listeners?.onNetworkEvent?.({ network: null!, eventType: 'destroy', actorId: named.id }));
    act(() => vi.advanceTimersByTime(300));
    expect(state.refetch).toHaveBeenCalledTimes(2);
    expect(result.current.networks?.networks.map((row) => row.id)).toEqual([prefix.id]);
    unmount();
  } finally {
    vi.useRealTimers();
  }
});

it('keeps ordinary patches local and ignores name matches on other nodes and Swarm', () => {
  vi.useFakeTimers();
  try {
    state.refetch.mockClear();
    state.data = response(prefix.id);
    state.data.data.networks = [prefix, { ...named, dockerNodeId: 'worker' }];
    const { result, unmount } = renderHook(() => useNetworksGroup('p'));
    act(() => {
      for (const network of [prefix, { ...named, scope: 'swarm' }, { ...named, name: 'shared' }]) {
        state.listeners?.onNetworkEvent?.({ network, eventType: 'create', actorId: network.id });
      }
    });
    act(() => vi.advanceTimersByTime(300));
    expect(state.refetch).not.toHaveBeenCalled();
    expect(result.current.networks?.networks.map((row) => row.name)).toEqual(['shared', 'counter_default', 'db']);
    unmount();
  } finally {
    vi.useRealTimers();
  }
});

it('coalesces usage changes for an open workload map and cancels refreshes on close', () => {
  vi.useFakeTimers();
  state.refetch.mockClear();
  state.data = response('network');
  const { unmount } = renderHook(() => useNetworksGroup('p', true));
  act(() => {
    state.listeners?.onNetworkUsageChanged?.('other-platform');
    vi.advanceTimersByTime(300);
  });
  expect(state.refetch).not.toHaveBeenCalled();
  act(() => {
    state.listeners?.onNetworkUsageChanged?.('p');
    state.listeners?.onNetworkUsageChanged?.('p');
    vi.advanceTimersByTime(300);
  });
  expect(state.refetch).toHaveBeenCalledTimes(1);
  act(() => state.listeners?.onNetworkUsageChanged?.('p'));
  unmount();
  act(() => vi.advanceTimersByTime(300));
  expect(state.refetch).toHaveBeenCalledTimes(1);
  vi.useRealTimers();
});

it('does not carry a previous platform’s node snapshot into another platform', () => {
  state.data = response('manager-a');
  const { result, rerender } = renderHook(({ platformId }) => useNetworksGroup(platformId), {
    initialProps: { platformId: 'a' },
  });
  act(() =>
    state.listeners?.onSwarmNodeLocalResourcesUpdated?.({
      platformId: 'a',
      networks: [{ id: 'worker-a', dockerNodeId: 'node-a' } as NetworkView],
    }),
  );
  expect(result.current.networks?.networks.map((network) => network.id)).toEqual(['manager-a', 'worker-a']);
  state.data = undefined;
  rerender({ platformId: 'b' });
  expect(result.current.networks).toBeUndefined();
  state.data = response('manager-b');
  rerender({ platformId: 'b' });
  expect(result.current.networks?.networks.map((network) => network.id)).toEqual(['manager-b']);
  act(() =>
    state.listeners?.onSwarmNodeLocalResourcesUpdated?.({
      platformId: 'a',
      networks: [{ id: 'late-a', dockerNodeId: 'node-a' } as NetworkView],
    }),
  );
  expect(result.current.networks?.networks.map((network) => network.id)).toEqual(['manager-b']);
  state.data = response('manager-a-new');
  rerender({ platformId: 'a' });
  expect(result.current.networks?.networks.map((network) => network.id)).toEqual(['manager-a-new']);
});

it('accepts fresh worker state from HTTP instead of retaining a pre-request snapshot', () => {
  state.isFetching = false;
  state.data = response('manager');
  const { result, rerender } = renderHook(() => useNetworksGroup('p', true));
  const worker = { id: 'worker-network', dockerNodeId: 'worker', inUse: true } as NetworkView;
  act(() => state.listeners?.onSwarmNodeLocalResourcesUpdated?.({ platformId: 'p', networks: [worker] }));
  state.isFetching = true;
  rerender();
  state.isFetching = false;
  state.data = {
    ...response('manager'),
    data: { ...response('manager').data, networks: [{ ...worker, inUse: false }] },
  };
  state.dataUpdatedAt++;
  rerender();
  expect(result.current.networks?.networks).toEqual([{ ...worker, inUse: false }]);
});

it('preserves worker observations received during an in-flight HTTP read', () => {
  state.isFetching = false;
  state.data = response('manager');
  const { result, rerender } = renderHook(() => useNetworksGroup('p', true));
  state.isFetching = true;
  rerender();
  const worker = { id: 'new-worker-network', dockerNodeId: 'worker' } as NetworkView;
  act(() => state.listeners?.onSwarmNodeLocalResourcesUpdated?.({ platformId: 'p', networks: [worker] }));
  state.isFetching = false;
  state.data = response('manager');
  state.dataUpdatedAt++;
  rerender();
  expect(result.current.networks?.networks.map((network) => network.id)).toEqual(['manager', 'new-worker-network']);
});
