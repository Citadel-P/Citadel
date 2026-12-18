import { useResourceSnapshot } from '@/hooks/useResourceSnapshot';
import { useRead } from '@/lib/hooks';

export function useBackupPolicyGroup(id: string) {
  const operation = 'getBackupPolicy';
  const query = useRead(operation, { id });
  useResourceSnapshot(id, {
    operation,
    groupName: `backup-policy:${id}`,
    eventName: 'BackupPolicyInfoUpdated',
    onDelete: 'clear',
  });
  return query;
}
