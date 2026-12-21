import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useCollectionQuery, useCollectionStructuralSharing } from '@/hooks/useQueryReconciliation';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { BackupPolicyView } from '@/api/generated/api.types';
import { useResourceTagFilter } from '@/features/tags/components';

const mergeRun = (incoming: BackupPolicyView, existing: BackupPolicyView) => ({
  ...incoming,
  latestRun: incoming.latestRun ?? existing.latestRun,
});

export const useBackupPoliciesGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { groupName, readArgs } = useCollectionScope('backup-policies', selectedTagNames);
  const structuralSharing = useCollectionStructuralSharing(groupName);
  const read = useCollectionQuery('listBackupPolicies', readArgs, {
    enabled: filterReady,
    structuralSharing,
  });
  const { error, refetch, isFetching, isLoading } = read.query;
  const capabilities = read.query.data?.data.capabilities;

  const policies = useCollectionSubscription({
    groupName,
    eventName: 'BackupPolicyInfoUpdated',
    field: 'policies',
    read,
    merge: mergeRun,
  });
  return { error, refetch, isFetching, policies: policies ?? [], isLoading, capabilities, selectedTagNames };
};
