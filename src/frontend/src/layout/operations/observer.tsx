import { useQueryClient } from '@tanstack/react-query';
import { resourceQueryKey } from '@/api/dispatch';
import { updateRunDetails } from '@/hooks/useBackupRunDetail';
import { pickMostAdvancedBuildRun } from '@/features/builds/build-run-state';
import { useCallback, useContext, useEffect, useMemo, useRef } from 'react';
import { useRead } from '@/lib/hooks';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import type { RealtimeConnection } from '@/lib/realtime-connection';
import { usePlatformInventory } from '@/lib/context/app-context';
import { canShowCachedResource } from '@/lib/request-error';
import { OperationScope, type OperationUpdate } from '@/lib/operations';
import { WorkflowObserver } from './workflow-observer';
import { ReceiptDetail } from './receipt-detail';
import { OperationSheet } from '@/components/custom/task-sheet';
import { updateCopyProgress } from '@/components/custom/resource-copies/useResourceCopyGroup';
import { OperationDetails } from './details';
import { BackupDetail, BuildDetail, CopyDetail, ScriptDetail } from './run-details';
import type {
  BackupRestoreRunView,
  BackupRunView,
  BuildRunView,
  OperationReceiptView,
  ResourceCopyProgress,
  ScriptRunView,
} from '@/api/generated/api.types';
import { active, completed, type Row } from './model';

const reads = {
  backupRun: 'getBackupRun',
  backupRestoreRun: 'getBackupRestoreRun',
  scriptRun: 'getScriptRun',
  build: 'getBuildRun',
  copy: 'getResourceCopy',
  pull: 'getOperationReceipt',
  deploy: 'getOperationReceipt',
  stack: 'getOperationReceipt',
  stackRollback: 'getOperationReceipt',
} as const;
const receipt = ['operation', 'OperationReceiptUpdated'] as const;
const subscriptions = {
  backupRun: ['backup-run', 'BackupRunInfoUpdated'],
  backupRestoreRun: ['backup-restore-run', 'BackupRestoreRunInfoUpdated'],
  scriptRun: ['scripts-runs', 'ScriptRunInfoUpdated'],
  build: ['build-runs', 'BuildRunInfoUpdated'],
  copy: ['resource-copy', 'ResourceCopyInfoUpdated'],
  pull: receipt,
  deploy: receipt,
  stack: receipt,
  stackRollback: receipt,
} as const;
const quiet = { retry: false, meta: { suppressErrorToast: true }, refetchOnMount: 'always' as const };

type Snapshot =
  BackupRestoreRunView | BackupRunView | ScriptRunView | BuildRunView | OperationReceiptView | ResourceCopyProgress;
function project(data: Snapshot): OperationUpdate {
  const status = data.status === 'Warning' ? 'SucceededWithWarnings' : data.status;
  const start = ('startedAt' in data ? data.startedAt : undefined) ?? ('queuedAt' in data ? data.queuedAt : undefined);
  const times = start && Number.isFinite(Date.parse(start)) ? { started: Date.parse(start) } : {};
  const end = 'finishedAt' in data ? data.finishedAt : 'completedAt' in data ? data.completedAt : undefined;
  const state = {
    status,
    stage: undefined,
    ...times,
    ...(end && Number.isFinite(Date.parse(end)) && { finished: Date.parse(end) }),
  };
  if ('policyNameSnapshot' in data) return { ...state, name: data.policyNameSnapshot };
  if ('targetVolumeName' in data) return { ...state, name: data.targetVolumeName || 'Host path' };
  if ('scriptName' in data) return { ...state, name: data.scriptName };
  if ('projectNameSnapshot' in data)
    return { ...state, name: data.projectNameSnapshot, platform: data.platformSnapshot?.name ?? undefined };
  if ('restores' in data) return { ...state, name: data.name };
  return {
    ...state,
    name: data.name,
    activityId: data.activityId ?? undefined,
    settled: !!data.finishedAt || (data.kind === 'Pull' && status === 'Unconfirmed'),
    platform: data.platformName ?? undefined,
  };
}

type Props = { showSaved: boolean; row: Row; remove: () => void; refresh: number; connection?: string };
export function Observer(props: Props) {
  const { row } = props;
  if (row.kind === 'workflow' && row.id) return <WorkflowObserver {...props} id={row.id} />;
  if (row.historical && row.kind === 'swarmService' && row.id) return <SwarmAction {...props} id={row.id} />;
  if (!row.id || !(row.kind in reads)) return row.live ? null : <Summary row={row} />;
  return <ObserveRun {...props} id={row.id} kind={row.kind as keyof typeof reads} />;
}

