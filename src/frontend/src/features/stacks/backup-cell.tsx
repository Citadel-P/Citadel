import type { ResourceBackupSummaryView } from '@/api/generated/api.types';
import { ResourceBackupCell } from '@/features/backup-policies/table-coverage';

export function stackBackupTarget(stackId: string, coverage?: ResourceBackupSummaryView | null) {
  return { coverage, source: { $type: 'Stack' as const, stackId }, returnTo: `/stacks/edit/${stackId}/` };
}

export function StackBackupCell({
  stackId,
  coverage,
}: {
  stackId: string;
  coverage?: ResourceBackupSummaryView | null;
}) {
  return <ResourceBackupCell {...stackBackupTarget(stackId, coverage)} />;
}
