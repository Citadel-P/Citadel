import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { OperationLogPage, OperationReceiptView } from '@/api/generated/api.types';
import { resourceQueryKey } from '@/api/dispatch';
import { useRead } from '@/lib/hooks';
import { canShowCachedResource } from '@/lib/request-error';
import { useRealtimeContext } from '@/lib/context/realtime-context';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import type { RealtimeConnection } from '@/lib/realtime-connection';
import { PolicyFindings } from '@/components/custom/policy-findings';
import { OperationOutput } from '@/components/custom/task-progress';
import type { LogEntry, LogViewerProps } from '@/components/custom/log-viewer';
import { Button } from '@/components/ui/button';

const options = { gcTime: 0, retry: false, meta: { suppressErrorToast: true }, refetchOnMount: 'always' as const };

type CachedLogs = { data: OperationLogPage };

// The receipt owns a single append-only sequence. HTTP refreshes and socket
// snapshots both replace only the overlapping tail, preserving earlier pages.
function mergeLogs(previous: unknown, incoming: unknown) {
  const prior = (previous as CachedLogs | undefined)?.data;
  const next = (incoming as CachedLogs).data;
  if (prior?.expired && prior.id === next.id) return previous;
  if (!prior?.entries.length || prior.id !== next.id || next.expired) return incoming;
  const first = prior.entries[0].sequence;
  const last = prior.entries.at(-1)!.sequence;
  if (!next.entries.length) return previous;
  const start = next.entries[0].sequence;
  const end = next.entries.at(-1)!.sequence;
  if (start <= first && end >= last) return incoming;
  if (start >= first && end <= last) return previous;
  const entries = [
    ...prior.entries.filter((e) => e.sequence < start),
    ...next.entries,
    ...prior.entries.filter((e) => e.sequence > end),
  ];
  return { data: { ...next, entries, hasMore: start < first ? next.hasMore : prior.hasMore } };
}

function toLogs(page?: OperationLogPage) {
  return (
    page?.entries.map<LogEntry>(({ message, severity, createdAt }) => ({
      message,
      timestamp: createdAt,
      severity: severity === 'error' || severity === 'warning' || severity === 'success' ? severity : undefined,
    })) ?? []
  );
}

type Receipt = Pick<OperationReceiptView, 'id' | 'finishedAt'>;

export function useOperationLogs(receipt: Receipt, running: boolean, refresh: number, remove: () => void) {
  const { id, finishedAt } = receipt;
  const { groups } = useRealtimeContext();
  const groupName = 'operation-logs:' + id;
  const client = useQueryClient();
  const key = useMemo(() => resourceQueryKey('getOperationLogs', { id }), [id]);
  const [before, setBefore] = useState<number>();
  const latest = useRead(
    'getOperationLogs',
    { id },
    {
      ...options,
      structuralSharing: mergeLogs,
      // A receipt can settle while the writer is still draining. Follow the
      // Backup Run fallback only for recent settlements without a live group.
      refetchInterval: ({ state }) => {
        const page = state.data?.data;
        if (
          !finishedAt ||
          groups?.isGroupLive(groupName) ||
          !canShowCachedResource(state.error) ||
          page?.expired ||
          page?.entries.at(-1)?.kind === 'terminal'
        )
          return false;
        const age = Date.now() - Date.parse(finishedAt);
        return age >= -120000 && age < 120000 ? (age < 5000 ? 1000 : 5000) : false;
      },
    },
  );
  const older = useRead('getOperationLogs', { id, query: { before } }, { ...options, enabled: before != null });
  const full = useRead('getOperationLogs', { id, query: { all: true } }, { ...options, enabled: false });
  const denied = [latest, older, full].some((result) => !canShowCachedResource(result.error));
  const { refetch } = latest;
  const receive = useCallback(
    (page: OperationLogPage) => {
      if (page.id !== id) return;
      void client.cancelQueries({ queryKey: key, exact: true });
      client.setQueryData(key, { data: page });
    },
    [client, id, key],
  );
  const { isConnected } = useRealtimeGroup({
    groupName,
    enabled: !denied,
    setupEventListeners: useCallback((hub: RealtimeConnection) => hub.on('OperationLogsUpdated', receive), [receive]),
    removeEventListeners: useCallback((hub: RealtimeConnection) => hub.off('OperationLogsUpdated', receive), [receive]),
    onSubscriptionError: () => void refetch({ cancelRefetch: false }),
  });
  const previous = useRef({ refresh, running });
  useEffect(() => {
    const prior = previous.current;
    previous.current = { refresh, running };
    if (denied) {
      client.removeQueries({ queryKey: key });
      client.removeQueries({ queryKey: ['getOperationReceipt', { id }] });
      remove();
    } else if (!isConnected && ((running && prior.refresh !== refresh) || (prior.running && !running))) {
      void refetch({ cancelRefetch: false });
    }
  }, [client, key, id, denied, refresh, running, refetch, remove, isConnected]);

  const page = older.data?.data;
  useEffect(() => {
    if (denied || !page || page.id !== id) return;
    client.setQueryData<{ data: OperationLogPage }>(key, (current) => {
      if (!current) return current;
      if (page.expired) return { data: page };
      if (current.data.entries[0]?.sequence !== before) return current;
      if (!page.entries.length) return { data: { ...current.data, hasMore: false } };
      return { data: page };
    });
  }, [page, client, id, key, before, denied]);
  const data = denied || latest.data?.data.id !== id ? undefined : latest.data.data;
  const { refetch: readFull } = full;
  const loadAll = useCallback(async () => {
    const result = await readFull({ cancelRefetch: false });
    if (result.error || result.data?.data.id !== id || !client.getQueryState(key)) return;
    const merged = client.setQueryData<CachedLogs>(key, { data: result.data.data });
    return toLogs(merged?.data);
  }, [readFull, client, key, id]);
  // If a reconnect skipped a whole page, fill that gap before reporting
  // search results or offering the output for download.
  const gap =
    !!data?.entries.length && data.entries.at(-1)!.sequence - data.entries[0].sequence + 1 !== data.entries.length;
  useEffect(() => {
    if (gap) void loadAll();
  }, [gap, loadAll]);
  return {
    data,
    loadAll: data?.hasMore || gap ? loadAll : undefined,
    fullLoading: full.isFetching,
    fullError: full.error,
    loading: latest.isLoading,
    error: latest.error,
    denied,
    retry: () => void refetch(),
    earlier: data?.hasMore && (
      <Button
        variant="outline"
        size="xs"
        disabled={older.isFetching}
        onClick={() => {
          const cursor = data.entries[0]?.sequence;
          if (cursor === before) void older.refetch();
          else setBefore(cursor);
        }}>
        {older.isFetching ? 'Loading…' : older.error ? 'Retry earlier logs' : 'Load earlier'}
      </Button>
    ),
  };
}

