import { randomUuid } from '@/lib/utils';
import type { TaskSpec } from '@/components/custom/task-sheet';
import type { OperationHistoryItem } from '@/api/generated/api.types';
import type { ResourceType } from '@/api/types';
import { operationsKey, type OperationUpdate } from '@/lib/operations';
import { labels, type Kind } from '@/components/custom/operation-visuals';

export { labels, type Kind };

export const historyKinds: Partial<Record<string, Kind>> = {
  Pull: 'pull',
  Stack: 'stack',
  Rollback: 'stackRollback',
  Deployment: 'deploy',
  Script: 'scriptRun',
  Build: 'build',
  Backup: 'backupRun',
  Restore: 'backupRestoreRun',
  Copy: 'copy',
  SwarmService: 'swarmService',
};
export const pinLimit = 2;
export type Row = OperationUpdate & {
  key: string;
  kind: Kind;
  started: number;
  status: string;
  ownerId?: string;
  historical?: boolean;
  historyItem?: OperationHistoryItem;
  inspecting?: boolean;
  minimized?: boolean;
  pinned?: boolean;
  live?: { type: ResourceType; task: TaskSpec };
};
export const failed = (row: Row) =>
  ['Failed', 'TimedOut', 'Rejected', 'Interrupted', 'Unconfirmed'].includes(row.status);
export const completed = (row: Row) =>
  ['Succeeded', 'SucceededWithWarnings', 'Cancelled', 'Cleaned'].includes(row.status) ||
  (row.kind === 'swarmService' && ['Information', 'Warning'].includes(row.status));
export const active = (row: Row) => !failed(row) && !completed(row);
const stages = {
  prepare: 'Preparing',
  image: 'Pulling image',
  pull: 'Downloading',
  register: 'Registering image',
  configure: 'Configuring',
  apply: 'Applying',
  save: 'Saving',
};
export function description(row: Row) {
  if (active(row) && (row.status === 'Cancelling' || row.cancellation === 'requested')) return 'Cancellation requested';
  if (active(row) && row.cancellation === 'unknown') return 'Cancellation unconfirmed';
  if (row.status === 'SucceededWithWarnings' || (row.status === 'Succeeded' && row.warning))
    return 'Completed with warnings';
  if (row.status === 'Review') return 'Waiting for copy to start';
  if (active(row) && row.stage)
    return Object.hasOwn(stages, row.stage)
      ? stages[row.stage as keyof typeof stages]
      : row.stage.replace(/([a-z])([A-Z])/g, '$1 $2');
  return row.status.replace(/([a-z])([A-Z])/g, '$1 $2');
}

export function startRow(type: ResourceType, task: TaskSpec, platform?: string): Row {
  const { name, imageTag, platformName, id, policyId } = task.payload as Record<string, unknown>;
  return {
    key: randomUuid(),
    kind: task.kind as Kind,
    live: { type, task },
    name: String(name ?? imageTag ?? type),
    platform: typeof platformName === 'string' ? platformName : platform,
    ownerId: typeof policyId === 'string' ? policyId : typeof id === 'string' ? id : undefined,
    started: Date.now(),
    status: 'Starting',
  };
}

export function updateRow(row: Row, change: OperationUpdate, selected: boolean, now: number): Row {
  // A subsequent frame must never redirect the viewer or cancellation to a different attempt.
  if (change.id && row.id && row.id !== change.id) return row;
  const next = { ...row, ...change };
  if (next.error) next.error = next.error.slice(0, 2048);
  if (next.stage) next.stage = next.stage.slice(0, 160);
  if (active(next)) delete next.finished;
  else {
    next.finished ??= now;
    if (next.status !== 'Unconfirmed') delete next.cancellation;
    if (!selected || (next.id && next.status === 'Unconfirmed')) delete next.live;
  }
  return (Object.keys(next) as (keyof Row)[]).every((k) => Object.is(row[k], next[k])) &&
    Object.keys(row).length === Object.keys(next).length
    ? row
    : next;
}

const uuid = '[a-f0-9]{8}-(?:[a-f0-9]{4}-){3}[a-f0-9]{12}';
const native = new RegExp('^' + uuid + '$', 'i');
const ids: Partial<Record<Kind, RegExp>> = {
  swarmService: native,
  pull: new RegExp('^pull-' + uuid + '$', 'i'),
  deploy: new RegExp('^deployment-' + uuid + '-[0-9]+$', 'i'),
  stack: new RegExp('^stack-' + uuid + '-[0-9]+$', 'i'),
  stackRollback: new RegExp('^stack-' + uuid + '-[0-9]+$', 'i'),
  backupRun: native,
  backupRestoreRun: native,
  workflow: native,
  scriptRun: native,
  build: native,
  copy: native,
};
const valid = (value: unknown, pattern?: RegExp): value is string =>
  typeof value === 'string' && !!pattern?.test(value);

// Only references and card preferences survive a reload. Recheck each attempt under the current actor.
export function saveRows(actor: string, rows: Row[]) {
  try {
    const refs = rows
      .filter((row) => !row.historical || row.minimized)
      .filter((row) => row.id || !completed(row))
      .sort(
        (a, b) =>
          Number(completed(a)) - Number(completed(b)) ||
          Number(!!(b.minimized || b.pinned)) - Number(!!(a.minimized || a.pinned)),
      )
      .slice(0, 100)
      .map(({ kind, id, ownerId, started, cancellation, minimized, pinned, historical }) => ({
        minimized: minimized || undefined,
        pinned: pinned || undefined,
        historical: historical || undefined,
        kind,
        id: valid(id, ids[kind]) ? id : undefined,
        ownerId: valid(ownerId, native) ? ownerId : undefined,
        started,
        cancellation: cancellation === 'requested' ? 'requested' : cancellation ? 'unknown' : undefined,
      }));
    sessionStorage.setItem(operationsKey, JSON.stringify({ actor, refs }));
  } catch {
    // Private browsing can disable storage. In-memory tracking still works.
  }
}
export function loadRows(actor: string): Row[] {
  try {
    const saved = JSON.parse(sessionStorage.getItem(operationsKey) ?? 'null');
    if (saved?.actor !== actor || !Array.isArray(saved.refs)) return [];
    const seen = new Set<string>();
    let pins = 0;
    return saved.refs.slice(0, 100).flatMap((ref: Row) => {
      if (!ref || typeof ref !== 'object') return [];
      const { kind, id, ownerId, started, cancellation } = ref;
      if (
        typeof kind !== 'string' ||
        !Object.hasOwn(labels, kind) ||
        (kind === 'workflow' && !id) ||
        !Number.isFinite(started) ||
        (kind === 'swarmService' && id && !(ref.historical === true && ref.minimized === true)) ||
        (id !== undefined && (!valid(id, ids[kind]) || seen.has(kind + id))) ||
        (ownerId !== undefined && !valid(ownerId, native)) ||
        (id && ['scriptRun', 'build', 'backupRestoreRun', 'backupRun'].includes(kind) && !ownerId)
      )
        return [];
      if (id) seen.add(kind + id);
      const minimized = ref.minimized === true;
      const pinned = ref.pinned === true && pins < pinLimit;
      if (pinned) pins++;
      return [
        {
          kind,
          id,
          ownerId,
          started,
          key: randomUuid(),
          minimized,
          inspecting: true,
          pinned,
          historical: minimized && ref.historical === true,
          status: id ? 'Checking' : 'Unconfirmed',
          cancellation: cancellation === 'requested' || cancellation === 'unknown' ? cancellation : undefined,
        },
      ];
    });
  } catch {
    return [];
  }
}
