import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useResourceTagFilter } from '@/features/tags/components';
import { useRead } from '@/lib/hooks';

export const useBuildPoolsGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { groupName, readArgs } = useCollectionScope('build-agent-pools', selectedTagNames);
  const query = useRead('listBuildAgentPools', readArgs, {
    enabled: filterReady,
  });
  const { error, refetch, isFetching, isLoading } = query;
  const capabilities = query.data?.data.capabilities;
  const pools = useCollectionSubscription({
    groupName,
    eventName: 'BuildAgentPoolInfoUpdated',
    enabled: filterReady,
    field: 'pools',
    query,
  });
  return { error, refetch, isFetching, pools: pools ?? [], isLoading, capabilities };
};
