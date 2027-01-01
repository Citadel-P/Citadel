import { expect, it } from 'vitest';
import { emptyTail, mergeOutput } from './output';

const snapshot = { kind: 'Script', id: 'run', stream: 'a', sequence: 5, after: null, logs: 'é✅' };

it('merges overlapping UTF-8 frames and ignores stale or duplicate cursors', () => {
  const initial = mergeOutput(emptyTail, snapshot);
  const delta = { ...snapshot, after: 2, sequence: 7, logs: '✅é' };
  const advanced = mergeOutput(initial, delta);
  expect(advanced).toMatchObject({ sequence: 7, logs: 'é✅é', truncated: false });
  expect(mergeOutput(advanced, delta)).toBe(advanced);
  expect(mergeOutput(advanced, snapshot)).toBe(advanced);
});

it('requires a new snapshot on missing bytes without joining repeatedly', () => {
  const initial = mergeOutput(emptyTail, snapshot);
  const late = { ...snapshot, after: 6, sequence: 11 };
  const gap = mergeOutput(initial, late);
  expect(gap).toMatchObject({ logs: '', recovering: true, generation: 1 });
  expect(mergeOutput(gap, late)).toBe(gap);
  const restored = mergeOutput(gap, { ...snapshot, sequence: 20 });
  expect(restored).toMatchObject({ logs: 'é✅', truncated: true, generation: 1 });
  expect(mergeOutput(restored, { ...snapshot, stream: 'new' })).toMatchObject({
    stream: 'new',
    sequence: 5,
    truncated: false,
  });
});

it('bounds the selected output by bytes and drops whole code points when rotating', () => {
  const limit = 16 * 1024;
  const line = 'x'.repeat(limit - 2);
  const initial = mergeOutput(emptyTail, { ...snapshot, sequence: limit, logs: 'é' + line });
  const result = mergeOutput(initial, { ...snapshot, after: limit, sequence: limit + 1, logs: 'y' });
  expect(result).toMatchObject({ logs: line + 'y', truncated: true });
});

it('recovers from a malformed byte cursor, stream change or oversized frame', () => {
  const initial = mergeOutput(emptyTail, snapshot);
  for (const invalid of [
    { ...snapshot, after: 4, sequence: 9 },
    { ...snapshot, after: 5, sequence: 11 },
    { ...snapshot, after: 5, sequence: 10, stream: 'new' },
    { ...snapshot, logs: 'é'.repeat(10000), sequence: 20000 },
  ]) {
    expect(mergeOutput(initial, invalid)).toMatchObject({ logs: '', recovering: true });
  }
});
