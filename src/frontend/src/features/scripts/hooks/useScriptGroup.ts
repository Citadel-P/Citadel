import { useResourceSnapshot } from '@/hooks/useResourceSnapshot';
import { useRead } from '@/lib/hooks';

export function useScriptGroup(id: string) {
  const operation = 'getScript';
  const query = useRead(operation, { id });
  useResourceSnapshot(id, {
    operation,
    groupName: `script:${id}`,
    eventName: 'ScriptInfoUpdated',
    onDelete: 'ignore',
  });
  return query;
}
