import type { BackupRestoreRunView, BackupRunView } from '@/api/generated/api.types';
import { canShowCachedResource, requestErrorStatus } from '@/lib/request-error';
import { useRead } from '@/lib/hooks';
import type { RealtimeConnection } from '@/lib/realtime-connection';
import { type QueryClient, useQueryClient } from '@tanstack/react-query';
import { useCallback, useContext, useEffect } from 'react';
import { RealtimeContext } from '@/lib/context/realtime-context';
import { useReconcileBackupPolicy } from '@/features/backup-policies/cache';
import { useQueryReconciliation } from './useQueryReconciliation';
import { useRealtimeGroup } from './useRealtimeGroup';

// The history stream carries the same row as the detail GET. Only refresh
// logs for a run that finishes while its sheet is open.
export function updateRunDetails(client: QueryClient, run: BackupRunView | BackupRestoreRunView) {
  const operation = 'backupPolicyId' in run ? 'getBackupRun' : 'getBackupRestoreRun';
  const queryKey = [operation, { id: run.id }];
  const current = client.getQueryState<{ data: typeof run }>(queryKey);
  if (!current || (current.data?.data.completedAt && !run.completedAt)) return;
  if (current.fetchStatus === 'fetching') void client.cancelQueries({ queryKey, exact: true });
  client.setQueryData(queryKey, { data: run });
  if (run.completedAt && !current.data?.data.completedAt) {
    const logs = { queryKey: [operation + 'Logs', { id: run.id }], exact: true };
    void client.cancelQueries(logs);
    void client.invalidateQueries(logs);
  }
}

function temporaryFailure(error: unknown) {
  return (requestErrorStatus(error) ?? 500) >= 500;
}

// A stream can finish while the policy and history subscriptions are offline.
export function useBackupRunCompletion(settled: boolean, policyId?: string, sourceId?: string) {
  const client = useQueryClient();
  const reconcile = useQueryReconciliation();
  const policy = useReconcileBackupPolicy();
  useEffect(() => {
    if (!settled) return;
    if (sourceId) {
      void client.invalidateQueries({ queryKey: ['getBackupRun', { id: sourceId }] });
      if (policyId) void reconcile(`backup-restore-runs:${policyId}`, 'listBackupRestoreRuns', { query: { policyId } });
    } else {
      void client.invalidateQueries({ queryKey: ['getPlatformBackupSummaries'] });
      if (!policyId) return;
      void policy(policyId);
      void reconcile(`backup-runs:${policyId}`, 'listBackupRuns', { query: { policyId } });
    }
  }, [client, policy, reconcile, settled, policyId, sourceId]);
}

// Only follow the durable run when its POST stream ended without a final status.
export function useBackupRunDetail(id: string, restore: boolean, policyId: string) {
  const client = useQueryClient();
  const groups = useContext(RealtimeContext)?.groups;
  const event = restore ? 'BackupRestoreRunInfoUpdated' : 'BackupRunInfoUpdated';
  const groupName = restore ? `backup-restore-run:${id}` : `backup-run:${id}`;
  const receive = useCallback(
    (run: BackupRunView | BackupRestoreRunView, action: string) => {
      if (run.id === id && action !== 'delete') updateRunDetails(client, run);
    },
    [client, id],
  );
  const result = useRead(
    restore ? 'getBackupRestoreRun' : 'getBackupRun',
    { id },
    {
      refetchOnReconnect: true,
      refetchInterval: ({ state }) => {
        if (state.data?.data.completedAt || groups?.isGroupLive(groupName)) return false;
        if (state.error && !temporaryFailure(state.error)) return false;
        return 15_000;
      },
      meta: { suppressErrorToast: true },
    },
  );
  const denied = result.isError && !canShowCachedResource(result.error);
  const run = denied ? undefined : result.data?.data;
  useRealtimeGroup({
    groupName,
    enabled: !denied && !run?.completedAt,
    setupEventListeners: useCallback(
      (connection: RealtimeConnection) => connection.on(event, receive),
      [event, receive],
    ),
    removeEventListeners: useCallback(
      (connection: RealtimeConnection) => connection.off(event, receive),
      [event, receive],
    ),
  });
  const completed = !!run?.completedAt;
  const sourceId = run && 'backupRunId' in run ? run.backupRunId : undefined;
  useBackupRunCompletion(completed, policyId, sourceId);
  const logs = useRead(
    restore ? 'getBackupRestoreRunLogs' : 'getBackupRunLogs',
    { id },
    {
      enabled: completed,
      meta: { suppressErrorToast: true },
    },
  );
  return {
    run,
    retrying: result.isError && temporaryFailure(result.error),
    unavailable: result.isError || (completed && logs.isError),
    loading: result.isLoading || logs.isLoading,
    logs: completed && !logs.isError ? logs.data?.data.logs : undefined,
  };
}
