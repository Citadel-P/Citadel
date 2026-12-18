import type { SwarmInventoryUpdate } from '@/features/platforms/hooks/useDockerDaemonGroup';
import { useRead } from '@/lib/hooks';
import { useConfigSecretInfo, useConfigSecretList } from '../../hooks/useConfigSecretGroup';

const selectConfigs = (inventory: SwarmInventoryUpdate) => inventory.configs.items;

export function useConfigsGroup(platformId: string) {
  const name = 'listSwarmConfigs';
  const query = useRead(name, { platformId });
  return useConfigSecretList(platformId, name, query, selectConfigs);
}

export function useConfigInfoGroup(platformId: string, resourceId: string) {
  const name = 'getSwarmConfig';
  const query = useRead(name, { platformId, resourceId });
  return useConfigSecretInfo(platformId, resourceId, name, query, selectConfigs);
}
