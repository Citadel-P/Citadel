import { useState } from 'react';
import { matchStepInputs, outputReference } from './bindings';
import { WorkflowCondition } from '@/api/generated/api.types';
import {
  type Node,
  type WorkflowLink,
  registry,
  inputTarget,
  stepContracts,
  type InputCatalog,
  linearGraph,
  maxSteps,
  singleton,
} from './nodes';

export const startId = 'start';
export const width = 196;
export const height = 68;
export const spacing = width + 76;
export const coordinateLimit = 100_000;
export type Point = { x: number; y: number };
type BackupSelection = { stackId: string; backupPolicyId: string };
export type Step = {
  id: string;
  node?: Node;
  inputs: string[];
  bindings?: WorkflowLink['inputs'];
  // Draft only. Reconnecting a saved step must respect its existing defaults.
  inputMatching?: { useDefaults: string[]; preserveDefaults?: boolean };
  condition: WorkflowLink['condition'];
  position: Point;
  backup?: BackupSelection;
};

export function initialGraph(
  nodes: Node[],
  positions?: (number[] | undefined)[],
  backup?: BackupSelection,
  graph?: WorkflowLink[],
): Step[] {
  const links = graph?.length ? graph : linearGraph(nodes);
  const steps = [undefined, ...nodes].map((node, i): Step => {
    const [x, y] = positions?.[i] ?? [i * spacing, 0];
    const link = links[i - 1];
    return {
      id: link?.id ?? startId,
      node,
      inputs: !link ? [] : link.needs.length ? link.needs : [startId],
      bindings: link?.inputs,
      condition: link?.condition ?? WorkflowCondition.Success,
      position: { x, y },
      backup: node?.kind === 'Backup' ? backup : undefined,
    };
  });
  if (!positions?.length) return arrange(steps);
  // A new YAML step may have no coordinates alongside hand-placed steps.
  // Reserve every explicit slot first, including those later in the file.
  const positioned = steps.filter((_, i) => positions[i]);
  if (positioned.length === steps.length) return steps;
  return arrange(steps).map((step, i) => {
    if (positions[i]) return steps[i];
    const placed = { ...step, position: freePosition(positioned, step.position) };
    positioned.push(placed);
    return placed;
  });
}

// Start is explicit on the canvas. A draft action with no inputs is detached.
// Only schedule nodes after every predecessor is reachable. Keep the saved
// ordering of otherwise independent actions, regardless of their positions.
export function path(steps: Step[]): Step[] {
  const ready = new Set([startId]);
  const result = steps.filter((s) => s.id === startId);
  while (result.length < steps.length) {
    const next = steps.find((s) => !ready.has(s.id) && s.inputs.length && s.inputs.every((id) => ready.has(id)));
    if (!next) break;
    ready.add(next.id);
    result.push(next);
  }
  return result;
}

export function linksFor(actions: Step[]): WorkflowLink[] {
  return actions.map(({ id, inputs, condition, bindings }) => ({
    id,
    needs: inputs.filter((i) => i !== startId),
    condition,
    ...(bindings && Object.keys(bindings).length ? { inputs: bindings } : {}),
  }));
}

export function canConnect(steps: Step[], source: string, target: string) {
  const to = steps.find((s) => s.id === target);
  if (!to?.node || !steps.some((s) => s.id === source) || to.inputs.includes(source)) return false;
  // Start is implicit once a real dependency exists.
  if (source === startId) return !to.inputs.length;
  const ancestors = new Set([source]);
  for (const id of ancestors) {
    if (id === target) return false;
    steps.find((s) => s.id === id)?.inputs.forEach((input) => ancestors.add(input));
  }
  return true;
}

export function connect(steps: Step[], source: string, target: string) {
  if (!canConnect(steps, source, target)) return steps;
  return steps.map((s) => {
    if (s.id !== target) return s;
    const inputs = [...s.inputs.filter((i) => i !== startId), source];
    if (source !== startId && s.node && inputTarget(s.node) && !s.inputMatching)
      return { ...s, inputs, inputMatching: { useDefaults: [], preserveDefaults: true } };
    return { ...s, inputs };
  });
}

export function disconnect(steps: Step[], source: string, target: string) {
  return steps.map((s) => (s.id === target ? { ...s, inputs: s.inputs.filter((i) => i !== source) } : s));
}

export function remove(steps: Step[], id: string) {
  const removed = steps.find((s) => s.id === id);
  if (!removed?.node) return steps;
  return steps
    .filter((s) => s !== removed)
    .map((s) => {
      if (!s.inputs.includes(id)) return s;
      const inputs = new Set(s.inputs.flatMap((input) => (input === id ? removed.inputs : [input])));
      if (inputs.size > 1) inputs.delete(startId);
      // Bypassing a conditional step must not turn its recovery path into
      // the normal success path. A join still owns its own condition.
      const condition =
        s.inputs.length === 1 && s.condition === WorkflowCondition.Success ? removed.condition : s.condition;
      return { ...s, inputs: [...inputs], condition };
    });
}

