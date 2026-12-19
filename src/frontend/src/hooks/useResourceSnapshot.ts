import { useCallback } from 'react';
import { useQueryClient, type QueryKey } from '@tanstack/react-query';
import { useRealtimeGroup } from './useRealtimeGroup';

type SnapshotOptions = {
  groupName: string;
  eventName: string;
  operation: 'getBackupPolicy' | 'getBackupRepository' | 'getScript' | 'getCredentialConfig';
  relatedQuery?: (id: string) => QueryKey;
  onDelete: 'clear' | 'ignore';
};

// Only for detail events that carry the entire HTTP view. Partial snapshots need their own merge.
export function useResourceSnapshot(
  id: string | undefined,
  { groupName, eventName, operation, onDelete, relatedQuery }: SnapshotOptions,
) {
  const client = useQueryClient();
  const receive = useCallback(
    (item: { id: string }, action: string) => {
      if (!id || item.id !== id || (action === 'delete' && onDelete === 'ignore')) return;
      const queryKey = [operation, { id }] as const;
      void client.cancelQueries({ queryKey, exact: true });
      client.setQueryData(queryKey, action === 'delete' ? null : { data: item });
      if (relatedQuery) {
        const related = { queryKey: relatedQuery(id), exact: true };
        void client.cancelQueries(related);
        void client.invalidateQueries(related);
      }
    },
    [client, id, operation, onDelete, relatedQuery],
  );
  useRealtimeGroup({
    groupName,
    enabled: !!id,
    setupEventListeners: useCallback((hub) => hub.on(eventName, receive), [eventName, receive]),
    removeEventListeners: useCallback((hub) => hub.off(eventName, receive), [eventName, receive]),
  });
}
