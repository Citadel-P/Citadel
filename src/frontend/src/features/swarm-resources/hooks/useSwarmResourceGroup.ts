import { PlatformCapabilitiesView } from '@/api/generated/api.types';
import { SwarmInventoryUpdate, useDockerDaemonGroup } from '@/features/platforms/hooks/useDockerDaemonGroup';
import { useQueryClient } from '@tanstack/react-query';
import { useCallback } from 'react';
import { useNavigate } from 'react-router';

type QueryState<T> = { data?: { data?: T } };
type CachedResponse<T> = { data: T };
type LiveSwarmResource = { id: string; capabilities?: PlatformCapabilitiesView | null };
type SwarmCollection<T> = { items: T[]; capabilities?: PlatformCapabilitiesView | null };

// A partial snapshot can arrive before HTTP. Keep the newer inventory, but
// never treat missing grants as permission to act on it.
const pendingCapabilities: PlatformCapabilitiesView = {
  canRead: false,
  canWrite: false,
  canExecute: false,
  canViewLogs: false,
  canInspect: false,
  canOpenTerminal: false,
  canManageNodeAgents: false,
  canManageHostStackFiles: false,
  canPull: false,
};

export const useLiveSwarmItems = <T extends LiveSwarmResource>(
  platformId: string,
  queryName: string,
  queryArgs: object,
  query: QueryState<SwarmCollection<T>>,
  select: (inventory: SwarmInventoryUpdate) => T[],
  onInventoryUpdated?: (inventory: SwarmInventoryUpdate) => void,
) => {
  const queryClient = useQueryClient();
  const onSwarmInventoryUpdated = useCallback(
    (inventory: SwarmInventoryUpdate) => {
      if (inventory.platformId !== platformId) return;

      const queryKey = [queryName, queryArgs] as const;
      const previous = queryClient.getQueryData<CachedResponse<SwarmCollection<T>>>(queryKey);
      // A snapshot can arrive before HTTP. Its overview carries this actor's grants.
      const capabilities =
        inventory.overview?.capabilities ?? (previous ? previous.data.capabilities : pendingCapabilities);
      const items = select(inventory).map((item) => ({ ...item, capabilities }));
      void queryClient.cancelQueries({ queryKey, exact: true });
      queryClient.setQueryData<CachedResponse<SwarmCollection<T>>>(queryKey, {
        ...previous,
        data: { ...previous?.data, items, capabilities },
      });
      onInventoryUpdated?.(inventory);
    },
    [onInventoryUpdated, platformId, queryArgs, queryClient, queryName, select],
  );

  useDockerDaemonGroup(platformId, { onSwarmInventoryUpdated });
  return query.data?.data?.items ?? [];
};

export const useLiveSwarmResource = <T extends LiveSwarmResource>(
  platformId: string,
  resourceId: string,
  queryName: string,
  queryArgs: object,
  listPath: string,
  query: QueryState<T>,
  select: (inventory: SwarmInventoryUpdate) => T[],
) => {
  const navigate = useNavigate();
  const queryClient = useQueryClient();
  const onSwarmInventoryUpdated = useCallback(
    (inventory: SwarmInventoryUpdate) => {
      if (inventory.platformId !== platformId) return;

      const current = select(inventory).find((item) => item.id === resourceId);
      if (!current) {
        navigate(listPath, { replace: true });
        return;
      }

      const queryKey = [queryName, queryArgs] as const;
      const previous = queryClient.getQueryData<CachedResponse<T>>(queryKey);
      const capabilities =
        inventory.overview?.capabilities ?? (previous ? previous.data.capabilities : pendingCapabilities);
      void queryClient.cancelQueries({ queryKey, exact: true });
      queryClient.setQueryData<CachedResponse<T>>(queryKey, {
        ...previous,
        data: {
          ...current,
          capabilities,
        },
      });
    },
    [listPath, navigate, platformId, queryArgs, queryClient, queryName, resourceId, select],
  );

  useDockerDaemonGroup(platformId, { onSwarmInventoryUpdated });
  return query.data?.data;
};
