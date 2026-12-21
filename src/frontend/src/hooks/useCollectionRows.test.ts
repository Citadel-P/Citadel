import { startTransition } from 'react';
import { flushSync } from 'react-dom';
import { act, renderHook, waitFor } from '@testing-library/react';
import { collectionEvent, collectionSnapshot, useCollectionRows } from './useCollectionRows';

const row = { id: 'a', visible: true, value: 1 };
const matches = (item: typeof row) => item.visible;

it('deduplicates creates, reconciles filters and preserves feature-specific merge rules', () => {
  let state = collectionSnapshot({ baseline: { scope: Symbol('all') }, deleted: new Set<string>() }, [row]);
  state = collectionEvent(state, row, 'create', matches);
  state = collectionEvent(state, { ...row, value: 0 }, 'update', matches, (incoming, old) => ({
    ...incoming,
    value: Math.max(old.value, incoming.value),
  }));
  expect(state.rows).toEqual([row]);
  state = collectionEvent(state, { ...row, visible: false }, 'update', matches);
  expect(state.rows).toEqual([]);
  expect(collectionEvent(state, row, 'update', matches).rows).toEqual([row]);
});

it('keeps early events when the join completes before the first HTTP baseline', () => {
  const removed = { ...row, id: 'b' };
  const stale = [row, removed];
  const renamed = { ...row, value: 2 };
  const reload = vi.fn(async () => stale);
  const initialProps: { snapshot: typeof stale | undefined } = { snapshot: undefined };
  const read = Promise.resolve(stale);
  const hook = renderHook(
    ({ snapshot }) => useCollectionRows(snapshot, 'all', reload, undefined, { currentRead: () => ({ promise: read }) }),
    { initialProps },
  );

  act(() => {
    hook.result.current.onEvent(renamed, 'create');
    hook.result.current.onDelete(removed.id);
    hook.result.current.onJoinedGroup();
  });
  expect(reload).not.toHaveBeenCalled();
  hook.rerender({ snapshot: stale });
  expect(hook.result.current.rows).toEqual([renamed]);
  hook.rerender({ snapshot: [row] });
  expect(hook.result.current.rows).toEqual([row]);
});

it('guards deletes across cached snapshots and accepts a new scoped read on rejoin', async () => {
  const initial = [row];
  const reload = vi.fn(async () => [{ ...row, value: 2 }]);
  const hook = renderHook(({ snapshot }) => useCollectionRows(snapshot, 'all', reload), {
    initialProps: { snapshot: initial },
  });
  act(() => hook.result.current.onJoinedGroup());
  act(() => hook.result.current.onEvent(row, 'delete'));
  hook.rerender({ snapshot: [row] });
  act(() => hook.result.current.onEvent(row, 'update'));
  expect(hook.result.current.rows).toEqual([]);
  act(() => hook.result.current.onJoinedGroup());
  await waitFor(() => expect(hook.result.current.rows).toEqual([{ ...row, value: 2 }]));
  expect(reload).toHaveBeenCalledOnce();
});

it('renders a fresh HTTP result after capacity loss even when its array is structurally shared', async () => {
  const fresh = [{ ...row, id: 'b' }];
  let complete!: (rows: typeof fresh) => void;
  const reload = vi.fn(
    () =>
      new Promise<typeof fresh>((resolve) => {
        complete = resolve;
      }),
  );
  const hook = renderHook(({ snapshot }) => useCollectionRows(snapshot, 'prod', reload), {
    initialProps: { snapshot: [row] },
  });
  act(() => hook.result.current.onCollectionSnapshot(true));
  act(() => hook.result.current.onEvent(row, 'update'));
  hook.rerender({ snapshot: fresh });
  expect(hook.result.current.rows).toEqual([row]);
  act(() => hook.result.current.onCollectionSnapshot(false));
  expect(reload).toHaveBeenCalledOnce();
  hook.rerender({ snapshot: fresh });
  expect(hook.result.current.rows).toEqual([row]);
  await act(async () => complete(fresh));
  expect(hook.result.current.rows).toEqual(fresh);
});

