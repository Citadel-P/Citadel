import { useCallback, useEffect, useEffectEvent, useLayoutEffect, useMemo, useRef, useState } from 'react';

type Row = { id: string };
const markerLimit = 256;
type CollectionRead<T> = { snapshot?: T[]; successfulRead?: number; promise?: Promise<unknown> };
type Collection<T> = {
  baseline: { scope: symbol; snapshot?: T[]; successfulRead?: number };
  rows?: T[];
  pending?: { read: Promise<unknown>; ids: ReadonlySet<string> };
  deleted: ReadonlySet<string>;
  liveSnapshot?: boolean;
  generation?: number;
  recovering?: boolean;
  saturated?: boolean;
  refreshAttempt?: number;
};

// An ordinary query result can overlap a live deletion or come from a filter's cache.
export function collectionSnapshot<T extends Row>(previous: Collection<T>, snapshot?: T[]): Collection<T> {
  if (previous.liveSnapshot || previous.recovering) return previous;
  if (!snapshot) return { ...previous, rows: undefined };
  const known = previous.saturated ? new Set(previous.rows?.map((row) => row.id)) : undefined;
  const rows =
    !known && !previous.deleted.size
      ? snapshot
      : snapshot.filter((row) => !previous.deleted.has(row.id) && (!known || known.has(row.id)));
  return { ...previous, rows };
}

function reconcileRead<T extends Row>(
  current: Collection<T>,
  snapshot: T[],
  mergeSnapshot?: (incoming: T, previous: T) => T,
  mergeLive = mergeSnapshot,
) {
  if (!current.rows?.length || (!current.pending && !mergeSnapshot)) return snapshot;
  const rows = new Map(snapshot.map((row) => [row.id, row]));
  for (const previous of current.rows) {
    const incoming = rows.get(previous.id);
    if (current.pending?.ids.has(previous.id)) {
      rows.set(previous.id, incoming && mergeLive ? mergeLive(previous, incoming) : previous);
    } else if (incoming && mergeSnapshot) {
      rows.set(previous.id, mergeSnapshot(incoming, previous));
    }
  }
  return [...rows.values()];
}

function collectionDelete<T extends Row>(previous: Collection<T>, id: string): Collection<T> {
  const rows = previous.rows?.filter((item) => item.id !== id);
  if (previous.liveSnapshot) return { ...previous, rows };
  const { deleted } = previous;
  const saturated = previous.saturated || deleted.size >= markerLimit;
  return {
    ...previous,
    rows,
    saturated,
    deleted: saturated || deleted.has(id) ? deleted : new Set([...deleted, id]),
  };
}

export function collectionEvent<T extends Row>(
  previous: Collection<T>,
  row: T,
  action: string,
  matches: (row: T) => boolean,
  merge?: (incoming: T, existing: T) => T,
): Collection<T> {
  if (action === 'delete') return collectionDelete(previous, row.id);
  let deleted = previous.deleted;
  if (deleted.has(row.id)) {
    if (action !== 'create') return previous;
    const remaining = new Set(deleted);
    remaining.delete(row.id);
    deleted = remaining;
  }
  const rows = previous.rows ?? [];
  const index = rows.findIndex((item) => item.id === row.id);
  if (previous.saturated && index < 0 && action !== 'create') return previous;
  if (!matches(row))
    return { ...previous, rows: index < 0 ? rows : rows.filter((item) => item.id !== row.id), deleted };
  if (index < 0) return { ...previous, rows: [...rows, row], deleted };
  const updated = [...rows];
  updated[index] = merge ? merge(row, rows[index]) : row;
  return { ...previous, rows: updated, deleted };
}

const acceptsScopedRow = () => true;

function needsRefresh<T>(state: Collection<T>, snapshot?: T[]) {
  return (
    !!state.refreshAttempt ||
    (!!snapshot && !state.recovering && (!!state.saturated || state.deleted.size >= markerLimit))
  );
}

