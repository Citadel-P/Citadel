import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionQuery } from '@/hooks/useQueryReconciliation';
import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useResourceTagFilter } from '@/features/tags/components';
import { useResourcePlatformFilter } from '@/features/platforms/platform-filter';

export const useDeploymentsGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { selectedPlatformId } = useResourcePlatformFilter();
  const { groupName, readArgs } = useCollectionScope('deployments', selectedTagNames, {
    platformId: selectedPlatformId,
  });
  const read = useCollectionQuery('listDeployments', readArgs, {
    enabled: filterReady,
  });
  const { error, refetch, isFetching, isLoading } = read.query;
  const capabilities = read.query.data?.data.capabilities;
  const deployments = useCollectionSubscription({
    groupName,
    eventName: 'DeploymentInfoUpdated',
    field: 'deployments',
    read,
  });
  return { error, refetch, isFetching, deployments, isLoading, capabilities, selectedTagNames, selectedPlatformId };
};
