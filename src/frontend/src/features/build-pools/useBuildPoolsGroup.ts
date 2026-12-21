import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionQuery } from '@/hooks/useQueryReconciliation';
import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useRealtimeContext } from '@/lib/context/realtime-context';
import { useResourceTagFilter } from '@/features/tags/components';

export const useBuildPoolsGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  return useBuildPoolInventory(selectedTagNames, filterReady);
};

const allTags: string[] = [];

export function useBuildPoolInventory(selectedTagNames = allTags, enabled = true) {
  const { groups } = useRealtimeContext();
  const { groupName, readArgs } = useCollectionScope('build-agent-pools', selectedTagNames);
  const read = useCollectionQuery('listBuildAgentPools', readArgs, { enabled });
  const { error, refetch, isFetching, isLoading } = read.query;
  const capabilities = read.query.data?.data.capabilities;
  const pools = useCollectionSubscription({
    groupName,
    eventName: 'BuildAgentPoolInfoUpdated',
    field: 'pools',
    read,
  });
  const isConnected = groups?.isGroupLive(groupName) && !error;
  return { isConnected, error, refetch, isFetching, pools: pools ?? [], isLoading, capabilities };
}
