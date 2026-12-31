import { arrange, canConnect, connect, initialGraph, insert, path, remove, reorder, type Step } from './designer';
import { defaultNodes } from './nodes';

it('compiles connections independently from screen position and rejects loops, branches and joins', () => {
  const steps = initialGraph(defaultNodes, [
    [400, 0],
    [300, 0],
    [100, 0],
    [0, 0],
  ]);
  expect(path(steps).map((s) => s.id)).toEqual(['start', '1', '2', '3']);
  const disconnected = connect(steps, '1');
  expect(path(disconnected)).toHaveLength(2);
  for (const [a, b] of [
    ['1', '1'],
    ['1', 'start'],
    ['3', '2'],
    ['start', '2'],
    ['3', '1'],
    ['1', 'unknown'],
  ]) {
    expect(canConnect(disconnected, a, b)).toBe(false);
    expect(connect(disconnected, a, b)).toBe(disconnected);
  }
  expect(connect(disconnected, '1', '2')).toEqual(steps);
  expect(arrange(disconnected).map((s) => s.position.y)).toEqual([0, 0, 128, 128]);
});

it('links dropped steps, splices into an edge, reorders and reconnects on removal', () => {
  const delay: Step = { id: 'wait', position: { x: 10, y: 15 }, node: { kind: 'Delay', seconds: 10 } };
  const steps = initialGraph(defaultNodes);
  const detached = insert(steps, delay);
  expect(path(detached)).toEqual(steps);
  expect(path(connect(detached, '3', 'wait')).at(-1)?.id).toBe('wait');
  const inserted = insert(steps, delay, '1');
  expect(path(inserted).map((s) => s.id)).toEqual(['start', '1', 'wait', '2', '3']);
  expect(path(reorder(inserted, 'wait', 1)).map((s) => s.id)).toEqual(['start', '1', '2', 'wait', '3']);
  expect(path(remove(inserted, 'wait')).map((s) => s.id)).toEqual(['start', '1', '2', '3']);
  expect(remove(steps, 'start')).toBe(steps);
  expect(insert(steps, { ...delay, node: { kind: 'Backup' } })).toBe(steps);
  expect(insert(initialGraph(Array(32).fill(delay.node)), delay)).toHaveLength(33);
});

it('keeps new cards clear of detached steps and leaves custom positions intact', () => {
  const wait: Step = { id: 'wait', position: { x: 0, y: 0 }, node: { kind: 'Delay', seconds: 10 } };
  const detached = connect(initialGraph(defaultNodes), 'start');
  const appended = insert(detached, wait, 'start');
  expect(appended[4].position).not.toEqual(appended[1].position);
  expect(appended.slice(1, 4)).toEqual(detached.slice(1));
  const vertical = initialGraph(defaultNodes, [
    [0, 0],
    [0, 200],
    [0, 400],
    [0, 600],
  ]);
  const inserted = insert(vertical, wait, '1');
  expect(inserted.slice(2, 4)).toEqual(vertical.slice(2));
  expect(path(inserted).map((s) => s.id)).toEqual(['start', '1', 'wait', '2', '3']);
});

it('fits insertions and drops within the position limits even at the edge of the canvas', () => {
  const steps = initialGraph([], [[100000, -100000]]);
  const wait: Step = { id: 'wait', position: { x: 130000, y: -110000 }, node: { kind: 'Delay', seconds: 10 } };
  for (const added of [insert(steps, wait), insert(steps, wait, 'start')]) {
    expect(added[1].position.x).toBe(100000);
    expect(added[1].position.y).toBeGreaterThan(-100000);
    expect(added[1].position.y).toBeLessThanOrEqual(100000);
  }
});
