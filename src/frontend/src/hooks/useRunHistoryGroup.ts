import { useCallback } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import type { RealtimeConnection } from '@/lib/realtime-connection';
import { useRealtimeGroup } from './useRealtimeGroup';

type Run = { id: string; queuedAt: string };
type RunHistoryOptions<T extends Run> = {
  groupName: string;
  eventName: string;
  operation: 'listBuildRuns' | 'listBackupRuns' | 'listBackupRestoreRuns';
  readArgs: object;
  onUpdate: (run: T, action: string, sourceGroup?: string) => void;
  merge?: (previous: T, incoming: T) => T;
  matches?: (run: T) => boolean;
};

export function useRunHistoryGroup<T extends Run>({
  groupName,
  eventName,
  operation,
  readArgs,
  onUpdate,
  merge,
  matches,
}: RunHistoryOptions<T>) {
  const client = useQueryClient();
  type History = { data: { runs: T[] } };

  // A new subscription has no deletion events for runs removed while offline.
  const receiveWindow = useCallback(
    ({ group, ids }: { group: string; ids: string[] }) => {
      if (group !== groupName) return;
      const queryKey = [operation, readArgs];
      void client.cancelQueries({ queryKey, exact: true });
      const retained = new Set(ids);
      client.setQueryData<History>(queryKey, (current) => ({
        data: { runs: (current?.data.runs ?? []).filter((run) => retained.has(run.id)) },
      }));
    },
    [client, groupName, operation, readArgs],
  );

  const receive = useCallback(
    (run: T, action: string, sourceGroup?: string) => {
      if (action !== 'delete' && matches && !matches(run)) return;
      const queryKey = [operation, readArgs];
      if (client.getQueryState(queryKey)?.fetchStatus === 'fetching') {
        void client.cancelQueries({ queryKey, exact: true });
      }
      client.setQueryData<History>(queryKey, (current) => {
        const rows = current?.data.runs ?? [];
        const index = rows.findIndex((row) => row.id === run.id);
        if (action === 'delete') {
          return index < 0 ? current : { data: { runs: rows.filter((row) => row.id !== run.id) } };
        }
        if (index >= 0) {
          const updated = merge ? merge(rows[index], run) : run;
          if (updated === rows[index]) return current;
          const runs = [...rows];
          runs[index] = updated;
          return { data: { runs } };
        }
        const runs = [run, ...rows].sort((a, b) => b.queuedAt.localeCompare(a.queuedAt) || b.id.localeCompare(a.id));
        return { data: { runs } };
      });
      onUpdate(run, action, sourceGroup);
    },
    [client, operation, readArgs, merge, matches, onUpdate],
  );

  const setupEventListeners = useCallback(
    (connection: RealtimeConnection) => {
      connection.on('RunHistoryWindow', receiveWindow);
      connection.on(eventName, receive);
    },
    [eventName, receive, receiveWindow],
  );
  const removeEventListeners = useCallback(
    (connection: RealtimeConnection) => {
      connection.off('RunHistoryWindow', receiveWindow);
      connection.off(eventName, receive);
    },
    [eventName, receive, receiveWindow],
  );
  useRealtimeGroup({ groupName, setupEventListeners, removeEventListeners });
}
