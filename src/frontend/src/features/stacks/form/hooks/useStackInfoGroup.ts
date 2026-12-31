import { useCallback, useMemo, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { RealtimeConnection } from '@/lib/realtime-connection';
import { ContainerRuntimeView, PlatformStatus } from '@/api/generated/api.types';
import { useDockerDaemonGroup, ContainerEvent } from '@/features/platforms/hooks/useDockerDaemonGroup';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { useCollectionStructuralSharing } from '@/hooks/useQueryReconciliation';
import { usePlatformContext } from '@/lib/context/app-context';
import { useRead } from '@/lib/hooks';
import { canShowCachedResource, requestErrorMessage } from '@/lib/request-error';
import { normalizeDockerId } from '@/lib/utils';
import type { ContainerStatePatch } from '@/features/docker-resources/containers/hooks/container-order';

export const useStackInfoGroup = (stackId?: string, platformId?: string) => {
  const groupName = `stack-info:${stackId}`;
  const structuralSharing = useCollectionStructuralSharing(groupName);
  const { data, isLoading, error: readError } = useRead('getContainersData', { stackId }, { structuralSharing });
  const client = useQueryClient();
  const key = useMemo(() => ['getContainersData', { stackId }], [stackId]);
  const baseline = useCallback(
    () => client.getQueryData<{ data: { containers: ContainerRuntimeView[] } }>(key)?.data.containers ?? [],
    [client, key],
  );
  const { currentPlatform } = usePlatformContext();

  const containerData = useMemo(() => data?.data?.containers ?? [], [data?.data?.containers]);
  const [liveContainers, setLiveContainers] = useState<Record<string, Partial<ContainerRuntimeView>>>({});
  const [removedContainerIds, setRemovedContainerIds] = useState<Set<string>>(() => new Set());

  const containersInfo = useMemo(() => {
    const merged = new Map<string, ContainerRuntimeView>();

    containerData.forEach((container) => {
      const id = normalizeDockerId(container.id);
      if (!id) return;
      if (removedContainerIds.has(id)) return;

      const patch = liveContainers[id];
      merged.set(id, {
        ...container,
        ...patch,
        ...(patch?.state !== undefined && patch.state !== container.state && { health: null }),
      });
    });

    Object.entries(liveContainers).forEach(([id, container]) => {
      if (!merged.has(id) && container.id && !removedContainerIds.has(id)) {
        merged.set(id, container as ContainerRuntimeView);
      }
    });

    return Array.from(merged.values());
  }, [containerData, liveContainers, removedContainerIds]);

  const mergeContainers = useCallback((containers: Partial<ContainerRuntimeView>[]) => {
    setLiveContainers((current) => {
      const next = { ...current };

      containers.forEach((container) => {
        const id = normalizeDockerId(container.id);
        if (!id) return;

        next[id] = {
          ...next[id],
          ...container,
        };
      });

      return next;
    });

    setRemovedContainerIds((current) => {
      const next = new Set(current);
      containers.forEach((container) => {
        const id = normalizeDockerId(container.id);
        if (id) next.delete(id);
      });
      return next;
    });
  }, []);

  const onContainerEvent = useCallback(
    (event: ContainerEvent) => {
      if (
        !stackId ||
        event.container.stackId !== stackId ||
        (platformId && event.container.platformId && event.container.platformId !== platformId)
      )
        return;

      const id = normalizeDockerId(event.container.containerId);
      if (!id) return;

      if (event.eventType === 'destroy') {
        setLiveContainers((current) => {
          const next = { ...current };
          delete next[id];
          return next;
        });
        setRemovedContainerIds((current) => {
          const next = new Set(current);
          next.add(id);
          return next;
        });
        return;
      }

      mergeContainers([
        {
          id: event.container.containerId,
          name: event.container.name,
          imageId: event.container.dockerImageId,
          image: event.container.imageView?.name ?? '',
          state: event.container.state,
          created: event.container.created as number,
          stack: event.container.stack,
          containerStat: event.container.lastStats ?? undefined,
          ports: event.container.ports,
          controlState: event.container.controlState,
          stackId: event.container.stackId,
          isSwarmTask: event.container.isSwarmTask,
          dockerNodeId: event.container.dockerNodeId,
        },
      ]);
    },
    [mergeContainers, stackId, platformId],
  );

  const onContainerStateChange = useCallback(
    (patches: ContainerStatePatch[]) => {
      const members = new Map(baseline().map((container) => [normalizeDockerId(container.id), container]));
      setLiveContainers((current) => {
        let next = current;
        for (const patch of patches) {
          const id = normalizeDockerId(patch.containerId);
          if (!id) continue;
          const known = next[id]?.id ? next[id] : members.get(id);
          if (!known || (patch.dockerNodeId ?? null) !== (next[id]?.dockerNodeId ?? known.dockerNodeId ?? null))
            continue;
          if (
            (patch.state === undefined || patch.state === (next[id]?.state ?? known.state)) &&
            (patch.controlState === undefined || patch.controlState === (next[id]?.controlState ?? known.controlState))
          ) {
            continue;
          }
          if (next === current) next = { ...current };
          next[id] = {
            ...next[id],
            ...(patch.state !== undefined ? { state: patch.state } : {}),
            ...(patch.controlState !== undefined ? { controlState: patch.controlState } : {}),
          };
        }
        return next;
      });
    },
    [baseline],
  );

  useDockerDaemonGroup(platformId, { onContainerEvent, onContainerStateChange });

  const handleStackContainersInfoUpdated = useCallback(
    (containers: ContainerRuntimeView[], owner: string) => {
      if (owner !== stackId || !Array.isArray(containers)) return;
      // This is the complete authorized membership, including an empty Stack.
      // Keep newer lifecycle patches for surviving members only.
      void client.cancelQueries({ queryKey: key, exact: true });
      client.setQueryData(key, { data: { containers } });
      setLiveContainers((current) => {
        const next: typeof current = {};
        for (const container of containers) {
          const id = normalizeDockerId(container.id);
          if (!id) continue;
          const patch = current[id];
          if (!patch) continue;
          const { state, controlState, dockerNodeId, isSwarmTask } = patch;
          if (dockerNodeId && container.dockerNodeId && dockerNodeId !== container.dockerNodeId) continue;
          // Retire each patch once the snapshot confirms it.
          const lifecycle: Partial<ContainerRuntimeView> = {};
          if (state !== undefined && state !== container.state) lifecycle.state = state;
          if (controlState !== undefined && controlState !== container.controlState)
            lifecycle.controlState = controlState;
          if (dockerNodeId && !container.dockerNodeId) {
            lifecycle.dockerNodeId = dockerNodeId;
            lifecycle.isSwarmTask = isSwarmTask;
          }
          if (Object.keys(lifecycle).length) next[id] = lifecycle;
        }
        return next;
      });
    },
    [client, key, stackId],
  );

  const handleStackContainerStats = useCallback(
    (patches: Pick<ContainerRuntimeView, 'id' | 'containerStat'>[], owner: string) => {
      if (owner !== stackId) return;
      const known = new Set(baseline().map((container) => normalizeDockerId(container.id)));
      setLiveContainers((current) => {
        let next = current;
        for (const patch of patches) {
          const id = normalizeDockerId(patch.id);
          if (!id || (!next[id]?.id && !known.has(id))) continue;
          if (next === current) next = { ...current };
          next[id] = { ...next[id], containerStat: patch.containerStat };
        }
        return next;
      });
    },
    [baseline, stackId],
  );

  const setupEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      // A reconnect starts a new baseline. Old lifecycle events no longer win.
      setLiveContainers({});
      setRemovedContainerIds(new Set());
      hubConnection.on('ReceiveStackContainersInfo', handleStackContainersInfoUpdated);
      hubConnection.on('ReceiveStackContainerStats', handleStackContainerStats);
    },
    [handleStackContainersInfoUpdated, handleStackContainerStats],
  );

  const removeEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.off('ReceiveStackContainersInfo', handleStackContainersInfoUpdated);
      hubConnection.off('ReceiveStackContainerStats', handleStackContainerStats);
    },
    [handleStackContainersInfoUpdated, handleStackContainerStats],
  );

  const { isLoading: isStreamLoading, isConnected } = useRealtimeGroup({
    groupName,
    setupEventListeners,
    removeEventListeners,
    skip: !stackId,
  });

  // A fallback GET replaces the previous session's events even when the
  // returned containers are identical to the last HTTP response.
  const [last, setLast] = useState({ groupName, data });
  if (last.groupName !== groupName || last.data !== data) {
    if (last.groupName !== groupName || (!isConnected && last.data && data)) {
      setLiveContainers({});
      setRemovedContainerIds(new Set());
    }
    setLast({ groupName, data });
  }

  const denied = !canShowCachedResource(readError);
  const error =
    readError && (denied || !data)
      ? requestErrorMessage(readError)
      : currentPlatform?.status != null && currentPlatform.status !== PlatformStatus.Online
        ? 'Platform is disconnected or unavailable.'
        : undefined;
  return {
    containersInfo: denied ? [] : containersInfo,
    isLoading: isLoading || isStreamLoading,
    error,
  };
};