export function useCollectionRows<T extends Row>(
  snapshot: T[] | undefined,
  groupName: string,
  reload: () => Promise<T[] | undefined>,
  successfulRead?: number,
  {
    merge,
    mergeSnapshot,
    currentRead,
    keepInitialRowsOnError = false,
  }: {
    merge?: (incoming: T, existing: T) => T;
    mergeSnapshot?: (incoming: T, previous: T) => T;
    currentRead?: () => CollectionRead<T>;
    keepInitialRowsOnError?: boolean;
  } = {},
) {
  // Returning to the same filter starts a new subscription. Its cached rows
  // may be identical, but queued events from the first visit have expired.
  const scope = useMemo(() => Symbol(groupName), [groupName]);
  const [stored, setStored] = useState<Collection<T>>(() => ({
    baseline: { scope, snapshot, successfulRead },
    rows: snapshot,
    deleted: new Set(),
  }));
  const applyRead = useCallback(
    (previous: Collection<T>, { snapshot, successfulRead }: CollectionRead<T>): Collection<T> => {
      const { baseline } = previous;
      if (baseline.scope !== scope) {
        return { baseline: { scope, snapshot, successfulRead }, rows: snapshot, deleted: new Set() };
      }
      if (baseline.snapshot === snapshot && baseline.successfulRead === successfulRead) return previous;
      const current = { ...previous, baseline: { scope, snapshot, successfulRead } };
      // The refresh below reconciles its response together with the deletion
      // markers. Processing it here as well would consume pending updates twice.
      if (needsRefresh(current, snapshot)) return current;
      // A successful retry can return the same array as the previously ignored read.
      if (current.recovering && successfulRead !== undefined && successfulRead !== baseline.successfulRead) {
        return collectionSnapshot(
          { ...current, recovering: false, pending: undefined },
          snapshot && reconcileRead(current, snapshot, mergeSnapshot, merge),
        );
      }
      // A capabilities-only cache write changes dataUpdatedAt but reuses the rows.
      // Only a completed overlapping read needs to reconcile pending events here.
      if (baseline.snapshot === snapshot && (!current.pending || successfulRead === undefined)) return current;
      if (!snapshot || current.liveSnapshot || current.recovering) return collectionSnapshot(current, snapshot);
      const rows = reconcileRead(current, snapshot, mergeSnapshot, merge);
      return collectionSnapshot({ ...current, pending: undefined }, rows);
    },
    [scope, mergeSnapshot, merge],
  );

  const state = applyRead(stored, { snapshot, successfulRead });
  if (state !== stored) setStored(state);

  // React may replay events against state from before the last render. Capture
  // the committed read when each event arrives so the scope reset and HTTP
  // result still precede it on replay. Ignore callbacks from a released scope.
  const committed = useRef({ scope, snapshot, successfulRead });
  useLayoutEffect(() => {
    committed.current = { scope, snapshot, successfulRead };
  }, [scope, snapshot, successfulRead]);
  const watchedReads = useRef(new WeakSet<Promise<unknown>>());
  const setState = useCallback(
    (update: (current: Collection<T>, promise?: Promise<unknown>) => Collection<T>) => {
      const rendered = committed.current;
      if (rendered.scope !== scope) return;
      const latest = currentRead?.();
      const read = latest?.snapshot ? latest : rendered;
      const promise = latest?.promise;
      setStored((previous) => update(applyRead(previous, read), promise));

      // A retry can finish before React commits this event. Queue cleanup at
      // rejection time, once per request, so it replays ahead of the retry.
      if (!promise || watchedReads.current.has(promise)) return;
      watchedReads.current.add(promise);
      void promise.catch(() => {
        setStored((current) => {
          // Another observer may keep this same request alive across filter changes.
          if (current.pending?.read !== promise) return current;
          const provisional = !current.baseline.snapshot && !current.recovering && !keepInitialRowsOnError;
          return { ...current, pending: undefined, rows: provisional ? undefined : current.rows };
        });
      });
    },
    [scope, currentRead, applyRead, keepInitialRowsOnError],
  );

  // A scoped HTTP read started after these deletes can retire the markers. If a
  // delete overlaps that read, keep the fence and use the next fresh baseline.
  const onJoinedGroup = useCallback(() => {
    // Before the first baseline, refetch would reuse the same in-flight read and clear newer deletions.
    if (!snapshot) return;
    setState((current) =>
      current.deleted.size ? { ...current, refreshAttempt: (current.refreshAttempt ?? 0) + 1 } : current,
    );
  }, [snapshot, setState]);
  const deletes = useRef(0);
  const refresh = needsRefresh(state, snapshot);
  const missingHttpBaseline = useEffectEvent(() => snapshot === undefined);
  useEffect(() => {
    if (!refresh) return;
    let active = true;
    const fence = deletes.current;
    const reconcile = async () => {
      // React Query can reuse a pending initial GET even for an explicit refetch.
      // Wait it out before reading a baseline newer than the released subscription.
      if (state.recovering && missingHttpBaseline()) {
        await reload();
        if (!active) return;
      }
      const rows = await reload();
      if (!active) return;
      if (!rows) {
        setState((current) =>
          current.generation === state.generation
            ? { ...current, recovering: true, refreshAttempt: undefined }
            : current,
        );
        return;
      }
      setState((current) =>
        current.liveSnapshot || current.generation !== state.generation
          ? current
          : fence === deletes.current
            ? {
                ...current,
                rows: reconcileRead(current, rows, mergeSnapshot, merge),
                pending: undefined,
                deleted: new Set(),
                recovering: false,
                saturated: false,
                refreshAttempt: undefined,
              }
            : { ...current, refreshAttempt: (current.refreshAttempt ?? 0) + 1 },
      );
    };
    void reconcile();
    return () => {
      active = false;
    };
  }, [
    refresh,
    reload,
    scope,
    mergeSnapshot,
    merge,
    state.refreshAttempt,
    state.recovering,
    state.generation,
    setState,
  ]);

  const onDelete = useCallback(
    (id: string) => {
      if (committed.current.scope !== scope) return;
      deletes.current++;
      setState((current) => collectionDelete(current, id));
    },
    [scope, setState],
  );
  const onEvent = useCallback(
    (row: T, action: string) => {
      if (action === 'delete') return onDelete(row.id);
      setState((current, read) => {
        // Initial joins send upserts. Keep them provisional until the overlapping
        // request succeeds, without letting an update undo a deletion.
        if (!current.rows && !read && action !== 'create') return current;
        const next = collectionEvent(current, row, action, acceptsScopedRow, merge);
        if (!read || next === current || current.liveSnapshot) return next;
        const ids = current.pending?.read === read ? current.pending.ids : [];
        return { ...next, pending: { read, ids: new Set([...ids, row.id]) } };
      });
    },
    [merge, onDelete, setState],
  );
  const onCollectionSnapshot = useCallback(
    (active: boolean) => {
      setState((current) =>
        active
          ? {
              baseline: current.baseline,
              rows: [],
              deleted: new Set(),
              liveSnapshot: true,
              generation: (current.generation ?? 0) + 1,
            }
          : current.liveSnapshot
            ? { ...current, liveSnapshot: false, recovering: true, refreshAttempt: (current.refreshAttempt ?? 0) + 1 }
            : current,
      );
    },
    [setState],
  );
  const transformRows = useCallback(
    (transform: (rows: T[] | undefined) => T[] | undefined) => {
      setState((current) => {
        const rows = transform(current.rows);
        return rows === current.rows ? current : { ...current, rows };
      });
    },
    [setState],
  );
  return { rows: state.rows, onEvent, onDelete, onJoinedGroup, onCollectionSnapshot, transformRows };
}
