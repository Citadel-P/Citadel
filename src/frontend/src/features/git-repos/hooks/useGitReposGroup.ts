import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionStructuralSharing, useCurrentRead } from '@/hooks/useQueryReconciliation';
import { useRead } from '@/lib/hooks';
import { useResourceTagFilter } from '@/features/tags/components';

export const useGitReposGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { groupName, readArgs } = useCollectionScope('git-repositories', selectedTagNames);
  const currentRead = useCurrentRead('listGitRepositories', readArgs);
  const structuralSharing = useCollectionStructuralSharing(groupName);
  const query = useRead('listGitRepositories', readArgs, {
    enabled: filterReady,
    structuralSharing,
  });
  const { error, refetch, isFetching, isLoading } = query;
  const capabilities = query.data?.data.capabilities;
  const gitRepos = useCollectionSubscription({
    groupName,
    eventName: 'GitRepositoryInfoUpdated',
    enabled: filterReady,
    field: 'gitRepositories',
    query,
    currentRead,
  });
  return { error, refetch, isFetching, gitRepos, capabilities, isLoading, selectedTagNames };
};
