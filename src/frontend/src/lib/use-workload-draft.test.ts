import { renderHook } from '@testing-library/react';
import { expect, it } from 'vitest';
import { useWorkloadDraft } from './use-workload-draft';

it('keeps the original snapshot until the draft is discarded or saved', () => {
  const { result, rerender } = renderHook(
    ({ id, rowVersion, dirty }) => useWorkloadDraft(id, { rowVersion, files: [rowVersion] }, dirty),
    { initialProps: { id: 'one', rowVersion: 1, dirty: false } },
  );
  rerender({ id: 'one', rowVersion: 1, dirty: true });
  rerender({ id: 'one', rowVersion: 2, dirty: true });
  expect(result.current).toEqual({ original: { rowVersion: 1, files: [1] }, stale: true });
  rerender({ id: 'one', rowVersion: 2, dirty: false });
  expect(result.current.original.rowVersion).toBe(2);
  rerender({ id: 'one', rowVersion: 2, dirty: true });
  rerender({ id: 'two', rowVersion: 3, dirty: true });
  expect(result.current.stale).toBe(false);
  expect(result.current.original.files).toEqual([3]);
});
