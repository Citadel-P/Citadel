import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionQuery, useCollectionStructuralSharing } from '@/hooks/useQueryReconciliation';
import { useResourceTagFilter } from '@/features/tags/components';

export const useGitReposGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { groupName, readArgs } = useCollectionScope('git-repositories', selectedTagNames);
  const structuralSharing = useCollectionStructuralSharing(groupName);
  const read = useCollectionQuery('listGitRepositories', readArgs, {
    enabled: filterReady,
    structuralSharing,
  });
  const { error, refetch, isFetching, isLoading } = read.query;
  const capabilities = read.query.data?.data.capabilities;
  const gitRepos = useCollectionSubscription({
    groupName,
    eventName: 'GitRepositoryInfoUpdated',
    field: 'gitRepositories',
    read,
  });
  return { error, refetch, isFetching, gitRepos, capabilities, isLoading, selectedTagNames };
};
