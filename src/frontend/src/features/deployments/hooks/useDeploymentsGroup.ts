import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useRead } from '@/lib/hooks';
import { useResourceTagFilter } from '@/features/tags/components';
import { useResourcePlatformFilter } from '@/features/platforms/platform-filter';

export const useDeploymentsGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { selectedPlatformId } = useResourcePlatformFilter();
  const { groupName, readArgs } = useCollectionScope('deployments', selectedTagNames, {
    platformId: selectedPlatformId,
  });
  const query = useRead('listDeployments', readArgs, {
    enabled: filterReady,
  });
  const { error, refetch, isFetching, isLoading } = query;
  const capabilities = query.data?.data.capabilities;
  const deployments = useCollectionSubscription({
    groupName,
    eventName: 'DeploymentInfoUpdated',
    enabled: filterReady,
    field: 'deployments',
    query,
  });
  return { error, refetch, isFetching, deployments, isLoading, capabilities, selectedTagNames, selectedPlatformId };
};
