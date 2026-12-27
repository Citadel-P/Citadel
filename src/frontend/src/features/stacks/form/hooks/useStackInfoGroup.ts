import { useCallback, useMemo, useState } from 'react';
import { RealtimeConnection } from '@/lib/realtime-connection';
import { ContainerRuntimeView, PlatformStatus, ProblemDetails } from '@/api/generated/api.types';
import { useDockerDaemonGroup, ContainerEvent } from '@/features/platforms/hooks/useDockerDaemonGroup';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { usePlatformContext } from '@/lib/context/app-context';
import { useRead } from '@/lib/hooks';
import { normalizeDockerId } from '@/lib/utils';
import type { ContainerStatePatch } from '@/features/docker-resources/containers/hooks/container-order';

export const useStackInfoGroup = (stackId?: string, platformId?: string, host = false) => {
  const { data, isLoading, isFetchedAfterMount, isError } = useRead(
    'getContainersData',
    { stackId },
    host ? { gcTime: 0, refetchOnMount: 'always' } : undefined,
  );
  // Host snapshots are complete authorized sets. A daemon event, a stats
  // patch or a stale HTTP response cannot add a container back to the set.
  const [snapshot, setSnapshot] = useState<ContainerRuntimeView[]>();
  const initialMembers = useMemo(() => {
    if (!host || !isFetchedAfterMount || isError) return [];
    return data?.data?.containers ?? [];
  }, [host, isFetchedAfterMount, isError, data]);
  const members = useMemo(() => {
    if (!host || isError) return [];
    return (snapshot ?? initialMembers).filter(
      (c) => c.stackId === stackId && c.platformId === platformId && /^[a-f0-9]{64}$/.test(c.id),
    );
  }, [host, isError, initialMembers, snapshot, stackId, platformId]);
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

      merged.set(id, {
        ...container,
        ...liveContainers[id],
      });
    });

    Object.entries(liveContainers).forEach(([id, container]) => {
      if (!merged.has(id) && container.id && !removedContainerIds.has(id)) {
        merged.set(id, container as ContainerRuntimeView);
      }
    });

    return Array.from(merged.values());
  }, [containerData, liveContainers, removedContainerIds]);

  const error = useMemo(() => {
    if (currentPlatform?.status === PlatformStatus.Offline) {
      return {
        error: {
          detail: 'Platform is disconnected or unavailable.',
          status: 404,
          title: 'Not Found',
        } as ProblemDetails,
      };
    }

    return undefined;
  }, [currentPlatform?.status]);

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

  const mergeContainerStats = useCallback((containers: ContainerRuntimeView[]) => {
    setLiveContainers((current) => {
      const next = { ...current };

      containers.forEach((container) => {
        const id = normalizeDockerId(container.id);
        if (!id) return;

        next[id] = {
          ...container,
          ...next[id],
          containerStat: container.containerStat,
        };
      });

      return next;
    });
  }, []);

  const onContainerEvent = useCallback(
    (event: ContainerEvent) => {
      if (!stackId || event.container.stackId !== stackId) return;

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
    [mergeContainers, stackId],
  );

  const onContainerStateChange = useCallback(
    (patches: ContainerStatePatch[]) => {
      setLiveContainers((current) => {
        let next = current;
        for (const patch of patches) {
          const id = normalizeDockerId(patch.containerId);
          if (!id) continue;
          const known = next[id] ?? containerData.find((container) => normalizeDockerId(container.id) === id);
          if (!known || (patch.dockerNodeId ?? null) !== (known.dockerNodeId ?? null)) continue;
          if (
            (patch.state === undefined || patch.state === known.state) &&
            (patch.controlState === undefined || patch.controlState === known.controlState)
          ) {
            continue;
          }
          if (next === current) next = { ...current };
          next[id] = {
            ...known,
            ...next[id],
            ...(patch.state !== undefined ? { state: patch.state } : {}),
            ...(patch.controlState !== undefined ? { controlState: patch.controlState } : {}),
          };
        }
        return next;
      });
    },
    [containerData],
  );

  useDockerDaemonGroup(host ? undefined : platformId, { onContainerEvent, onContainerStateChange });

  const handleStackContainersInfoUpdated = useCallback(
    (payload: ContainerRuntimeView[] | { containers?: ContainerRuntimeView[] }) => {
      const containers = Array.isArray(payload) ? payload : (payload.containers ?? []);
      if (host) setSnapshot(containers);
      else mergeContainerStats(containers);
    },
    [host, mergeContainerStats],
  );

  const handleStackContainerStats = useCallback(
    (patches: Pick<ContainerRuntimeView, 'id' | 'containerStat'>[]) => {
      if (host) {
        const stats = new Map(patches.map((patch) => [patch.id, patch.containerStat]));
        setSnapshot((current) =>
          (current ?? initialMembers).map((container) =>
            stats.has(container.id) ? { ...container, containerStat: stats.get(container.id) ?? null } : container,
          ),
        );
        return;
      }
      const baseline = new Map(containerData.map((container) => [normalizeDockerId(container.id), container]));
      setLiveContainers((current) => {
        let next = current;
        for (const patch of patches) {
          const id = normalizeDockerId(patch.id);
          if (!id || (!next[id] && !baseline.has(id))) continue;
          if (next === current) next = { ...current };
          next[id] = { ...baseline.get(id), ...next[id], containerStat: patch.containerStat };
        }
        return next;
      });
    },
    [containerData, host, initialMembers],
  );

  const setupEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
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
    groupName: `stack-info:${stackId}`,
    setupEventListeners,
    removeEventListeners,
    skip: !stackId,
  });

  // A new connection has to supply its own complete snapshot. Do not
  // reuse the old HTTP baseline, even if a stats patch arrives first.
  const [wasConnected, setWasConnected] = useState(false);
  if (wasConnected !== isConnected) {
    setWasConnected(isConnected);
    if (host && !isConnected) setSnapshot([]);
  }
  return {
    containersInfo: host ? (isConnected ? members : []) : containersInfo,
    isLoading: isLoading || isStreamLoading,
    error,
  };
};
