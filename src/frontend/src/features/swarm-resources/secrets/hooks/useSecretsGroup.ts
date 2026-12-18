import type { SwarmInventoryUpdate } from '@/features/platforms/hooks/useDockerDaemonGroup';
import { useRead } from '@/lib/hooks';
import { useConfigSecretInfo, useConfigSecretList } from '../../hooks/useConfigSecretGroup';

const selectSecrets = (inventory: SwarmInventoryUpdate) => inventory.secrets.items;

export function useSecretsGroup(platformId: string) {
  const name = 'listSwarmSecrets';
  const query = useRead(name, { platformId });
  return useConfigSecretList(platformId, name, query, selectSecrets);
}

export function useSecretInfoGroup(platformId: string, resourceId: string) {
  const name = 'getSwarmSecret';
  const query = useRead(name, { platformId, resourceId });
  return useConfigSecretInfo(platformId, resourceId, name, query, selectSecrets);
}