// Swarm records an activity result, without a durable stream or rollout duration.
function SwarmAction({ row, id, remove, connection }: Props & { id: string }) {
  const { selected, report } = useContext(OperationScope)!;
  const { data, error, refetch } = useRead(
    'listOperations',
    { query: { id, kind: 'SwarmService', pageSize: 1 } },
    {
      ...quiet,
      gcTime: 0,
      enabled: !row.historyItem,
    },
  );
  const previous = useRef(connection);
  useEffect(() => {
    if (connection === 'Connected' && previous.current !== connection) void refetch();
    previous.current = connection;
  }, [connection, refetch]);
  const item = data
    ? data.data.items.find(
        (entry) => entry.id === id && entry.kind === 'SwarmService' && entry.resourceId === row.ownerId,
      )
    : row.historyItem;
  const denied = !canShowCachedResource(error) || (!!data && !item);
  useEffect(() => {
    if (denied) remove();
    else if (item)
      report({
        status: item.status,
        activityId: item.activityId ?? undefined,
        name: item.name,
        platform: item.platformName ?? undefined,
      });
    else if (error) report({ status: 'Unconfirmed' });
  }, [denied, item, remove, report, error]);
  if (!selected || denied) return null;
  if (!item) return <Summary row={row} />;
  return (
    <OperationSheet>
      <OperationDetails row={{ ...row, historyItem: item }}>
        <p className="text-sm text-muted-foreground">
          Swarm records the request result without a rollout log. Check service tasks for the current rollout.
        </p>
      </OperationDetails>
    </OperationSheet>
  );
}

