import { useContext, useMemo } from 'react';
import type { UseQueryResult } from '@tanstack/react-query';
import type { PlatformCapabilitiesView, SwarmConfigView, SwarmSecretView } from '@/api/generated/api.types';
import type { SwarmInventoryUpdate } from '@/features/platforms/hooks/useDockerDaemonGroup';
import { PlatformContext } from '@/lib/context/app-context';
import { useLiveSwarmItems, useLiveSwarmResource } from './useSwarmResourceGroup';

type Item = SwarmConfigView | SwarmSecretView;
type InventoryRead<T> = Pick<UseQueryResult<{ data: T }>, 'data' | 'refetch' | 'isFetching' | 'isLoading' | 'error'>;
type Collection<T> = { items: T[]; capabilities: PlatformCapabilitiesView };

export function useConfigSecretList<T extends Item>(
  platformId: string,
  name: 'listSwarmConfigs' | 'listSwarmSecrets',
  query: InventoryRead<Collection<T>>,
  select: (inventory: SwarmInventoryUpdate) => T[],
) {
  const args = useMemo(() => ({ platformId }), [platformId]);
  const items = useLiveSwarmItems(platformId, name, args, query, select);
  const { refetch, isFetching, isLoading, error } = query;
  return { items, capabilities: query.data?.data.capabilities, refetch, isFetching, isLoading, error };
}

export function useConfigSecretInfo<T extends Item>(
  platformId: string,
  resourceId: string,
  name: 'getSwarmConfig' | 'getSwarmSecret',
  query: InventoryRead<T>,
  select: (inventory: SwarmInventoryUpdate) => T[],
) {
  const currentPlatform = useContext(PlatformContext)?.currentPlatform;
  const args = useMemo(() => ({ platformId, resourceId }), [platformId, resourceId]);
  const path = name === 'getSwarmConfig' ? 'configs' : 'secrets';
  const item = useLiveSwarmResource(
    platformId,
    resourceId,
    name,
    args,
    `/platforms/${platformId}/${path}`,
    query,
    select,
  );
  const resource = useMemo(
    () =>
      item && {
        ...item,
        platformId,
        description: null,
        status: item.inUse,
        capabilities:
          item.capabilities ?? (currentPlatform?.id === platformId ? (currentPlatform.capabilities ?? null) : null),
      },
    [item, platformId, currentPlatform],
  );
  const { refetch, isFetching, isLoading, error } = query;
  return { resource, refetch, isFetching, isLoading, error };
}
