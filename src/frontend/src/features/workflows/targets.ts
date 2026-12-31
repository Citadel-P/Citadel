import { useCollectionSubscription } from '@/hooks/useCollectionSubscription';
import { useCollectionQuery, useCollectionStructuralSharing } from '@/hooks/useQueryReconciliation';

// Run settings use the full authorized catalogs, independent of filters
// selected on the Stacks and Backup Policies pages.
export function useWorkflowTargets() {
  const stacks = useCollectionQuery('listStacks', { query: { catalog: true } });
  const stackList = useCollectionSubscription({
    groupName: 'stacks',
    eventName: 'StackCatalogUpdated',
    field: 'stacks',
    read: stacks,
  });
  const policies = useCollectionQuery('listBackupPolicies', undefined, {
    structuralSharing: useCollectionStructuralSharing('backup-policies'),
  });
  const policyList = useCollectionSubscription({
    groupName: 'backup-policies',
    eventName: 'BackupPolicyInfoUpdated',
    field: 'policies',
    read: policies,
  });
  const reads = [stacks.query, policies.query];
  return {
    stackList: stackList ?? [],
    policyList: policyList ?? [],
    failed: reads.find((r) => r.isError),
    pending: reads.some((r) => r.isPending),
    refreshTargets: () => Promise.all(reads.map((read) => read.refetch())),
  };
}
