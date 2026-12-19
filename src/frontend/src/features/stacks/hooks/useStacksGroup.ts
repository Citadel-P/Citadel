import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useRead } from '@/lib/hooks';
import { useResourceTagFilter } from '@/features/tags/components';
import { useResourcePlatformFilter } from '@/features/platforms/platform-filter';

export const useStacksGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { selectedPlatformId } = useResourcePlatformFilter();
  const { groupName, readArgs } = useCollectionScope('stacks', selectedTagNames, {
    platformId: selectedPlatformId,
    catalog: true,
  });
  const query = useRead('listStacks', readArgs, {
    enabled: filterReady,
  });
  const { error, refetch, isFetching, isLoading } = query;
  const capabilities = query.data?.data.capabilities;

  const stacks = useCollectionSubscription({
    groupName,
    eventName: 'StackCatalogUpdated',
    enabled: filterReady,
    field: 'stacks',
    query,
  });
  return { error, refetch, isFetching, stacks, isLoading, capabilities, selectedTagNames, selectedPlatformId };
};
