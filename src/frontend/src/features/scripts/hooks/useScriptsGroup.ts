import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useCollectionQuery, useCollectionStructuralSharing } from '@/hooks/useQueryReconciliation';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useResourceTagFilter } from '@/features/tags/components';

export const useScriptsGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { groupName, readArgs } = useCollectionScope('scripts', selectedTagNames);
  const structuralSharing = useCollectionStructuralSharing(groupName);
  const read = useCollectionQuery('listScripts', readArgs, {
    enabled: filterReady,
    structuralSharing,
  });
  const { error, refetch, isFetching, isLoading } = read.query;
  const capabilities = read.query.data?.data.capabilities;

  const scripts = useCollectionSubscription({
    groupName,
    eventName: 'ScriptSummaryUpdated',
    field: 'scripts',
    read,
  });
  return { error, refetch, isFetching, scripts, isLoading, capabilities, selectedTagNames };
};
