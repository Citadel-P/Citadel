import { useCollectionQuery, useCollectionStructuralSharing } from '@/hooks/useQueryReconciliation';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';

export const useBackupRepositoriesGroup = () => {
  const groupName = 'backup-repositories';
  const structuralSharing = useCollectionStructuralSharing(groupName);
  const read = useCollectionQuery('listBackupRepositories', undefined, {
    structuralSharing,
  });
  const repositories = useCollectionSubscription({
    groupName,
    eventName: 'BackupRepositoryInfoUpdated',
    field: 'repositories',
    read,
  });
  const { data, error, refetch, isFetching, isLoading } = read.query;
  return { error, refetch, isFetching, repositories, isLoading, capabilities: data?.data.capabilities };
};