it('discards a capacity repair that completes after a new live snapshot or scope switch', async () => {
  const pending: ((rows: (typeof row)[]) => void)[] = [];
  const reload = () => new Promise<(typeof row)[]>((resolve) => pending.push(resolve));
  const hook = renderHook(({ group }) => useCollectionRows(undefined, group, reload), {
    initialProps: { group: 'prod' },
  });
  act(() => hook.result.current.onCollectionSnapshot(true));
  act(() => hook.result.current.onCollectionSnapshot(false));
  act(() => hook.result.current.onCollectionSnapshot(true));
  await act(async () => pending.shift()!([row]));
  expect(hook.result.current.rows).toEqual([]);
  act(() => hook.result.current.onCollectionSnapshot(false));
  hook.rerender({ group: 'stage' });
  await act(async () => pending.shift()!([row]));
  expect(hook.result.current.rows).toBeUndefined();
});

it('waits out an initial HTTP read already in flight when the live subscription is lost', async () => {
  const pending: ((rows: (typeof row)[]) => void)[] = [];
  const reload = () => new Promise<(typeof row)[]>((resolve) => pending.push(resolve));
  const initialProps: { snapshot: (typeof row)[] | undefined } = { snapshot: undefined };
  const hook = renderHook(({ snapshot }) => useCollectionRows(snapshot, 'prod', reload), { initialProps });
  act(() => hook.result.current.onCollectionSnapshot(true));
  act(() => hook.result.current.onEvent(row, 'delete'));
  act(() => hook.result.current.onCollectionSnapshot(false));
  const stale = [row];
  hook.rerender({ snapshot: stale });
  await act(async () => pending.shift()!(stale));
  expect(hook.result.current.rows).toEqual([]);
  const fresh = [{ ...row, id: 'b' }];
  await act(async () => pending.shift()!(fresh));
  expect(hook.result.current.rows).toEqual(fresh);
});

it('supersedes the previous repair when a new snapshot starts and loses capacity in one render', async () => {
  const initial = [row];
  const pending: ((rows: (typeof row)[]) => void)[] = [];
  const reload = () => new Promise<(typeof row)[]>((resolve) => pending.push(resolve));
  const hook = renderHook(() => useCollectionRows(initial, 'prod', reload));
  act(() => hook.result.current.onCollectionSnapshot(true));
  act(() => hook.result.current.onCollectionSnapshot(false));
  act(() => {
    hook.result.current.onCollectionSnapshot(true);
    hook.result.current.onCollectionSnapshot(false);
  });
  expect(pending).toHaveLength(2);
  await act(async () => pending.shift()!(initial));
  expect(hook.result.current.rows).toEqual([]);
  const latest = [{ ...row, id: 'b' }];
  await act(async () => pending.shift()!(latest));
  expect(hook.result.current.rows).toEqual(latest);
});

it('keeps the live rows after a failed repair until a successful read of the same baseline', async () => {
  const cached = [{ ...row, id: 'b' }];
  const reload = vi.fn(async () => undefined);
  const initialProps: { receipt: number | undefined } = { receipt: 1 };
  const hook = renderHook(({ receipt }) => useCollectionRows(cached, 'prod', reload, receipt), { initialProps });
  act(() => hook.result.current.onCollectionSnapshot(true));
  act(() => hook.result.current.onEvent(row, 'update'));
  hook.rerender({ receipt: 2 });
  await act(async () => hook.result.current.onCollectionSnapshot(false));
  hook.rerender({ receipt: undefined });
  expect(hook.result.current.rows).toEqual([row]);
  expect(reload).toHaveBeenCalledTimes(1);
  hook.rerender({ receipt: 3 });
  expect(hook.result.current.rows).toBe(cached);
  expect(reload).toHaveBeenCalledTimes(1);
});

