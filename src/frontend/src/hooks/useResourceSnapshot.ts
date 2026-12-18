import { useCallback } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { useRealtimeGroup } from './useRealtimeGroup';

type SnapshotOptions = {
  groupName: string;
  eventName: string;
  operation: 'getBackupPolicy' | 'getBackupRepository' | 'getScript';
  onDelete: 'clear' | 'ignore';
};

// Only for detail events that carry the entire HTTP view. Partial snapshots need their own merge.
export function useResourceSnapshot(id: string, { groupName, eventName, operation, onDelete }: SnapshotOptions) {
  const client = useQueryClient();
  const receive = useCallback(
    (item: { id: string }, action: string) => {
      if (item.id !== id || (action === 'delete' && onDelete === 'ignore')) return;
      const queryKey = [operation, { id }] as const;
      void client.cancelQueries({ queryKey, exact: true });
      client.setQueryData(queryKey, action === 'delete' ? null : { data: item });
    },
    [client, id, operation, onDelete],
  );
  useRealtimeGroup({
    groupName,
    setupEventListeners: useCallback((hub) => hub.on(eventName, receive), [eventName, receive]),
    removeEventListeners: useCallback((hub) => hub.off(eventName, receive), [eventName, receive]),
  });
}
