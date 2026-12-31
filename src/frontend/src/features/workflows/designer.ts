import { useState } from 'react';
import { randomUuid } from '@/lib/utils';
import { type Node, type Kind, registry } from './nodes';

export const startId = 'start';
export const width = 196;
export const height = 68;
export const spacing = width + 76;
export const coordinateLimit = 100_000;
export type Point = { x: number; y: number };
type BackupSelection = { stackId: string; backupPolicyId: string };
export type Step = { id: string; node?: Node; next?: string; position: Point; backup?: BackupSelection };
export const singleton = (kind: Kind) => ['Backup', 'Deploy', 'Health'].includes(kind);

function chain(steps: Step[]): Step[] {
  return steps.map((step, i) => ({ ...step, next: steps[i + 1]?.id }));
}

export function initialGraph(nodes: Node[], positions?: number[][], backup?: BackupSelection): Step[] {
  return chain(
    [undefined, ...nodes].map((node, i) => {
      const [x, y] = positions?.[i] ?? [i * spacing, 0];
      return {
        id: i ? String(i) : startId,
        node,
        position: { x, y },
        backup: node?.kind === 'Backup' ? backup : undefined,
      };
    }),
  );
}

// A draft can contain detached paths. Only the single path reachable from
// Start can be compiled into an execution plan. Positions are presentation only.
export function path(steps: Step[], first = startId): Step[] {
  const result: Step[] = [];
  let step = steps.find((s) => s.id === first);
  while (step && !result.includes(step)) {
    result.push(step);
    const next = step.next;
    step = steps.find((s) => s.id === next);
  }
  return result;
}

export function canConnect(steps: Step[], source: string, target: string) {
  return (
    target !== startId &&
    steps.some((s) => s.id === source && !s.next) &&
    steps.some((s) => s.id === target) &&
    !steps.some((s) => s.next === target) &&
    !path(steps, target).some((s) => s.id === source)
  );
}

export function connect(steps: Step[], source: string, target?: string) {
  if (target && !canConnect(steps, source, target)) return steps;
  return steps.map((s) => (s.id === source ? { ...s, next: target } : s));
}

export function remove(steps: Step[], id: string) {
  const removed = steps.find((s) => s.id === id);
  if (!removed?.node) return steps;
  return steps.filter((s) => s !== removed).map((s) => (s.next === id ? { ...s, next: removed.next } : s));
}

export function arrange(steps: Step[]) {
  return steps
    .filter((s) => !steps.some((other) => other.next === s.id))
    .flatMap((head, row) =>
      path(steps, head.id).map((s, i) => ({ ...s, position: { x: i * spacing, y: row * (height + 60) } })),
    );
}

export function reorder(steps: Step[], id: string, delta: number) {
  const ordered = path(steps);
  const i = ordered.findIndex((s) => s.id === id);
  const j = i + delta;
  if (ordered.length !== steps.length || i < 1 || j < 1 || j >= steps.length) return steps;
  const slots = ordered.map((s) => s.position);
  const [step] = ordered.splice(i, 1);
  ordered.splice(j, 0, step);
  return chain(ordered.map((s, k) => ({ ...s, position: slots[k] })));
}

const bound = (n: number) => Math.max(-coordinateLimit, Math.min(coordinateLimit, Math.round(n)));
export const canvasPoint = ({ x, y }: Point) => ({ x: bound(x), y: bound(y) });

function freePosition(steps: Step[], preferred: Point) {
  const { x, y } = canvasPoint(preferred);
  // Search toward the center so even a full 32-step draft fits within bounds.
  const stride = (y > 0 ? -1 : 1) * (height + 60);
  let row = y;
  while (
    steps.some(({ position }) => Math.abs(position.x - x) < width + 12 && Math.abs(position.y - row) < height + 12)
  ) {
    row += stride;
  }
  return { x, y: row };
}

export function insert(steps: Step[], item: Step, after?: string) {
  if (
    !item.node ||
    steps.length >= 33 ||
    (singleton(item.node.kind) && steps.some((s) => s.node?.kind === item.node?.kind))
  )
    return steps;
  if (!after) return [...steps, { ...item, position: freePosition(steps, item.position) }];
  const parent = steps.find((s) => s.id === after);
  if (!parent) return steps;
  const preferred = { x: parent.position.x + spacing, y: parent.position.y };
  // Make room in a straight row without moving detached or hand-placed cards.
  const row: Step[] = [];
  for (const step of path(steps, after).slice(1)) {
    if (step.position.y !== preferred.y || step.position.x !== preferred.x + row.length * spacing) break;
    row.push(step);
  }
  const end = { x: preferred.x + row.length * spacing, y: preferred.y };
  const shift = row.length && end.x <= coordinateLimit && freePosition(steps, end).y === end.y;
  const linked = steps.map((s) => {
    if (s === parent) return { ...s, next: item.id };
    return shift && row.includes(s) ? { ...s, position: { ...s.position, x: s.position.x + spacing } } : s;
  });
  return [...linked, { ...item, position: freePosition(linked, preferred), next: parent.next }];
}

export function useDesigner(nodes: Node[], positions?: number[][], initialBackup?: BackupSelection) {
  const [initial] = useState(() => initialGraph(nodes, positions, initialBackup));
  const [history, setHistory] = useState({ past: [] as Step[][], current: initial, future: [] as Step[][] });
  const [selection, select] = useState(initial.find((s) => s.node?.kind === 'Backup')?.id ?? startId);
  const { past, current: steps, future } = history;
  const selected = steps.find((s) => s.id === selection) ?? steps[0];
  const ordered = path(steps);
  const detached = steps.filter((s) => !ordered.includes(s));
  const all = [...ordered, ...detached];
  const update = (next: Step[]) => {
    if (next === steps || JSON.stringify(next) === JSON.stringify(steps)) return;
    setHistory({ past: [...past.slice(-49), steps], current: next, future: [] });
  };
  function add(node: Node, after?: string, position: Point = { x: 0, y: 0 }) {
    const id = randomUuid();
    const next = insert(steps, { id, node, position }, after);
    if (next === steps) return;
    update(next);
    select(id);
    return id;
  }
  return {
    steps,
    actions: all.slice(1),
    backup: steps.find((s) => s.node?.kind === 'Backup')?.backup,
    setBackup: (backup: BackupSelection) =>
      update(steps.map((s) => (s.node?.kind === 'Backup' ? { ...s, backup } : s))),
    selected,
    select,
    ordered,
    detached,
    nodes: all.flatMap((s) => (s.node ? [s.node] : [])),
    positions: all.map((s) => [s.position.x, s.position.y]),
    modified: JSON.stringify(initial) !== JSON.stringify(steps),
    update,
    add,
    configure: (node: Node) => update(steps.map((s) => (s === selected && s.node ? { ...s, node } : s))),
    duplicate: () =>
      selected.node &&
      add(selected.node.kind === 'Deployment' ? registry.Deployment.initial : selected.node, selected.id),
    undo: past.length
      ? () => setHistory({ past: past.slice(0, -1), current: past[past.length - 1], future: [steps, ...future] })
      : undefined,
    redo: future.length
      ? () => setHistory({ past: [...past, steps], current: future[0], future: future.slice(1) })
      : undefined,
  };
}
export type Designer = ReturnType<typeof useDesigner>;