export function arrange(steps: Step[]) {
  // Longest dependency depth puts each join to the right of all its inputs.
  const columns = new Map<string, number>();
  const rows = new Map<number, number>();
  function depth(s: Step): number {
    const known = columns.get(s.id);
    if (known !== undefined) return known;
    const level = Math.max(0, ...s.inputs.map((id) => 1 + depth(steps.find((other) => other.id === id)!)));
    columns.set(s.id, level);
    return level;
  }
  // Centre each fork around the main path and bring its join back to the middle.
  // Disconnected components keep their own rows below the reachable steps.
  const ordered = path(steps);
  const sizes = new Map<number, number>();
  for (const step of ordered) {
    const level = depth(step);
    sizes.set(level, (sizes.get(level) ?? 0) + 1);
  }
  const stride = height + 60;
  const bottom = ((Math.max(1, ...sizes.values()) + 1) * stride) / 2;
  const positions = new Map<string, Point>();
  for (const group of [ordered, steps.filter((s) => !ordered.includes(s))]) {
    rows.clear();
    for (const step of group) {
      const level = depth(step);
      const row = rows.get(level) ?? 0;
      rows.set(level, row + 1);
      const offset = group === ordered ? ((1 - sizes.get(level)!) * stride) / 2 : bottom;
      positions.set(step.id, { x: level * spacing, y: row * stride + offset });
    }
  }
  return steps.map((s) => ({ ...s, position: positions.get(s.id)! }));
}

export function isLinear(ordered: Step[]) {
  return ordered.every((s, i) => !i || (s.inputs.length === 1 && s.inputs[0] === ordered[i - 1].id));
}