function ObserveRun({
  row,
  id,
  kind,
  remove,
  refresh,
  connection,
  showSaved,
}: Props & { id: string; kind: keyof typeof reads }) {
  const { report, selected } = useContext(OperationScope)!;
  const { platforms } = usePlatformInventory();
  const operation = reads[kind];
  const client = useQueryClient();
  const args = useMemo(
    () => (kind === 'scriptRun' ? { id: row.ownerId!, runId: id, query: { summary: true } } : { id }),
    [kind, row.ownerId, id],
  );
  const query = useRead(operation, args, quiet);
  const { refetch, error } = query;
  const live = !!row.live;
  const result = query.data?.data;
  const denied =
    !canShowCachedResource(error) ||
    (!!result &&
      (result.id !== id ||
        ('scriptId' in result && result.scriptId !== row.ownerId) ||
        ('buildProjectId' in result && result.buildProjectId !== row.ownerId) ||
        ('backupPolicyId' in result && result.backupPolicyId !== row.ownerId) ||
        ('sourceId' in result && !!row.ownerId && result.sourceId !== row.ownerId)));
  const data = denied ? undefined : query.data?.data;
  const platformId =
    data &&
    ('targetPlatformId' in data
      ? data.targetPlatformId
      : 'platformId' in data
        ? data.platformId
        : 'sourceSnapshot' in data && 'platformId' in data.sourceSnapshot
          ? data.sourceSnapshot.platformId
          : undefined);
  const platform = platforms?.find((p) => p.id === platformId)?.name;
  const [group, event] = subscriptions[kind];
  const groupId = kind === 'build' || kind === 'scriptRun' ? row.ownerId : id;
  const receive = useCallback(
    (value: Snapshot, action?: string) => {
      if (value.id !== id) return;
      if (action === 'delete') {
        void refetch({ cancelRefetch: false });
        return;
      }
      if ('backupPolicyId' in value || 'backupRunId' in value) {
        updateRunDetails(client, value);
        return;
      }
      if ('restores' in value) {
        updateCopyProgress(client, value);
        return;
      }
      const queryKey = resourceQueryKey(operation, args);
      const current = client.getQueryData<{ data: Snapshot }>(queryKey)?.data;
      if (
        !current ||
        ('scriptId' in value && value.scriptId !== groupId) ||
        ('buildProjectId' in value && value.buildProjectId !== groupId)
      )
        return;
      if ('scriptId' in current && current.finishedAt && 'scriptId' in value && !value.finishedAt) return;
      if ('targetId' in current && current.finishedAt) return;
      const snapshot =
        'buildProjectId' in value && 'buildProjectId' in current
          ? pickMostAdvancedBuildRun(current, value)
          : 'scriptId' in value
            ? { ...value, codeSnapshot: null, logs: null }
            : value;
      // A late HTTP read must not replace a newer snapshot.
      void client.cancelQueries({ queryKey, exact: true });
      client.setQueryData(queryKey, { data: snapshot });
    },
    [id, refetch, operation, client, args, groupId],
  );
  const following = active(row) || (row.status === 'Unconfirmed' && !row.settled);
  const { isConnected } = useRealtimeGroup({
    groupName: groupId ? group + ':' + groupId : undefined,
    enabled: (!live || !!row.cancellation) && following && !!data,
    setupEventListeners: useCallback(
      (hub: RealtimeConnection) => {
        hub.on(event, receive);
      },
      [event, receive],
    ),
    removeEventListeners: useCallback(
      (hub: RealtimeConnection) => {
        hub.off(event, receive);
      },
      [event, receive],
    ),
    onSubscriptionError: () => void refetch({ cancelRefetch: false }),
  });

  // Opening the list is a local read. Reconcile only the affected attempt
  // on stream settlement, cancellation, lost connectivity or access changes.
  const previous = useRef({ selected, connection, live, refresh, status: row.status, cancellation: row.cancellation });
  useEffect(() => {
    const before = previous.current;
    previous.current = { selected, connection, live, refresh, status: row.status, cancellation: row.cancellation };
    // Crash recovery can change a pull's result solely by passage of time.
    const pastDeadline = kind === 'pull' && Date.now() >= row.started + 10 * 60_000;
    const fallback =
      refresh !== before.refresh &&
      following &&
      (!live || !!row.cancellation) &&
      (!isConnected || !!error || pastDeadline);
    const streamEnded =
      before.live && before.status !== row.status && !active(row) && !(data && 'targetId' in data && data.finishedAt);
    if (
      !denied &&
      (fallback ||
        streamEnded ||
        (selected && !before.selected && !live && !isConnected) ||
        (connection === 'Connected' && before.connection !== connection) ||
        (row.cancellation && row.cancellation !== 'pending' && row.cancellation !== before.cancellation))
    ) {
      void refetch({ cancelRefetch: false });
    }
  }, [selected, connection, live, refresh, row, refetch, isConnected, error, denied, following, kind, data]);

  useEffect(() => {
    if (denied) {
      // A refetch error can leave the prior successful value in React Query.
      // Evict the denied attempt including any detail previously opened.
      const identity = kind === 'scriptRun' ? { id: row.ownerId, runId: id } : { id };
      client.removeQueries({ queryKey: [operation, identity] });
      if (['scriptRun', 'backupRun', 'backupRestoreRun', 'build'].includes(kind)) {
        client.removeQueries({ queryKey: [operation + 'Logs', identity] });
      }
      if (operation === 'getOperationReceipt') client.removeQueries({ queryKey: ['getOperationLogs', { id }] });
      if (result && 'activityId' in result && result.activityId)
        client.removeQueries({ queryKey: ['getActivity', { id: result.activityId }] });
      remove();
      return;
    }
    // A runtime error may leave a claim for Core recovery. The progress
    // stream cannot settle that claim or stop its receipt subscription.
    const failedStream = operation === 'getOperationReceipt' && row.status === 'Failed' && !row.settled;
    if (error || !data) {
      if (failedStream && error) report({ status: 'Unconfirmed' }, true);
      if (!live && error && active(row)) report({ status: 'Unconfirmed' });
      return;
    }
    const update = project(data);
    const next = { ...row, ...update };
    if (failedStream && 'targetId' in data && !data.finishedAt && active(next)) {
      report({ ...update, error: undefined }, true);
      return;
    }
    if (live) {
      // Preserve the open stream's detailed output. Hand off when the server
      // identifies an ambiguous failure or confirms a cancellation race.
      const handoff =
        (row.status === 'Failed' && (update.status === 'Unconfirmed' || completed(next))) ||
        (!!row.cancellation && !active(next));
      if (!handoff) {
        if (platform && !row.platform) report({ platform });
        if (update.activityId && row.activityId !== update.activityId) report({ activityId: update.activityId });
        return;
      }
    }
    // An admission read may predate the final stream frame. Copy cleanup
    // legitimately follows a failed or cancelled attempt.
    if (!active(row) && row.status !== 'Unconfirmed' && active(next) && next.status !== 'Cleaning') return;
    if (completed(row) && next.status === 'Unconfirmed' && !next.settled) return;
    report({ ...update, platform: update.platform ?? platform }, live);
  }, [denied, remove, report, error, data, live, platform, row, client, id, kind, operation, result]);

  if (denied || (row.live && !showSaved) || !selected) return null;
  if (!data || error)
    return (
      <Summary row={row}>
        {error && <p>Details are unavailable. Check your connection and reopen this operation.</p>}
      </Summary>
    );
  if (!active(row) && row.status !== 'Unconfirmed' && active({ ...row, ...project(data) }))
    return <Summary row={row} />;
  if ('targetId' in data) return <ReceiptDetail row={row} receipt={data} refresh={refresh} remove={remove} />;
  if ('restores' in data) return <CopyDetail row={row} run={data} />;
  if ('scriptId' in data) return <ScriptDetail row={row} run={data} />;
  if ('buildProjectId' in data) return <BuildDetail row={row} run={data} />;
  return <BackupDetail row={row} run={data} />;
}

function Summary({ row, children }: { row: Row; children?: React.ReactNode }) {
  const check =
    row.kind === 'pull'
      ? 'Images on the target platform'
      : ['backupRun', 'backupRestoreRun', 'scriptRun', 'build'].includes(row.kind)
        ? 'Runs'
        : 'Activities';
  return (
    <OperationSheet>
      <OperationDetails row={row}>
        <div className="space-y-3 text-sm wrap-anywhere">
          {row.id && <p className="text-muted-foreground">Operation {row.id}</p>}
          {row.status === 'Unconfirmed' ? (
            <p>Citadel couldn’t confirm the outcome. Check {check} before retrying.</p>
          ) : row.status === 'Failed' ? (
            <p role="alert">{row.error ?? 'The operation failed. Check ' + check + ' for details.'}</p>
          ) : null}
          {children}
        </div>
      </OperationDetails>
    </OperationSheet>
  );
}
