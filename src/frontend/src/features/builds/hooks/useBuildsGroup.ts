import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useCollectionQuery, useCollectionStructuralSharing } from '@/hooks/useQueryReconciliation';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { AuthorizedProject } from '@/api/generated/api.types';
import { useResourceTagFilter } from '@/features/tags/components';
import { selectBuildProjectLatestRun } from '../build-run-state';

const mergeRun = (incoming: AuthorizedProject, existing: AuthorizedProject) => ({
  ...incoming,
  latestRun: selectBuildProjectLatestRun(incoming, existing.latestRun),
});

export const useBuildsGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { groupName, readArgs } = useCollectionScope('build-projects', selectedTagNames);
  const structuralSharing = useCollectionStructuralSharing(groupName);
  const read = useCollectionQuery('listBuildProjects', readArgs, {
    enabled: filterReady,
    structuralSharing,
  });
  const { error, refetch, isFetching, isLoading } = read.query;
  const capabilities = read.query.data?.data.capabilities;

  const projects = useCollectionSubscription({
    groupName,
    eventName: 'BuildProjectInfoUpdated',
    field: 'projects',
    read,
    merge: mergeRun,
  });
  return { error, refetch, isFetching, projects: projects ?? [], isLoading, capabilities, selectedTagNames };
};
