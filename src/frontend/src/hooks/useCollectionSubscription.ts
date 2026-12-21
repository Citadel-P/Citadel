import { useCallback } from 'react';
import { useCollectionRows } from './useCollectionRows';
import { useRealtimeGroup } from './useRealtimeGroup';
import type { RealtimeConnection } from '@/lib/realtime-connection';

type CollectionResult<Key extends string, Row> = { data: Record<Key, Row[] | undefined> };

type CollectionRead<Key extends string, Row> = {
  enabled?: boolean;
  query: {
    data?: CollectionResult<Key, Row>;
    isSuccess: boolean;
    isFetching: boolean;
    dataUpdatedAt: number;
    refetch: () => Promise<{ isSuccess: boolean; data?: CollectionResult<Key, Row> }>;
  };
  currentRead: () => { promise?: Promise<unknown>; data?: CollectionResult<Key, Row>; successfulRead?: number };
};

type CollectionOptions<Key extends string, Row> = {
  groupName: string;
  field: Key;
  read: CollectionRead<Key, Row>;
  merge?: (incoming: Row, existing: Row) => Row;
  mergeSnapshot?: (incoming: Row, existing: Row) => Row;
  keepInitialRowsOnError?: boolean;
};

export function useCollectionQueryRows<Key extends string, Row extends { id: string }>({
  groupName,
  field,
  read: { query, currentRead },
  merge,
  mergeSnapshot,
  keepInitialRowsOnError,
}: CollectionOptions<Key, Row>) {
  const { refetch } = query;
  const reload = useCallback(async () => {
    const result = await refetch();
    return result.isSuccess ? result.data?.data[field] : undefined;
  }, [refetch, field]);
  const readRows = useCallback(() => {
    const { promise, data, successfulRead } = currentRead();
    return { promise, snapshot: data?.data[field], successfulRead };
  }, [currentRead, field]);
  return useCollectionRows(
    query.data?.data[field],
    groupName,
    reload,
    query.isSuccess && !query.isFetching ? query.dataUpdatedAt : undefined,
    { merge, mergeSnapshot, keepInitialRowsOnError, currentRead: readRows },
  );
}

export function useCollectionSubscription<Key extends string, Row extends { id: string }>(
  options: CollectionOptions<Key, Row> & { eventName: string },
) {
  const { groupName, eventName, read } = options;
  const { rows, onEvent, onJoinedGroup, onCollectionSnapshot } = useCollectionQueryRows(options);
  useRealtimeGroup({
    groupName,
    enabled: read.enabled,
    onJoinedGroup,
    onCollectionSnapshot,
    setupEventListeners: useCallback((hub: RealtimeConnection) => hub.on(eventName, onEvent), [eventName, onEvent]),
    removeEventListeners: useCallback((hub: RealtimeConnection) => hub.off(eventName, onEvent), [eventName, onEvent]),
  });
  return rows;
}
