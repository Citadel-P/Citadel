import { act, renderHook } from '@testing-library/react';
import { useSettledResourceAction } from './useSettledResourceAction';

it.each([
  [true, true],
  [true, false],
  [false, false],
])('reconciles both mutations once the slower request settles (%s, %s)', async (a, b) => {
  const items = [{ id: 'a' }, { id: 'b' }];
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  const completed = vi.fn();
  const mutate = vi.fn(async (item: (typeof items)[number]) => {
    if (item.id === 'b') await gate;
    if (!(item.id === 'a' ? a : b)) throw Error('rejected');
  });
  const hook = renderHook(() => useSettledResourceAction(items, mutate, completed, { title: 'Delete' }));
  let done!: Promise<void>;
  act(() => {
    done = hook.result.current.run();
  });
  expect(hook.result.current.isPending).toBe(true);
  expect(completed).not.toHaveBeenCalled();
  await act(async () => {
    release();
    await done;
  });
  expect(mutate).toHaveBeenCalledTimes(2);
  expect(completed).toHaveBeenCalledOnce();
  expect(completed).toHaveBeenCalledWith(items.filter((_, i) => (i ? b : a)));
  expect(hook.result.current.isPending).toBe(false);
});

it.each([true, false])('names only the resources that failed (rejectOnFailure=%s)', async (rejectOnFailure) => {
  const { toast } = await import('sonner');
  const failure = vi.spyOn(toast, 'error');
  failure.mockClear();
  const items = [
    { id: 'a', name: 'prod' },
    { id: 'b', name: 'staging' },
  ];
  const rejection = { status: 409, error: { detail: 'In use.' } };
  const completed = vi.fn();
  const hook = renderHook(() =>
    useSettledResourceAction(
      items,
      async (item) => {
        if (item.id === 'b') throw rejection;
      },
      completed,
      { title: 'Delete', rejectOnFailure },
    ),
  );
  let outcome: unknown;
  await act(async () => {
    outcome = await hook.result.current.run().catch((error: unknown) => error);
  });
  expect(completed).toHaveBeenCalledWith([items[0]]);
  expect(failure).toHaveBeenCalledOnce();
  expect(failure).toHaveBeenCalledWith(
    'Delete failed for staging',
    expect.objectContaining({ description: 'In use.' }),
  );
  expect(outcome).toBe(rejectOnFailure ? rejection : undefined);
});

it('does not report a completed removal as failed when its follow-up fails', async () => {
  const { toast } = await import('sonner');
  vi.spyOn(console, 'error').mockImplementation(() => {});
  const failure = vi.spyOn(toast, 'error');
  const warning = vi.spyOn(toast, 'warning');
  failure.mockClear();
  warning.mockClear();
  const hook = renderHook(() =>
    useSettledResourceAction(
      [{ id: 'a', name: 'prod' }],
      async () => {},
      () => Promise.reject(Error('refresh failed')),
      { title: 'Delete', rejectOnFailure: true },
    ),
  );
  await act(async () => {
    await hook.result.current.run();
  });
  expect(failure).not.toHaveBeenCalled();
  expect(warning).toHaveBeenCalledOnce();
});
