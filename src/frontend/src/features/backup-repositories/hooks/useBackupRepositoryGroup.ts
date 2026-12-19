import { useResourceSnapshot } from '@/hooks/useResourceSnapshot';
import { useRead } from '@/lib/hooks';

export function useBackupRepositoryGroup(id: string) {
  const operation = 'getBackupRepository';
  const query = useRead(operation, { id });
  useResourceSnapshot(id, {
    operation,
    groupName: `backup-repository:${id}`,
    eventName: 'BackupRepositoryInfoUpdated',
    onDelete: 'ignore',
  });
  return query;
}
