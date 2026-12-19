import { useCollectionScope } from '@/hooks/useCollectionScope';
import { useCollectionStructuralSharing, useCurrentRead } from '@/hooks/useQueryReconciliation';
import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { BackupPolicyView } from '@/api/generated/api.types';
import { useResourceTagFilter } from '@/features/tags/components';
import { useRead } from '@/lib/hooks';

const mergeRun = (incoming: BackupPolicyView, existing: BackupPolicyView) => ({
  ...incoming,
  latestRun: incoming.latestRun ?? existing.latestRun,
});

export const useBackupPoliciesGroup = () => {
  const { selectedTagNames, filterReady } = useResourceTagFilter();
  const { groupName, readArgs } = useCollectionScope('backup-policies', selectedTagNames);
  const currentRead = useCurrentRead('listBackupPolicies', readArgs);
  const structuralSharing = useCollectionStructuralSharing(groupName);
  const query = useRead('listBackupPolicies', readArgs, {
    enabled: filterReady,
    structuralSharing,
  });
  const { error, refetch, isFetching, isLoading } = query;
  const capabilities = query.data?.data.capabilities;

  const policies = useCollectionSubscription({
    groupName,
    eventName: 'BackupPolicyInfoUpdated',
    enabled: filterReady,
    field: 'policies',
    query,
    currentRead,
    merge: mergeRun,
  });
  return { error, refetch, isFetching, policies: policies ?? [], isLoading, capabilities, selectedTagNames };
};
