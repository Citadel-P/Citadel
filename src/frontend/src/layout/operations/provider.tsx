import { useCallback, useContext, useEffect, useMemo, useReducer, type ReactNode } from 'react';
import { jwtDecode } from 'jwt-decode';
import { useAuthContext } from '@/features/auth/auth-context';
import { useApiClientContext } from '@/api/api-client-context';
import { PlatformContext } from '@/lib/context/app-context';
import { useRealtimeContext } from '@/lib/context/realtime-context';
import { Operations, CopyCancellations, OperationScope, type OperationUpdate } from '@/lib/operations';
import { randomUuid } from '@/lib/utils';
import { LiveTask } from '@/components/custom/task-sheet';
import { LiveDetails } from './details';
import { Observer } from './observer';
import { active, completed, historyKinds, loadRows, pinLimit, saveRows, startRow, updateRow, type Row } from './model';
import { useWorkflowRunUpdates, WorkflowRunSubscription } from '@/features/workflows/hooks/useWorkflowRunsGroup';
import { PanelContext } from './panel-context';

type State = { rows: Row[]; selected?: string; open: boolean };
type Action =
  | { type: 'inspect'; row: Row }
  | { type: 'add'; row: Row; select: boolean }
  | { type: 'report'; key: string; change: OperationUpdate; detach?: boolean; now: number }
  | { type: 'remove'; key: string }
  | { type: 'select' | 'restore'; key: string }
  | { type: 'clear' }
  | { type: 'close' }
  | { type: 'minimize' }
  | { type: 'hide' | 'pin'; key: string }
  | { type: 'toggle' };

function reduce(state: State, action: Action): State {
  const { rows, selected } = state;
  switch (action.type) {
    case 'inspect': {
      const row = rows.find((item) => item.id === action.row.id && item.kind === action.row.kind) ?? action.row;
      return {
        ...state,
        selected: row.key,
        open: false,
        rows: [
          { ...row, minimized: false, inspecting: true, historyItem: action.row.historyItem },
          ...rows.filter((item) => item.key !== row.key && (!item.historical || item.minimized)),
        ],
      };
    }
    case 'toggle':
      return { ...state, open: !state.open };
    case 'clear':
      return { ...state, rows: rows.filter((row) => !completed(row)) };
    case 'pin': {
      const row = rows.find((item) => item.key === action.key);
      if (!row || (!row.pinned && rows.filter((item) => item.pinned).length >= pinLimit)) return state;
      return { ...state, rows: rows.map((item) => (item === row ? { ...row, pinned: !row.pinned } : item)) };
    }
    case 'remove':
      return {
        ...state,
        rows: rows.filter((row) => row.key !== action.key),
        selected: selected === action.key ? undefined : selected,
      };
    case 'report': {
      const row = rows.find((row) => row.key === action.key);
      if (!row) return state;
      const next = updateRow(
        action.detach ? { ...row, live: undefined } : row,
        action.change,
        selected === row.key || !!row.minimized,
        action.now,
      );
      return next === row ? state : { ...state, rows: rows.map((item) => (item === row ? next : item)) };
    }
    case 'add':
    case 'select':
    case 'restore':
    case 'hide':
    case 'minimize':
    case 'close': {
      if (action.type === 'add' && action.row.id && rows.some((r) => r.id === action.row.id)) return state;
      let next = selected;
      if (action.type === 'add' && action.select) next = action.row.key;
      if (action.type === 'select' || action.type === 'restore') next = action.key;
      if (action.type === 'close' || action.type === 'minimize') next = undefined;
      const kept = rows
        .map((row) => {
          if (action.type === 'minimize' && row.key === selected) return { ...row, minimized: true };
          if (action.type === 'hide' && row.key === action.key) return { ...row, minimized: false, pinned: false };
          if (action.type === 'select' && row.key === next) return { ...row, minimized: false, inspecting: true };
          if (row.key === next && row.minimized) return { ...row, minimized: false };
          if (row.historyItem && row.key !== next && !row.historical) return { ...row, historyItem: undefined };
          return row;
        })
        .filter((row) => !row.historical || row.key === next || row.minimized)
        // Keep the final live frame until its own sheet or card is dismissed.
        .map((row) =>
          row.live && row.key !== next && !row.minimized && !active(row) ? { ...row, live: undefined } : row,
        );
      return {
        selected: next,
        open: false,
        rows:
          action.type === 'add'
            ? [action.row, ...kept.filter((r, i) => i < 49 || !completed(r) || r.minimized || r.pinned)]
            : kept,
      };
    }
  }
}

export function OperationsProvider({ children }: { children: ReactNode }) {
  const { accessToken } = useAuthContext();
  const { apiClient } = useApiClientContext();
  if (!accessToken) return children;
  const { iss, sub } = jwtDecode(accessToken);
  if (!sub) return children;
  const actor = JSON.stringify([apiClient.baseUrl, iss, sub]);
  return (
    <Session key={actor} actor={actor}>
      {children}
    </Session>
  );
}

