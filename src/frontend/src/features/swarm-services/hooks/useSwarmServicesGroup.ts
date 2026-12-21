import type { ManagedSwarmServiceView } from '@/api/generated/api.types';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionQuery } from '@/hooks/useQueryReconciliation';
import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useResourceTagFilter } from '@/features/tags/components';
import { useResourcePlatformFilter } from '@/features/platforms/platform-filter';
import { normalizeManagedSwarmService } from './useSwarmServiceGroup';

const EMPTY_TAG_NAMES: string[] = [];
const merge = (incoming: ManagedSwarmServiceView, existing: ManagedSwarmServiceView) =>
  normalizeManagedSwarmService(existing, incoming);

export const useSwarmServicesGroup = (platformIdOverride?: string) => {
  const { selectedTagNames, filterReady } = useResourceTagFilter(!platformIdOverride);
  const { selectedPlatformId } = useResourcePlatformFilter();
  const platformId = platformIdOverride ?? selectedPlatformId;
  const tags = platformIdOverride ? EMPTY_TAG_NAMES : selectedTagNames;
  const { groupName, readArgs } = useCollectionScope('managed-swarm-services', tags, { platformId });
  const read = useCollectionQuery('listManagedSwarmServices', readArgs, { enabled: filterReady });
  const services = useCollectionSubscription({
    groupName,
    eventName: 'ManagedSwarmServiceUpdated',
    field: 'swarmServices',
    read,
    merge,
  });
  return { ...read.query, services, capabilities: read.query.data?.data.capabilities };
};
