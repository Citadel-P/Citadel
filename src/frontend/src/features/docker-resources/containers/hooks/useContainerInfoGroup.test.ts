import { act, renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import {
  ContainerRuntimeView,
  ContainerHealthStatus,
  ContainerStateStatus,
  ContainerSystemRole,
  ContainerView,
  ResourceControlState,
} from '@/api/generated/api.types';
import { mergeContainerRuntimeUpdate, toContainerDetailsView, useContainerInfoGroup } from './useContainerInfoGroup';

const { useReadMock, useRealtimeGroupMock, daemonMock } = vi.hoisted(() => ({
  useReadMock: vi.fn(),
  daemonMock: vi.fn(),
  useRealtimeGroupMock: vi.fn(),
}));

vi.mock('@/lib/hooks', () => ({ useRead: useReadMock }));
vi.mock('@/lib/context/app-context', () => ({ usePlatformContext: () => ({ currentPlatform: undefined }) }));
vi.mock('@/features/platforms/hooks/useDockerDaemonGroup', () => ({ useDockerDaemonGroup: daemonMock }));
vi.mock('@/hooks/useRealtimeGroup', () => ({ useRealtimeGroup: useRealtimeGroupMock }));

beforeEach(() => {
  useReadMock.mockReset();
  useRealtimeGroupMock.mockReset();
  useReadMock.mockReturnValue({ data: undefined, isLoading: false });
});

describe('mergeContainerRuntimeUpdate', () => {
  const runtimeUpdate: ContainerRuntimeView = {
    id: 'ea5f935b4706',
    platformId: 'platform-1',
    created: 0,
    stack: null,
    ports: {},
    name: '/nginx',
    image: 'nginx:latest',
    imageId: 'sha256:nginx',
    state: ContainerStateStatus.Running,
    controlState: ResourceControlState.Idle,
    isSystem: false,
    systemRole: null,
    hasCitadelOwnershipLabels: false,
    isSwarmTask: true,
    dockerNodeId: 'worker-node',
    deploymentId: null,
    stackId: null,
    capabilities: null,
    containerStat: {
      containerId: 'container-1',
      created: 0,
      cpuUsage: 2,
      memoryActive: 1024,
      memoryCache: 0,
      memoryLimit: 4096,
      rxBytes: 10,
      txBytes: 20,
    },
  };

  it('preserves deployment ownership when runtime stats contain null ownership', () => {
    const deploymentId = '019faff7-7f5b-7e8d-9cd6-4bd5efb3cc80';
    const result = mergeContainerRuntimeUpdate({ deploymentId }, runtimeUpdate);

    expect(result.deploymentId).toBe(deploymentId);
    expect(result).not.toHaveProperty('stackId');
    expect(result.state).toBe(ContainerStateStatus.Running);
    expect(result.containerStat).toBe(runtimeUpdate.containerStat);
  });

  it('clears initial stale flags only when realtime supplies an authoritative health projection', () => {
    const current = {
      state: ContainerStateStatus.Running,
      projectionStaleSince: 123,
      projectionStaleReason: 'Disconnected',
    };
    expect(mergeContainerRuntimeUpdate(current, runtimeUpdate).projectionStaleSince).toBe(123);
    const health = { status: ContainerHealthStatus.Healthy, observedAt: Date.now(), reason: 'Passing' };
    expect(mergeContainerRuntimeUpdate(current, { ...runtimeUpdate, health })).toMatchObject({
      health,
      projectionStaleSince: null,
      projectionStaleReason: null,
    });
  });

  it('preserves system classification and operation state', () => {
    const result = mergeContainerRuntimeUpdate(
      {
        controlState: ResourceControlState.Processing,
        isSystem: true,
        systemRole: ContainerSystemRole.Agent,
      },
      runtimeUpdate,
    );

    expect(result.controlState).toBe(ResourceControlState.Processing);
    expect(result.isSystem).toBe(true);
    expect(result.systemRole).toBe(ContainerSystemRole.Agent);
    expect(result).not.toHaveProperty('deploymentId');
  });
  it('replaces backup coverage from realtime and keeps it through partial runtime updates', () => {
    const before = {
      platformId: 'p',
      volumes: [],
      policies: [],
      warnings: [],
      reasons: [],
      unavailable: false,
      canConfigure: false,
      hasResourcePolicy: false,
    };
    const after = { ...before, unavailable: true };
    const current = { backupCoverage: before };
    const next = mergeContainerRuntimeUpdate(current, { ...runtimeUpdate, backupCoverage: after });
    expect(next.backupCoverage).toEqual(after);
    expect(mergeContainerRuntimeUpdate(next, runtimeUpdate).backupCoverage).toEqual(after);
  });
});

describe('toContainerDetailsView', () => {
  it('keeps the persisted resource id separate from the Docker container id', () => {
    const details = toContainerDetailsView({
      id: '019f0000-0000-7000-8000-000000000001',
      platformId: '019f0000-0000-7000-8000-000000000002',
      containerId: 'ea5f935b4706',
      name: 'nginx',
      dockerImageId: 'nginx-image-id',
      created: 1,
      updated: 2,
      state: ContainerStateStatus.Running,
      controlState: ResourceControlState.Idle,
      stack: null,
      isSystem: false,
      systemRole: null,
      hasCitadelOwnershipLabels: false,
      isSwarmTask: true,
      dockerNodeId: 'worker-node',
      nodeHostname: 'worker',
      projectionObservedAt: 1,
      projectionStaleSince: null,
      projectionStaleReason: null,
      lastStats: null,
      ports: {},
      deploymentId: null,
      stackId: null,
      capabilities: null,
    } satisfies ContainerView);

    expect(details.resourceId).toBe('019f0000-0000-7000-8000-000000000001');
    expect(details.platformId).toBe('019f0000-0000-7000-8000-000000000002');
    expect(details.id).toBe('ea5f935b4706');
    expect(details.dockerNodeId).toBe('worker-node');
  });
});

describe('useContainerInfoGroup', () => {
  it('preserves a persisted container id when loading container details', () => {
    const persistedId = '019fed15-5340-7000-8000-000000000001';

    renderHook(() => useContainerInfoGroup(persistedId, '019f0000-0000-7000-8000-000000000002'));

    expect(useReadMock).toHaveBeenCalledWith('getContainer', { id: persistedId });
  });
});

it('hides destroyed details until a fresh read and ignores unrelated removal events', () => {
  const container = {
    id: '019f0000-0000-7000-8000-000000000001',
    platformId: 'platform',
    dockerNodeId: 'node',
    containerId: 'docker-id',
    state: ContainerStateStatus.Running,
  };
  const query = { data: { data: container }, dataUpdatedAt: 1, refetch: vi.fn() };
  useReadMock.mockReturnValue(query);
  const { result, rerender } = renderHook(() => useContainerInfoGroup(container.id, 'platform'));
  const { onContainerEvent, onContainerStateChange } = daemonMock.mock.lastCall![1];
  act(() => {
    onContainerEvent({ container: { ...container, state: ContainerStateStatus.Exited }, eventType: 'update' });
    onContainerEvent({ container: { ...container, id: 'replacement' }, eventType: 'destroy' });
    onContainerEvent({ container: { ...container, dockerNodeId: 'other' }, eventType: 'destroy' });
    onContainerStateChange([{ ...container, id: 'replacement' }]);
  });
  expect(result.current.containerInfo?.state).toBe(ContainerStateStatus.Exited);
  expect(query.refetch).not.toHaveBeenCalled();
  act(() => onContainerEvent({ container, eventType: 'destroy' }));
  expect(query.refetch).toHaveBeenCalledTimes(1);
  expect(result.current.containerInfo).toBeUndefined();
  expect(useRealtimeGroupMock.mock.lastCall![0].skip).toBe(true);
  act(() => daemonMock.mock.lastCall![1].onContainerEvent({ container, eventType: 'destroy' }));
  expect(query.refetch).toHaveBeenCalledTimes(1);
  useReadMock.mockReturnValue({ ...query, dataUpdatedAt: 2 });
  rerender();
  expect(result.current.containerInfo?.state).toBe(ContainerStateStatus.Running);
});

it('merges detail patches without clearing metadata or accepting another resource', () => {
  const resourceId = '019f0000-0000-7000-8000-000000000001';
  useReadMock.mockReturnValue({
    data: {
      data: {
        id: resourceId,
        containerId: 'docker-id',
        platformId: 'platform',
        name: 'nginx',
        state: ContainerStateStatus.Running,
        health: { status: 'Healthy', observedAt: Date.now(), reason: 'Passing' },
        ports: { '80': '8080' },
        controlState: ResourceControlState.Processing,
      },
    },
    isLoading: false,
  });
  const { result } = renderHook(() => useContainerInfoGroup(resourceId, 'platform'));
  const handlers = new Map<string, (value: unknown) => void>();
  const hub = { on: (name: string, callback: (value: unknown) => void) => handlers.set(name, callback), off: vi.fn() };
  useRealtimeGroupMock.mock.lastCall![0].setupEventListeners(hub);
  act(() => handlers.get('ReceiveContainerInfoPatch')!({ resourceId: 'other', state: ContainerStateStatus.Exited }));
  expect(result.current.containerInfo?.state).toBe(ContainerStateStatus.Running);
  expect(result.current.containerInfo?.health?.status).toBe('Healthy');
  act(() => handlers.get('ReceiveContainerInfoPatch')!({ resourceId, state: ContainerStateStatus.Running }));
  expect(result.current.containerInfo?.health).toBeNull();
  act(() =>
    handlers.get('ReceiveContainerInfoPatch')!({
      resourceId,
      state: ContainerStateStatus.Exited,
      controlState: ResourceControlState.Idle,
    }),
  );
  expect(result.current.containerInfo).toMatchObject({
    name: 'nginx',
    state: ContainerStateStatus.Exited,
    health: null,
    controlState: ResourceControlState.Idle,
    ports: { '80': '8080' },
  });
  act(() =>
    handlers.get('ReceiveContainerInfoPatch')!({
      resourceId,
      containerStat: {
        containerId: 'container-1',
        created: 0,
        cpuUsage: 12,
      },
    }),
  );
  expect(result.current.containerInfo).toMatchObject({
    state: ContainerStateStatus.Exited,
    name: 'nginx',
    containerStat: {
      containerId: 'container-1',
      created: 0,
      cpuUsage: 12,
    },
  });
  useRealtimeGroupMock.mock.lastCall![0].removeEventListeners(hub);
  expect(hub.off).toHaveBeenCalledWith('ReceiveContainerInfoPatch', expect.any(Function));
});

it('switches identity and subscription and rejects late callbacks after navigation', () => {
  const a = '019f0000-0000-7000-8000-000000000001';
  const b = '019f0000-0000-7000-8000-000000000002';
  const view = (id: string) => ({
    data: {
      data: {
        id,
        platformId: 'platform',
        containerId: id === a ? 'docker-a' : 'docker-b',
        name: id === a ? 'A' : 'B',
        state: ContainerStateStatus.Running,
      },
    },
    isLoading: false,
  });
  useReadMock.mockReturnValue(view(a));
  const { result, rerender } = renderHook(({ id }) => useContainerInfoGroup(id, 'platform'), {
    initialProps: { id: a },
  });
  const handlers = new Map<string, (value: unknown) => void>();
  useRealtimeGroupMock.mock.lastCall![0].setupEventListeners({
    on: (name: string, callback: (value: unknown) => void) => handlers.set(name, callback),
    off: vi.fn(),
  });
  act(() => handlers.get('ReceiveContainerInfoPatch')!({ resourceId: a, state: ContainerStateStatus.Exited }));
  useReadMock.mockReturnValue(view(b));
  rerender({ id: b });
  expect.soft(result.current.containerInfo?.resourceId).toBe(b);
  expect.soft(result.current.containerInfo?.state).toBe(ContainerStateStatus.Running);
  expect.soft(useRealtimeGroupMock.mock.lastCall![0].groupName).toBe(`container-info:${b}`);
  // These callbacks still belong to the old subscription, including a full snapshot.
  act(() => {
    handlers.get('ReceiveContainerInfoPatch')!({ resourceId: a, state: ContainerStateStatus.Exited });
    handlers.get('ReceiveContainerInfo')!({ id: 'docker-a', state: ContainerStateStatus.Exited });
  });
  expect(result.current.containerInfo).toMatchObject({
    resourceId: b,
    id: 'docker-b',
    state: ContainerStateStatus.Running,
  });
});

it('rejects full snapshots for another node and resets live state across platforms sharing a Docker id', () => {
  const resourceId = '019f0000-0000-7000-8000-000000000003';
  const view = (platformId: string, dockerNodeId: string) => ({
    data: {
      data: {
        id: resourceId,
        platformId,
        dockerNodeId,
        containerId: 'same-docker-id',
        name: platformId,
        state: ContainerStateStatus.Running,
      },
    },
    isLoading: false,
  });
  useReadMock.mockReturnValue(view('first', 'node-a'));
  const { result, rerender } = renderHook(({ platform }) => useContainerInfoGroup(resourceId, platform), {
    initialProps: { platform: 'first' },
  });
  const handlers = new Map<string, (value: unknown) => void>();
  const hub = { on: (name: string, callback: (value: unknown) => void) => handlers.set(name, callback), off: vi.fn() };
  useRealtimeGroupMock.mock.lastCall![0].setupEventListeners(hub);
  act(() =>
    handlers.get('ReceiveContainerInfo')!({
      id: 'same-docker-id',
      dockerNodeId: 'node-b',
      state: ContainerStateStatus.Exited,
    }),
  );
  expect(result.current.containerInfo?.state).toBe(ContainerStateStatus.Running);
  act(() => handlers.get('ReceiveContainerInfoPatch')!({ resourceId, state: ContainerStateStatus.Exited }));
  const oldPatch = handlers.get('ReceiveContainerInfoPatch')!;
  useReadMock.mockReturnValue(view('second', 'node-b'));
  rerender({ platform: 'second' });
  act(() => oldPatch({ resourceId, state: ContainerStateStatus.Exited }));
  expect(result.current.containerInfo).toMatchObject({
    platformId: 'second',
    dockerNodeId: 'node-b',
    state: ContainerStateStatus.Running,
  });
  useRealtimeGroupMock.mock.lastCall![0].setupEventListeners(hub);
  act(() =>
    handlers.get('ReceiveContainerInfo')!({
      id: 'same-docker-id',
      dockerNodeId: 'node-b',
      name: 'fresh snapshot',
      state: ContainerStateStatus.Exited,
    }),
  );
  expect(result.current.containerInfo).toMatchObject({
    platformId: 'second',
    name: 'fresh snapshot',
    state: ContainerStateStatus.Exited,
  });
});
