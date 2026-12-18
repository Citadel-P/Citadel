import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useCollectionStructuralSharing } from '@/hooks/useQueryReconciliation';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useRead } from '@/lib/hooks';
import { useResourceTagFilter } from '@/features/tags/components';

export const useScriptsGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { groupName, readArgs } = useCollectionScope('scripts', selectedTagNames);
  const structuralSharing = useCollectionStructuralSharing(groupName);
  const query = useRead('listScripts', readArgs, {
    enabled: filterReady,
    structuralSharing,
  });
  const { error, refetch, isFetching, isLoading } = query;
  const capabilities = query.data?.data.capabilities;

  const scripts = useCollectionSubscription({
    groupName,
    eventName: 'ScriptSummaryUpdated',
    enabled: filterReady,
    field: 'scripts',
    query,
  });
  return { error, refetch, isFetching, scripts, isLoading, capabilities, selectedTagNames };
};
