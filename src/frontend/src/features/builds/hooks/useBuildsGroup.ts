import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useCollectionStructuralSharing, useCurrentRead } from '@/hooks/useQueryReconciliation';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { AuthorizedProject } from '@/api/generated/api.types';
import { useResourceTagFilter } from '@/features/tags/components';
import { useRead } from '@/lib/hooks';
import { selectBuildProjectLatestRun } from '../build-run-state';

const mergeRun = (incoming: AuthorizedProject, existing: AuthorizedProject) => ({
  ...incoming,
  latestRun: selectBuildProjectLatestRun(incoming, existing.latestRun),
});

export const useBuildsGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { groupName, readArgs } = useCollectionScope('build-projects', selectedTagNames);
  const currentRead = useCurrentRead('listBuildProjects', readArgs);
  const structuralSharing = useCollectionStructuralSharing(groupName);
  const query = useRead('listBuildProjects', readArgs, {
    enabled: filterReady,
    structuralSharing,
  });
  const { error, refetch, isFetching, isLoading } = query;
  const capabilities = query.data?.data.capabilities;

  const projects = useCollectionSubscription({
    groupName,
    eventName: 'BuildProjectInfoUpdated',
    enabled: filterReady,
    field: 'projects',
    query,
    currentRead,
    merge: mergeRun,
  });
  return { error, refetch, isFetching, projects: projects ?? [], isLoading, capabilities, selectedTagNames };
};
