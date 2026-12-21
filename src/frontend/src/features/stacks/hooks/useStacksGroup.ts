import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionQuery } from '@/hooks/useQueryReconciliation';
import { useResourceTagFilter } from '@/features/tags/components';
import { useResourcePlatformFilter } from '@/features/platforms/platform-filter';

export const useStacksGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { selectedPlatformId } = useResourcePlatformFilter();
  const { groupName, readArgs } = useCollectionScope('stacks', selectedTagNames, {
    platformId: selectedPlatformId,
    catalog: true,
  });
  const read = useCollectionQuery('listStacks', readArgs, {
    enabled: filterReady,
  });
  const { error, refetch, isFetching, isLoading } = read.query;
  const capabilities = read.query.data?.data.capabilities;

  const stacks = useCollectionSubscription({
    groupName,
    eventName: 'StackCatalogUpdated',
    field: 'stacks',
    read,
  });
  return { error, refetch, isFetching, stacks, isLoading, capabilities, selectedTagNames, selectedPlatformId };
};
