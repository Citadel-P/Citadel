import { renderHook } from '@testing-library/react';
import { useCollectionScope } from './useCollectionScope';

it('keeps unfiltered collections on the default query and realtime group', () => {
  const { result } = renderHook(() => useCollectionScope('scripts', []));
  expect(result.current).toEqual({ groupName: 'scripts', readArgs: undefined });
});

it('keeps platform and tag membership aligned when the scope changes', () => {
  const tags = ['Prod', 'team'];
  const { result, rerender } = renderHook(
    (platformId: string) => useCollectionScope('deployments', tags, { platformId }),
    { initialProps: 'host-a' },
  );
  const first = result.current;
  rerender('host-a');
  expect(result.current.readArgs).toBe(first.readArgs);
  rerender('host-b');
  const filters = { tags, platformId: 'host-b' };
  expect(result.current.readArgs).toEqual({ query: filters });
  expect(JSON.parse(result.current.groupName)).toEqual({ group: 'deployments', ...filters });
});

it('includes disabled registries in both the read and subscription even without tags', () => {
  const { result } = renderHook(() => useCollectionScope('registries', [], { includeDisabled: true }));
  expect(result.current.readArgs).toEqual({ query: { includeDisabled: true } });
  expect(JSON.parse(result.current.groupName)).toEqual({ group: 'registries', tags: [], includeDisabled: true });
});

it('requests the stack catalog without changing its realtime scope', () => {
  const { result } = renderHook(() => useCollectionScope('stacks', [], { catalog: true }));
  expect(result.current).toEqual({ groupName: 'stacks', readArgs: { query: { catalog: true } } });
});
