import { refreshWorkloadBindings, refreshWorkloadConfig } from '@/hooks/useWorkloadReconciliation';
import { useCallback } from 'react';
import { RealtimeConnection } from '@/lib/realtime-connection';
import { useQueryClient } from '@tanstack/react-query';
import { ResourceControlState, StackView } from '@/api/generated/api.types';
import { ResourceResponse } from '@/api/types';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { useRead } from '@/lib/hooks';

export type StackSnapshot = ResourceResponse<'getStack'> & { hostFilesUpdatedAt?: number };

export const useStackGroup = (stackId: string) => {
  const { data, isLoading, error, refetch, isFetching } = useRead('getStack', { stackId });
  const queryClient = useQueryClient();
  const handleStackInfoUpdated = useCallback(
    (stack: StackView, action: string, hint?: string) => {
      if (stack.id !== stackId) return;
      const driftQueryKey = ['getStackDrift', { stackId }];
      if (action === 'delete') {
        void queryClient.cancelQueries({ queryKey: driftQueryKey });
        return;
      }
      const filter = { queryKey: ['getStack', { stackId }], exact: true };
      const cached = queryClient.getQueryState<StackSnapshot>(filter.queryKey);
      const previous = cached?.data?.data;
      if (previous && stack.rowVersion < previous.rowVersion) return;
      refreshWorkloadBindings(
        queryClient,
        'Stack',
        stackId,
        hint === 'bindings' || (!!previous && previous.bindingStatus !== stack.bindingStatus),
      );
      refreshWorkloadConfig(queryClient, ['getStackConfig', { stackId }], stack.rowVersion, previous?.rowVersion);
      const activityInfo = stack.latestActivityView?.info;
      const info = Array.isArray(activityInfo) ? { ...activityInfo[1], $type: activityInfo[0] } : activityInfo;
      // Reading the private editor also evaluates Compose on the host. A
      // health or activity snapshot alone must not trigger that work.
      const lastRead = cached?.data?.hostFilesUpdatedAt ?? cached?.dataUpdatedAt ?? 0;
      const refreshFiles =
        hint === 'hostFiles' ||
        hint === 'bindings' ||
        previous?.rowVersion !== stack.rowVersion ||
        previous?.platformStatus !== stack.platformStatus;
      void queryClient.cancelQueries(filter);
      queryClient.setQueryData<Pick<StackSnapshot, 'data' | 'hostFilesUpdatedAt'>>(filter.queryKey, (current) => ({
        ...current,
        hostFilesUpdatedAt: refreshFiles ? Math.max(Date.now(), lastRead + 1) : lastRead,
        data: {
          ...current?.data,
          ...stack,
          publishedPorts: stack.publishedPorts,
          bindingStatus: stack.bindingStatus,
          backupCoverage: stack.backupCoverage ?? current?.data.backupCoverage,
          copyEligibility: stack.copyEligibility ?? current?.data.copyEligibility,
          capabilities: stack.capabilities ?? current?.data.capabilities ?? null,
          latestActivityView: stack.latestActivityView ? { ...stack.latestActivityView, info } : null,
        },
      }));

      if (stack.controlState === ResourceControlState.Processing) {
        void queryClient.cancelQueries({ queryKey: driftQueryKey });
      } else if (
        hint === 'drift' ||
        !previous ||
        previous.controlState !== stack.controlState ||
        previous.status !== stack.status ||
        previous.platformId !== stack.platformId ||
        previous.platformStatus !== stack.platformStatus ||
        previous.currentStackReleaseId !== stack.currentStackReleaseId ||
        JSON.stringify(previous.driftPolicy) !== JSON.stringify(stack.driftPolicy) ||
        (previous.latestActivityView?.id !== stack.latestActivityView?.id &&
          stack.latestActivityView?.eventType?.startsWith('StackDrift'))
      ) {
        // Invalidation alone reuses a pending first read from before the change.
        void queryClient.cancelQueries({ queryKey: driftQueryKey, fetchStatus: 'fetching' });
        void queryClient.invalidateQueries({ queryKey: driftQueryKey });
      }
    },
    [queryClient, stackId],
  );

  const setupEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.on('StackInfoUpdated', handleStackInfoUpdated);
    },
    [handleStackInfoUpdated],
  );

  const removeEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.off('StackInfoUpdated', handleStackInfoUpdated);
    },
    [handleStackInfoUpdated],
  );

  useRealtimeGroup({
    groupName: 'stack:' + stackId,
    skip: !stackId,
    setupEventListeners,
    removeEventListeners,
  });

  return { error, refetch, isFetching, stack: data?.data, isLoading };
};
