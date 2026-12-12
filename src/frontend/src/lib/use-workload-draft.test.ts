import { renderHook } from '@testing-library/react';
import { expect, it } from 'vitest';
import { omitUnchangedConfigFiles, useWorkloadDraft } from './use-workload-draft';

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

it('removes only reverted configuration files from a workload patch', () => {
  const file = { path: 'app.json', content: '{}', target: '/etc/app.json' };
  const empty = { spec: { configFiles: [] } };
  expect(omitUnchangedConfigFiles(empty)).toEqual({});
  expect(omitUnchangedConfigFiles(empty, null)).toEqual({});
  expect(omitUnchangedConfigFiles(empty, [file])).toEqual(empty);
  const patch = {
    name: 'proxy',
    spec: { configFiles: [{ target: '/etc/app.json', path: 'app.json', content: '{}' }], replicas: 2 },
  };
  expect(omitUnchangedConfigFiles(patch, [file])).toEqual({ name: 'proxy', spec: { replicas: 2 } });
  expect(omitUnchangedConfigFiles(patch, [{ ...file, target: '/app.json' }])).toEqual(patch);
});
