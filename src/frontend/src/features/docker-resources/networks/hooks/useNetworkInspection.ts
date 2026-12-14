import { useCallback, useEffect, useRef } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { NetworkView } from '@/api/generated/api.types';
import { useRead } from '@/lib/hooks';
import { hasCapability } from '@/lib/resource-capabilities';
import { useDockerDaemonGroup } from '@/features/platforms/hooks/useDockerDaemonGroup';

function networkUsageKey(network: NetworkView) {
  // A short ID can start or stop matching while another owner still blocks
  // deletion. Compare saved relationships, ignoring unrelated endpoint updates.
  return JSON.stringify([
    network.canRemoveOrphan,
    network.usage?.entries
      .filter((entry) => entry.relationship === 'SavedReference')
      .map((entry) => [entry.workloadKind, entry.workloadId, entry.reference]),
  ]);
}

// Mounted only while a single details panel is open. Daemon notifications
// coalesce into one selected-network inspection, with no polling or row fan-out.
export function useNetworkInspection(network: NetworkView, platformId?: string) {
  const client = useQueryClient();
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const canRead = !!platformId && hasCapability(network, 'canRead');
  const usageKey = networkUsageKey(network);
  const query = useRead(
    'inspectNetwork',
    {
      platformId,
      networkId: network.id,
      query: { dockerNodeId: network.dockerNodeId ?? undefined },
    },
    {
      enabled: canRead,
      staleTime: 30_000,
      // The list may have received a correction while the sheet was closed.
      refetchOnMount: ({ state }) => (state.data && networkUsageKey(state.data.data) !== usageKey ? 'always' : true),
    },
  );
  const invalidate = useCallback(() => {
    if (timer.current || !canRead) return;
    timer.current = setTimeout(() => {
      timer.current = undefined;
      void client.invalidateQueries({
        queryKey: [
          'inspectNetwork',
          {
            platformId,
            networkId: network.id,
            query: { dockerNodeId: network.dockerNodeId ?? undefined },
          },
        ],
        exact: true,
      });
    }, 250);
  }, [client, platformId, network.id, network.dockerNodeId, canRead]);
  useEffect(
    () => () => {
      clearTimeout(timer.current);
      timer.current = undefined;
    },
    [invalidate],
  );
  const previousUsage = useRef(usageKey);
  useEffect(() => {
    if (previousUsage.current !== usageKey) invalidate();
    previousUsage.current = usageKey;
  }, [invalidate, usageKey]);
  useDockerDaemonGroup(canRead ? platformId : undefined, {
    onContainerStateChange: (patches) => {
      const entries = query.data?.data?.usage?.entries ?? network.usage?.entries ?? [];
      if (patches.some((patch) => patch.state !== undefined && entries.some((entry) => entry.containerId === patch.id)))
        invalidate();
    },
    onContainerEvent: ({ container }) => {
      const entries = query.data?.data?.usage?.entries ?? network.usage?.entries ?? [];
      if (entries.some((entry) => entry.containerId === container.id)) invalidate();
    },
    onNetworkUsageChanged: (id) => {
      if (id === platformId) invalidate();
    },
    onSwarmInventoryUpdated: (snapshot) => {
      if (snapshot.platformId === platformId) invalidate();
    },
    onNetworkEvent: (event) => {
      if (!network.dockerNodeId && (event.actorId === network.id || event.network?.id === network.id)) invalidate();
    },
    onSwarmNodeLocalResourcesUpdated: (snapshot) => {
      if (network.dockerNodeId && snapshot.platformId === platformId && snapshot.networks) invalidate();
    },
    onSwarmNodeAgentCoverageChanged: (id) => {
      if (id === platformId) invalidate();
    },
  });
  return query;
}