it('does not replay a queued deletion into a new filter scope', () => {
  const snapshot = [row];
  const reload = vi.fn(async () => snapshot);
  const hook = renderHook(({ scope }) => useCollectionRows(snapshot, scope, reload), {
    initialProps: { scope: 'prod' },
  });
  act(() => {
    startTransition(() => hook.result.current.onDelete(row.id));
    hook.rerender({ scope: 'all' });
  });
  expect(hook.result.current.rows).toEqual(snapshot);
  expect(reload).not.toHaveBeenCalled();
});

it('keeps a deletion from the new filter when an older update replays', () => {
  const snapshot = [row];
  const reload = vi.fn(async () => snapshot);
  const hook = renderHook(({ scope }) => useCollectionRows(snapshot, scope, reload), {
    initialProps: { scope: 'prod' },
  });
  act(() => {
    startTransition(() => hook.result.current.onEvent({ ...row, value: 2 }, 'update'));
    flushSync(() => hook.rerender({ scope: 'all' }));
    hook.result.current.onDelete(row.id);
  });
  expect(hook.result.current.rows).toEqual([]);
  hook.rerender({ scope: 'all' });
  expect(hook.result.current.rows).toEqual([]);
  expect(reload).not.toHaveBeenCalled();
});

it('applies events received after the first HTTP result even if an earlier event replays', () => {
  const snapshot = [row];
  const latest = { ...row, value: 3 };
  const initialProps: { snapshot?: typeof snapshot } = {};
  const reload = vi.fn(async () => snapshot);
  const hook = renderHook(({ snapshot }) => useCollectionRows(snapshot, 'all', reload), { initialProps });
  act(() => {
    startTransition(() => hook.result.current.onEvent(row, 'update'));
    flushSync(() => hook.rerender({ snapshot }));
    hook.result.current.onEvent(latest, 'update');
  });
  expect(hook.result.current.rows).toEqual([latest]);
});

it('ignores callbacks retained by a released subscription after switching scopes', () => {
  const snapshot = [row];
  const reload = vi.fn(async () => snapshot);
  const hook = renderHook(({ scope }) => useCollectionRows(snapshot, scope, reload), {
    initialProps: { scope: 'prod' },
  });
  const released = hook.result.current;
  hook.rerender({ scope: 'all' });
  act(() => {
    released.onCollectionSnapshot(true);
    released.onEvent({ ...row, id: 'outside' }, 'update');
    released.onDelete(row.id);
  });
  expect(hook.result.current.rows).toEqual(snapshot);
  expect(reload).not.toHaveBeenCalled();
});

it('fills omitted live fields from the overlapping read without carrying them into a later read', () => {
  type Item = { id: string; name: string; tasks?: string[] };
  const initialProps: { snapshot?: Item[] } = {};
  const read = Promise.resolve();
  const reload = vi.fn(async () => []);
  const merge = (live: Item, previous: Item) => ({ ...live, tasks: live.tasks ?? previous.tasks });
  const hook = renderHook(
    ({ snapshot }) =>
      useCollectionRows(snapshot, 'services', reload, undefined, { currentRead: () => ({ promise: read }), merge }),
    { initialProps },
  );
  act(() => hook.result.current.onEvent({ id: 'a', name: 'Live' }, 'update'));
  hook.rerender({ snapshot: [{ id: 'a', name: 'Stale', tasks: ['task'] }] });
  expect(hook.result.current.rows).toEqual([{ id: 'a', name: 'Live', tasks: ['task'] }]);
  hook.rerender({ snapshot: [{ id: 'a', name: 'Fresh' }] });
  expect(hook.result.current.rows).toEqual([{ id: 'a', name: 'Fresh' }]);
});

it('isolates a second visit to the same cached filter from queued and late events', () => {
  const snapshot = [row];
  const reload = vi.fn(async () => snapshot);
  const hook = renderHook(({ scope }) => useCollectionRows(snapshot, scope, reload), {
    initialProps: { scope: 'prod' },
  });
  const first = hook.result.current;
  act(() => {
    startTransition(() => first.onDelete(row.id));
    flushSync(() => hook.rerender({ scope: 'all' }));
    flushSync(() => hook.rerender({ scope: 'prod' }));
  });
  expect(hook.result.current.rows).toEqual(snapshot);
  act(() => first.onDelete(row.id));
  expect(hook.result.current.rows).toEqual(snapshot);
  expect(reload).not.toHaveBeenCalled();
});