export function reorder(steps: Step[], id: string, delta: number) {
  const ordered = path(steps);
  const i = ordered.findIndex((s) => s.id === id);
  const j = i + delta;
  if (ordered.length !== steps.length || !isLinear(ordered) || i < 1 || j < 1 || j >= steps.length) return steps;
  const slots = ordered.map((s) => s.position);
  const [step] = ordered.splice(i, 1);
  ordered.splice(j, 0, step);
  return ordered.map((s, k) => ({ ...s, inputs: k ? [ordered[k - 1].id] : [], position: slots[k] }));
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

// An explicit destination splices only that edge. A null destination starts
// another branch. Duplication (undefined) keeps the action before its children.
export function insert(steps: Step[], item: Step, after?: string, before?: string | null) {
  if (
    !item.node ||
    steps.length > maxSteps ||
    steps.some((s) => s.id === item.id) ||
    (singleton(item.node.kind) && steps.some((s) => s.node?.kind === item.node?.kind))
  )
    return steps;
  if (!after) return [...steps, { ...item, position: freePosition(steps, item.position) }];
  const parent = steps.find((s) => s.id === after);
  if (!parent) return steps;
  const preferred = { x: parent.position.x + spacing, y: parent.position.y };
  const replaced = steps.filter((s) => s.inputs.includes(after) && (before === undefined || s.id === before));
  if (before && !replaced.length) return steps;
  // Splicing A → On failure B should give A → On failure X → On success B.
  // A multi-input condition evaluates the whole join and must stay there.
  const inherit = before && replaced[0].inputs.length === 1 && replaced[0].condition !== WorkflowCondition.Success;
  if (inherit && singleton(item.node.kind)) return steps;
  const row: Step[] = [];
  let children = replaced;
  while (children.length === 1) {
    const step = children[0];
    if (step.position.y !== preferred.y || step.position.x !== preferred.x + row.length * spacing) break;
    row.push(step);
    children = steps.filter((s) => s.inputs.includes(step.id));
  }
  const end = { x: preferred.x + row.length * spacing, y: preferred.y };
  const shift = row.length && end.x <= coordinateLimit && freePosition(steps, end).y === end.y;
  const linked = steps.map((s) => {
    const step = replaced.includes(s)
      ? {
          ...s,
          inputs: s.inputs.map((i) => (i === after ? item.id : i)),
          condition: inherit ? WorkflowCondition.Success : s.condition,
        }
      : s;
    return shift && row.includes(s) ? { ...step, position: { ...s.position, x: s.position.x + spacing } } : step;
  });
  const condition = inherit ? replaced[0].condition : item.condition;
  return [...linked, { ...item, condition, position: freePosition(linked, preferred), inputs: [after] }];
}

export function graphState(steps: Step[]) {
  const ordered = path(steps);
  const detached = steps.filter((s) => !ordered.includes(s));
  const all = [...ordered, ...detached];
  const actions = all.slice(1);
  return {
    steps,
    actions,
    ordered,
    detached,
    graph: linksFor(actions),
    backup: steps.find((s) => s.node?.kind === 'Backup')?.backup,
    nodes: all.flatMap((s) => (s.node ? [s.node] : [])),
    positions: all.map((s) => [s.position.x, s.position.y]),
  };
}

export function resolveDesignerInputs(state: ReturnType<typeof graphState>, catalog: InputCatalog) {
  const contracts = stepContracts(state.nodes, catalog);
  const ambiguous = new Map<string, string[]>();
  const graph = state.graph.map((link, index) => {
    const { inputMatching } = state.actions[index];
    if (!inputMatching || index >= state.ordered.length - 1) return link;
    const defaults = inputMatching.preserveDefaults ? (contracts[index]?.defaults ?? []) : inputMatching.useDefaults;
    const result = matchStepInputs(state.nodes, state.graph, index, contracts, defaults);
    if (result.ambiguous.length) ambiguous.set(link.id, result.ambiguous);
    return result.link;
  });
  return { ...state, graph, ambiguous, contracts };
}

export function useDesigner(state: ReturnType<typeof resolveDesignerInputs>, onChange: (steps: Step[]) => void) {
  const { steps } = state;
  const [history, setHistory] = useState({ past: [] as Step[][], future: [] as Step[][] });
  const [selection, select] = useState<string>();
  const inspected = steps.find((s) => s.id === selection);
  const selected = inspected ?? steps[0];
  const { past, future } = history;
  const update = (next: Step[]) => {
    if (next === steps || JSON.stringify(next) === JSON.stringify(steps)) return;
    // Keep an automatically arranged graph tidy across structural edits. A free
    // drop or drag is an explicit position and must survive subsequent edits.
    const linked = next.every((s) => s.id === startId || s.inputs.length);
    const structural = next.length !== steps.length || next.some((s, i) => s.inputs !== steps[i].inputs);
    if (
      linked &&
      structural &&
      arrange(steps).every((s, i) => s.position.x === steps[i].position.x && s.position.y === steps[i].position.y)
    )
      next = arrange(next);
    setHistory({ past: [...past.slice(-49), steps], future: [] });
    onChange(next);
  };
  function add(
    node: Node,
    after?: string,
    position: Point = { x: 0, y: 0 },
    before?: string | null,
    bindings?: Step['bindings'],
  ) {
    const prefix = node.kind.toLowerCase() + '-';
    let index = 1;
    // Removing a source leaves its dependants invalid until explicitly repaired.
    // Reusing its ID here could silently point inputs at another Script.
    const reserved = new Set(
      steps.flatMap((s) => [s.id, ...Object.values(s.bindings ?? {}).map((v) => outputReference(v)?.id)]),
    );
    while (reserved.has(prefix + index)) index++;
    const id = prefix + index;
    const next = insert(
      steps,
      { id, node, position, bindings, inputs: [], condition: WorkflowCondition.Success },
      after,
      before,
    );
    if (next === steps) return;
    update(next);
    select(id);
    return id;
  }
  return {
    ...state,
    clearHistory: () => {
      setHistory({ past: [], future: [] });
      select(undefined);
    },
    selected,
    inspecting: !!inspected,
    select,
    update,
    add,
    configure: (node: Node) =>
      update(
        steps.map((s) => {
          if (s !== selected || !s.node) return s;
          const before = inputTarget(s.node);
          const after = inputTarget(node);
          if (before?.id !== after?.id || s.node.kind !== node.kind)
            return {
              ...s,
              node,
              bindings: undefined,
              inputMatching: after ? { useDefaults: [] } : undefined,
            };
          return { ...s, node };
        }),
      ),
    duplicate: (step: Step) =>
      step.node &&
      add(
        step.node.kind === 'Deployment' || step.node.kind === 'Build' || step.node.kind === 'GitSync'
          ? registry[step.node.kind].initial
          : step.node,
        step.id,
        undefined,
        undefined,
        state.graph.find((link) => link.id === step.id)?.inputs,
      ),
    undo: past.length
      ? () => {
          setHistory({ past: past.slice(0, -1), future: [steps, ...future] });
          onChange(past[past.length - 1]);
        }
      : undefined,
    redo: future.length
      ? () => {
          setHistory({ past: [...past, steps], future: future.slice(1) });
          onChange(future[0]);
        }
      : undefined,
  };
}
export type Designer = ReturnType<typeof useDesigner>;