function Session({ actor, children }: { actor: string; children: ReactNode }) {
  const [state, dispatch] = useReducer(reduce, actor, (actor): State => ({ rows: loadRows(actor), open: false }));
  const platform = useContext(PlatformContext)?.currentPlatform;
  const { groups } = useRealtimeContext();
  const [refresh, tick] = useReducer((x) => x + 1, 0);
  const operations = useMemo<React.ContextType<typeof Operations>>(
    () => ({
      inspectWorkflow(id, minimize = false) {
        dispatch({
          type: 'inspect',
          row: { kind: 'workflow', id, key: randomUuid(), historical: true, started: Date.now(), status: 'Checking' },
        });
        if (minimize) dispatch({ type: 'minimize' });
      },
      inspect(item) {
        const kind = historyKinds[item.kind];
        if (!kind) return;
        dispatch({
          type: 'inspect',
          row: {
            kind,
            id: item.id,
            ownerId: item.resourceId,
            name: item.name,
            platform: item.platformName ?? undefined,
            started: Date.parse(item.startedAt),
            key: randomUuid(),
            historical: true,
            historyItem: item,
            activityId: item.activityId ?? undefined,
            status: kind === 'swarmService' ? item.status : 'Checking',
          },
        });
      },
      start(type, task) {
        const params =
          task.kind === 'pull'
            ? { ...task, payload: { ...task.payload, platformId: task.payload.platformId ?? platform?.id } }
            : task;
        const row = startRow(
          type,
          params,
          params.kind === 'pull' && params.payload.platformId === platform?.id ? platform?.name : undefined,
        );
        dispatch({ type: 'add', row, select: true });
      },
      track(...[kind, id, ownerId]) {
        dispatch({
          type: 'add',
          row: { kind, id, ownerId, key: randomUuid(), started: Date.now(), status: 'Checking' },
          select: kind !== 'copy',
        });
      },
    }),
    [platform?.id, platform?.name],
  );
  const { rows, selected, open } = state;
  // All workflow attempts share one actor-scoped subscription.
  const trackingWorkflow = rows.some(
    (row) => row.kind === 'workflow' && (selected === row.key || row.minimized || active(row) || !row.settled),
  );
  const workflows = useWorkflowRunUpdates(trackingWorkflow);
  useEffect(() => saveRows(actor, rows), [actor, rows]);
  // One fallback clock for disconnected subscriptions and recovery deadlines.
  const follow = rows.some(
    (row) =>
      row.id &&
      (!row.live || row.cancellation || (row.historyLimited && row.key === selected)) &&
      (active(row) || (row.status === 'Unconfirmed' && !row.settled)),
  );
  useEffect(() => {
    if (!follow) return;
    const timer = window.setInterval(tick, 30000);
    window.addEventListener('online', tick);
    return () => {
      window.clearInterval(timer);
      window.removeEventListener('online', tick);
    };
  }, [follow]);
  const copies = useMemo(
    () =>
      new Map(
        rows.flatMap(({ key, kind, id, cancellation }) =>
          kind === 'copy' && id
            ? [
                [
                  id,
                  {
                    cancellation,
                    report: (change: OperationUpdate) => dispatch({ type: 'report', key, change, now: Date.now() }),
                  },
                ] as const,
              ]
            : [],
        ),
      ),
    [rows],
  );
  const panel = useMemo(() => ({ rows, open, dispatch }), [rows, open]);
  return (
    <Operations.Provider value={operations}>
      <PanelContext.Provider value={panel}>
        <WorkflowRunSubscription.Provider value={trackingWorkflow}>
          <CopyCancellations.Provider value={copies}>{children}</CopyCancellations.Provider>
        </WorkflowRunSubscription.Provider>
        {rows.map((row) => (
          <Attempt
            key={row.key}
            row={row}
            selected={selected === row.key}
            dispatch={dispatch}
            refresh={refresh}
            connection={
              row.kind === 'workflow' ? (workflows.isConnected ? 'Connected' : 'Disconnected') : groups?.connectionState
            }
          />
        ))}
      </PanelContext.Provider>
    </Operations.Provider>
  );
}

function Attempt({
  row,
  selected,
  dispatch,
  refresh,
  connection,
}: {
  row: Row;
  selected: boolean;
  dispatch: React.Dispatch<Action>;
  refresh: number;
  connection?: string;
}) {
  const key = row.key;
  const report = useCallback(
    (change: OperationUpdate, detach?: boolean) => dispatch({ type: 'report', key, change, detach, now: Date.now() }),
    [dispatch, key],
  );
  const remove = useCallback(() => dispatch({ type: 'remove', key }), [dispatch, key]);
  const close = useCallback(() => dispatch({ type: 'close' }), [dispatch]);
  const minimize = useCallback(() => dispatch({ type: 'minimize' }), [dispatch]);
  const operationId =
    row.kind === 'swarmNodeAgents' || (row.kind === 'swarmService' && !row.historical) ? undefined : row.id;
  const value = useMemo(
    () => ({
      selected,
      inspecting: row.kind === 'workflow' || row.inspecting,
      report,
      close,
      minimize,
      operationId,
      activityId: row.activityId,
      cancellation: row.cancellation,
    }),
    [selected, row.kind, row.inspecting, report, close, minimize, operationId, row.cancellation, row.activityId],
  );
  // Image pulls intentionally retain only milestones. Keep their live
  // layer view. Long workload streams can switch to paged server output.
  const showSaved = !!row.id && !!row.historyLimited && ['deploy', 'stack', 'stackRollback'].includes(row.kind);
  return (
    <>
      {row.live && (
        <OperationScope.Provider
          value={
            showSaved
              ? { ...value, selected: false }
              : selected && row.inspecting
                ? { ...value, renderDetails: (props) => <LiveDetails row={row} {...props} /> }
                : value
          }>
          <LiveTask {...row.live} />
        </OperationScope.Provider>
      )}
      <OperationScope.Provider value={value}>
        <Observer row={row} remove={remove} refresh={refresh} connection={connection} showSaved={showSaved} />
      </OperationScope.Provider>
    </>
  );
}