it('discards a queued event when its read fails and a retry finishes before the event renders', async () => {
  const snapshot = [row];
  const initialProps: { snapshot?: typeof snapshot } = {};
  const reload = vi.fn(async () => snapshot);
  let reject!: (error: Error) => void;
  const promise = new Promise<void>((_, fail) => {
    reject = fail;
  });
  const currentRead = () => ({ promise });
  const hook = renderHook(({ snapshot }) => useCollectionRows(snapshot, 'all', reload, undefined, { currentRead }), {
    initialProps,
  });
  await act(async () => {
    startTransition(() => hook.result.current.onEvent({ ...row, id: 'stale' }, 'update'));
    reject(new Error('Canceled'));
    await promise.catch(() => {});
    flushSync(() => hook.rerender({ snapshot }));
  });
  expect(hook.result.current.rows).toEqual(snapshot);
});

it('keeps a live update when a rejoin refresh retires deletion markers', async () => {
  const cached = [row];
  const response = [{ ...row, value: 2 }];
  const latest = { ...row, value: 3 };
  let release!: () => void;
  const promise = new Promise<typeof cached>((resolve) => {
    release = () => resolve(response);
  });
  const reload = vi.fn(() => promise);
  let snapshot = cached;
  const currentRead = () => ({ snapshot, promise: snapshot === cached ? promise : undefined });
  const hook = renderHook(() => useCollectionRows(snapshot, 'all', reload, undefined, { currentRead }));
  act(() => {
    hook.result.current.onDelete('other');
    hook.result.current.onJoinedGroup();
  });
  act(() => hook.result.current.onEvent(latest, 'update'));
  await act(async () => {
    snapshot = response;
    release();
    await promise;
  });
  expect(hook.result.current.rows).toEqual([latest]);
  expect(reload).toHaveBeenCalledOnce();
});

it('clears provisional rows when a shared request fails after revisiting a filter', async () => {
  let reject!: (error: Error) => void;
  const promise = new Promise<void>((_, fail) => {
    reject = fail;
  });
  const reload = vi.fn(async () => [row]);
  const currentRead = () => ({ promise });
  const hook = renderHook(
    ({ scope }) => useCollectionRows<typeof row>(undefined, scope, reload, undefined, { currentRead }),
    {
      initialProps: { scope: 'prod' },
    },
  );
  act(() => hook.result.current.onEvent(row, 'update'));
  hook.rerender({ scope: 'all' });
  hook.rerender({ scope: 'prod' });
  act(() => hook.result.current.onEvent(row, 'update'));
  expect(hook.result.current.rows).toEqual([row]);
  await act(async () => {
    reject(new Error('Canceled'));
    await promise.catch(() => {});
  });
  expect(hook.result.current.rows).toBeUndefined();
});

it('allows a later read to recover after deletion marker cleanup fails without retrying in a loop', async () => {
  const snapshot = [row];
  const fresh = [{ ...row, value: 3 }];
  const reload = vi.fn(async (): Promise<typeof fresh | undefined> => fresh).mockResolvedValueOnce(undefined);
  const hook = renderHook(({ rows, receipt }) => useCollectionRows(rows, 'all', reload, receipt), {
    initialProps: { rows: snapshot, receipt: 1 },
  });
  await act(async () => {
    for (let i = 0; i < 257; i++) hook.result.current.onDelete(String(i));
  });
  expect(reload).toHaveBeenCalledOnce();
  await act(async () => hook.rerender({ rows: fresh, receipt: 2 }));
  expect(hook.result.current.rows).toEqual(fresh);
  expect(reload).toHaveBeenCalledTimes(2);
});
