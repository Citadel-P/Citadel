import { useEffect, useState, useCallback, useRef } from 'react';
import type { NetworkView } from '@/api/generated/api.types';
import {
  useDockerDaemonGroup,
  NetworkEvent,
  SwarmNodeLocalResourcesUpdate,
} from '@/features/platforms/hooks/useDockerDaemonGroup';
import { useRead } from '@/lib/hooks';

// A one-network event cannot resolve an exact name against another row's
// short Docker ID. Only those collisions need a fresh list from the daemon.
function matchesShortId(id: string, name: string) {
  return id.length === 64 && !!name && name.length < 64 && id.startsWith(name);
}

function overlapsShortId(changed: NetworkView, others: NetworkView[]) {
  if (changed.scope !== 'local' || changed.dockerNodeId) return false;
  return others.some(
    (other) =>
      other.scope === 'local' &&
      !other.dockerNodeId &&
      other.id !== changed.id &&
      (matchesShortId(other.id, changed.name) || matchesShortId(changed.id, other.name)),
  );
}

export const useNetworksGroup = (platformId?: string, refreshUsage = false) => {
  const { data, isLoading, error, refetch, isFetching, dataUpdatedAt } = useRead('listNetworks', { platformId });
  const [scoped, setScoped] = useState({ platformId, value: data?.data, recheckUsage: 0 });
  const networks = scoped.platformId === platformId ? scoped.value : data?.data;
  const lastDataRef = useRef({ platformId, value: data?.data, dataUpdatedAt });
  const nodeSnapshotRef = useRef<SwarmNodeLocalResourcesUpdate>(undefined);
  const requestSnapshot = useRef<SwarmNodeLocalResourcesUpdate>(undefined);
  const fetching = useRef(false);
  const capabilities = data?.data.capabilities;

  // A pre-request realtime snapshot must not mask a newer HTTP response. Keep
  // only snapshots received during that request, which may be ahead of its read.
  useEffect(() => {
    if (isFetching && !fetching.current) requestSnapshot.current = nodeSnapshotRef.current;
    fetching.current = isFetching;
  }, [isFetching]);

  useEffect(() => {
    if (nodeSnapshotRef.current?.platformId !== platformId) nodeSnapshotRef.current = undefined;
    if (
      data?.data &&
      (data.data !== lastDataRef.current.value ||
        dataUpdatedAt !== lastDataRef.current.dataUpdatedAt ||
        platformId !== lastDataRef.current.platformId)
    ) {
      lastDataRef.current = { platformId, value: data.data, dataUpdatedAt };
      const snapshot =
        nodeSnapshotRef.current?.platformId === platformId && nodeSnapshotRef.current !== requestSnapshot.current
          ? nodeSnapshotRef.current
          : undefined;
      if (!snapshot) nodeSnapshotRef.current = undefined;
      const clusterNetworks = snapshot ? data.data.networks.filter((network) => !network.dockerNodeId) : [];
      setScoped({
        platformId,
        value: snapshot ? { ...data.data, networks: [...clusterNetworks, ...(snapshot.networks ?? [])] } : data.data,
        recheckUsage: 0,
      });
    }
  }, [data?.data, dataUpdatedAt, platformId]);

  const onNetworkEvent = useCallback(
    (event: NetworkEvent) => {
      setScoped((current) => {
        if (current.platformId !== platformId || !current.value) return current;
        const { network, eventType, actorId } = event;
        const rows = current.value.networks;
        const index = rows.findIndex((n) => n.id === actorId && !n.dockerNodeId);
        const changed = eventType === 'destroy' ? rows[index] : network;
        if (!changed || (eventType !== 'create' && eventType !== 'destroy')) return current;
        const next = [...rows];
        if (eventType === 'destroy') next.splice(index, 1);
        else if (index === -1) next.unshift(network);
        else next[index] = network;

        return {
          platformId,
          value: { ...current.value, networks: next },
          recheckUsage: overlapsShortId(changed, rows) ? current.recheckUsage + 1 : current.recheckUsage,
        };
      });
    },
    [platformId],
  );

  const onSwarmNodeLocalResourcesUpdated = useCallback(
    (snapshot: SwarmNodeLocalResourcesUpdate) => {
      if (snapshot.platformId !== platformId || !snapshot.networks) return;
      const values = snapshot.networks;
      nodeSnapshotRef.current = snapshot;
      setScoped((current) => {
        if (current.platformId !== platformId || !current.value) return current;
        const clusterNetworks = current.value.networks.filter((network) => !network.dockerNodeId);
        return { ...current, value: { ...current.value, networks: [...clusterNetworks, ...values] } };
      });
    },
    [platformId],
  );

  // A workload map depends on relationships across networks. Refresh one shared
  // list on invalidation, never inspect every network/container in the graph.
  const refreshTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const refresh = useCallback(
    (force = false) => {
      if ((!refreshUsage && !force) || refreshTimer.current) return;
      refreshTimer.current = setTimeout(() => {
        refreshTimer.current = undefined;
        void refetch();
      }, 250);
    },
    [refreshUsage, refetch],
  );
  useEffect(
    () => () => {
      clearTimeout(refreshTimer.current);
      refreshTimer.current = undefined;
    },
    [platformId, refresh],
  );

  useEffect(() => {
    if (scoped.platformId === platformId && scoped.recheckUsage) refresh(true);
  }, [platformId, scoped.recheckUsage, scoped.platformId, refresh]);

  useDockerDaemonGroup(platformId, {
    onNetworkEvent: (event) => {
      onNetworkEvent(event);
      refresh();
    },
    onSwarmNodeLocalResourcesUpdated,
    onNetworkUsageChanged: (id) => {
      if (id === platformId) refresh();
    },
    onSwarmInventoryUpdated: (snapshot) => {
      if (snapshot.platformId === platformId) refresh();
    },
    onSwarmNodeAgentCoverageChanged: (id) => {
      if (id === platformId) refresh();
    },
    onContainerStateChange: (patches) => {
      if (
        patches.some(
          (patch) =>
            patch.state !== undefined &&
            networks?.networks.some((network) =>
              network.usage?.entries.some((entry) => entry.containerId === patch.id),
            ),
        )
      )
        refresh();
    },
  });

  return { error, refetch, isFetching, networks, isLoading, capabilities };
};
