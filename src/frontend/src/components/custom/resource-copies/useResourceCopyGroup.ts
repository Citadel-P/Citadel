import { useCallback } from 'react';
import { type QueryClient, useQueryClient } from '@tanstack/react-query';
import type { ResourceCopyProgress } from '@/api/generated/api.types';
import type { ResourceResponse } from '@/api/types';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { useRead } from '@/lib/hooks';
import type { RealtimeConnection } from '@/lib/realtime-connection';

// The dialog, the Operations panel and mutation responses all describe the
// same copy. Late start/cancel responses must never undo a later transition.
export function updateCopyProgress(queryClient: QueryClient, progress: ResourceCopyProgress) {
  const queryKey = ['getResourceCopy', { id: progress.id }] as const;
  const previous = queryClient.getQueryData<ResourceResponse<'getResourceCopy'>>(queryKey)?.data;
  if (previous) {
    if (previous.sourceId !== progress.sourceId) return;
    if (previous.status !== 'Review' && progress.status === 'Review') return;
    if (['Cleaned', 'Succeeded'].includes(previous.status) && progress.status !== previous.status) return;
    if (
      ['Failed', 'Cancelled'].includes(previous.status) &&
      !['Cleaning', 'Cleaned', previous.status].includes(progress.status)
    )
      return;
    if (['Cancelling', 'Cleaning'].includes(previous.status) && progress.status === 'Restoring') return;
  }
  void queryClient.cancelQueries({ queryKey, exact: true });
  queryClient.setQueryData<{ data: ResourceCopyProgress }>(queryKey, (current) => ({ ...current, data: progress }));
}

export function useResourceCopyGroup(id: string, enabled: boolean) {
  const queryClient = useQueryClient();
  const operation = useRead('getResourceCopy', { id }, { enabled: enabled && Boolean(id) });
  const onProgress = useCallback(
    (progress: ResourceCopyProgress) => {
      if (progress.id !== id) return;
      updateCopyProgress(queryClient, progress);
    },
    [id, queryClient],
  );
  const setupEventListeners = useCallback(
    (connection: RealtimeConnection) => connection.on('ResourceCopyInfoUpdated', onProgress),
    [onProgress],
  );
  const removeEventListeners = useCallback(
    (connection: RealtimeConnection) => connection.off('ResourceCopyInfoUpdated', onProgress),
    [onProgress],
  );
  useRealtimeGroup({
    groupName: id ? `resource-copy:${id}` : undefined,
    skip: !enabled || !id,
    setupEventListeners,
    removeEventListeners,
  });
  return operation;
}