export function ReceiptOutput({
  output,
  running,
  status,
  pull,
  lineLink,
}: {
  output: ReturnType<typeof useOperationLogs>;
  running: boolean;
  status: string;
  pull?: boolean;
  lineLink?: LogViewerProps['lineLink'];
}) {
  const { data, loading, denied, error, retry, earlier, loadAll, fullLoading, fullError } = output;
  const logs = useMemo(() => toLogs(data), [data]);
  // Line numbers count from the beginning, never from a paginated tail.
  useEffect(() => {
    if (lineLink?.line && !running && !denied && data?.hasMore && loadAll) void loadAll();
  }, [lineLink?.line, running, denied, data?.hasMore, loadAll]);
  if (denied) return null;
  const failed = status === 'Failed';
  const uncertain = status === 'Unconfirmed';
  const last = data?.entries.at(-1);
  const outcome = last?.kind === 'terminal' ? last : undefined;
  const policyFindings = data?.entries.filter((entry) => entry.kind === 'policy').map((entry) => entry.message) ?? [];
  const failure = uncertain
    ? pull
      ? 'Citadel could not confirm the outcome. Check Images on the target platform before retrying.'
      : 'Citadel could not confirm the outcome. Check Activities before retrying.'
    : failed
      ? outcome?.severity === 'error'
        ? outcome.message
        : (logs.reduce<string | undefined>(
            (prior, entry) => (entry.severity === 'error' ? entry.message : prior),
            undefined,
          ) ?? 'Operation failed.')
      : undefined;
  return (
    <>
      {failure && (
        <p role="alert" className="border-l-2 border-destructive pl-3 text-sm text-destructive wrap-anywhere">
          {failure}
        </p>
      )}
      <PolicyFindings findings={policyFindings} expanded={false} />
      <OperationOutput
        logs={logs}
        live={running}
        lineLink={!running && !loadAll ? lineLink : undefined}
        failed={failed}
        loadAll={loadAll}
        emptyMessage={
          loading
            ? 'Loading logs…'
            : error
              ? 'Logs unavailable.'
              : data?.expired
                ? 'Logs expired after 30 days.'
                : running
                  ? 'Waiting for output…'
                  : 'No saved output for this operation.'
        }>
        {fullLoading && (
          <span role="status" className="text-xs text-muted-foreground">
            Loading all logs…
          </span>
        )}
        {fullError && loadAll && (
          <Button variant="outline" size="xs" onClick={() => void loadAll()}>
            Retry full logs
          </Button>
        )}
        {error ? (
          <Button variant="outline" size="xs" onClick={retry}>
            Retry logs
          </Button>
        ) : (
          earlier
        )}
      </OperationOutput>
      {last?.truncated && (
        <p role="status" className="text-xs text-muted-foreground">
          Logs truncated. Some output was omitted.
        </p>
      )}
      {last && !running && !outcome && (
        <p className="text-xs text-muted-foreground">The saved log has no final entry.</p>
      )}
    </>
  );
}
