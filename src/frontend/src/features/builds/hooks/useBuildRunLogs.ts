import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { BuildLogEntry } from '@/api/generated/api.types';
import type { RealtimeConnection } from '@/lib/realtime-connection';
import { useRead } from '@/lib/hooks';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { hasBuildPush, formatBuildRunLogViewerEntries, mergeBuildRunLogEntries } from '../build-run-logs';

export function useBuildRunLogs(logRunId?: string, live = true) {
  const queryClient = useQueryClient();
  const [liveLogState, setLiveLogState] = useState<{ runId?: string; entries: BuildLogEntry[]; pushStarted: boolean }>({
    entries: [],
    pushStarted: false,
  });

  const joinedLogRunId = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (!logRunId) joinedLogRunId.current = undefined;
  }, [logRunId]);
  const logs = useRead(
    'getBuildRunLogs',
    { id: logRunId ?? '' },
    {
      enabled: Boolean(logRunId),
      ...(!live && { refetchOnMount: 'always' as const, gcTime: 0, retry: false, meta: { suppressErrorToast: true } }),
    },
  );
  const logEntries = useMemo(() => {
    const liveLogs = liveLogState.runId === logRunId ? liveLogState.entries : [];
    return mergeBuildRunLogEntries(logs.data?.data.logs ?? [], liveLogs);
  }, [liveLogState, logRunId, logs.data?.data.logs]);
  const savedPush = useMemo(() => hasBuildPush(logs.data?.data.logs ?? []), [logs.data?.data.logs]);
  const pushStarted = savedPush || (liveLogState.runId === logRunId && liveLogState.pushStarted);
  const logViewerEntries = useMemo(() => logEntries.flatMap(formatBuildRunLogViewerEntries), [logEntries]);

  const handleBuildRunLogsAppended = useCallback(
    (runId: string, entries: BuildLogEntry[]) => {
      if (runId !== logRunId || entries.length === 0) return;

      setLiveLogState((prev) => ({
        runId,
        pushStarted: (prev.runId === runId && prev.pushStarted) || hasBuildPush(entries),
        entries: mergeBuildRunLogEntries(prev.runId === runId ? prev.entries : [], entries),
      }));
    },
    [logRunId],
  );

  const setupLogEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.on('BuildRunLogsAppended', handleBuildRunLogsAppended);
    },
    [handleBuildRunLogsAppended],
  );

  const removeLogEventListeners = useCallback(
    (hubConnection: RealtimeConnection) => {
      hubConnection.off('BuildRunLogsAppended', handleBuildRunLogsAppended);
    },
    [handleBuildRunLogsAppended],
  );

  const handleRunGroupJoined = useCallback(() => {
    if (!logRunId || joinedLogRunId.current === logRunId) return;
    joinedLogRunId.current = logRunId;

    // Fill the initial GET/subscription gap. The provider refreshes history on reconnect.
    queryClient.invalidateQueries({ queryKey: ['getBuildRunLogs', { id: logRunId }], exact: true });
    queryClient.invalidateQueries({ queryKey: ['getBuildRunRecovery', { id: logRunId }] });
  }, [logRunId, queryClient]);

  useRealtimeGroup({
    groupName: logRunId ? `build-run:${logRunId}` : undefined,
    setupEventListeners: setupLogEventListeners,
    removeEventListeners: removeLogEventListeners,
    onJoinedGroup: handleRunGroupJoined,
    skip: !logRunId || !live,
  });

  return { logs, logEntries, logViewerEntries, pushStarted };
}
