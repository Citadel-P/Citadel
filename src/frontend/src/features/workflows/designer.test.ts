import {
  arrange,
  canConnect,
  connect,
  disconnect,
  initialGraph,
  graphState,
  resolveDesignerInputs,
  linksFor,
  insert,
  path,
  remove,
  reorder,
  type Step,
} from './designer';
import { bindingIssue, matchStepInputs } from './bindings';
import { WorkflowCondition, WorkflowStackAction } from '@/api/generated/api.types';
import { defaultNodes, stepIssues, type ScriptOption, type Node, type WorkflowLink } from './nodes';

it('compiles connections independently from screen position and rejects loops, duplicates and invalid endpoints', () => {
  const steps = initialGraph(defaultNodes, [
    [400, 0],
    [300, 0],
    [100, 0],
    [0, 0],
  ]);
  expect(path(steps).map((s) => s.id)).toEqual(['start', 'step-1', 'step-2', 'step-3']);
  const disconnected = disconnect(steps, 'step-1', 'step-2');
  expect(path(disconnected)).toHaveLength(2);
  for (const [a, b] of [
    ['step-1', 'step-1'],
    ['step-1', 'start'],
    ['step-3', 'step-2'],
    ['start', 'step-1'],
    ['step-3', 'step-1'],
    ['step-1', 'unknown'],
  ]) {
    expect(canConnect(steps, a, b)).toBe(false);
    expect(connect(steps, a, b)).toBe(steps);
  }
  expect(connect(disconnected, 'step-1', 'step-2')).toEqual(steps);
  expect(arrange(disconnected).map((s) => s.position.y)).toEqual([0, 0, 128, 128]);
});

it('links dropped steps, splices into an edge, reorders and reconnects on removal', () => {
  const delay: Step = {
    id: 'wait',
    inputs: [],
    condition: WorkflowCondition.Success,
    position: { x: 10, y: 15 },
    node: { kind: 'Delay', seconds: 10 },
  };
  const steps = initialGraph(defaultNodes);
  const detached = insert(steps, delay);
  expect(path(detached)).toEqual(steps);
  expect(path(connect(detached, 'step-3', 'wait')).at(-1)?.id).toBe('wait');
  const inserted = insert(steps, delay, 'step-1');
  expect(path(inserted).map((s) => s.id)).toEqual(['start', 'step-1', 'wait', 'step-2', 'step-3']);
  expect(path(reorder(inserted, 'wait', 1)).map((s) => s.id)).toEqual(['start', 'step-1', 'step-2', 'wait', 'step-3']);
  expect(path(remove(inserted, 'wait')).map((s) => s.id)).toEqual(['start', 'step-1', 'step-2', 'step-3']);
  expect(remove(steps, 'start')).toBe(steps);
  expect(insert(steps, { ...delay, node: { kind: 'Backup' } })).toBe(steps);
  expect(insert(initialGraph(Array(32).fill(delay.node)), delay)).toHaveLength(33);
});

it('keeps new cards clear of detached steps and leaves custom positions intact', () => {
  const wait: Step = {
    id: 'wait',
    inputs: [],
    condition: WorkflowCondition.Success,
    position: { x: 0, y: 0 },
    node: { kind: 'Delay', seconds: 10 },
  };
  const detached = disconnect(initialGraph(defaultNodes), 'start', 'step-1');
  const appended = insert(detached, wait, 'start');
  expect(appended[4].position).not.toEqual(appended[1].position);
  expect(appended.slice(1, 4)).toEqual(detached.slice(1));
  const vertical = initialGraph(defaultNodes, [
    [0, 0],
    [0, 200],
    [0, 400],
    [0, 600],
  ]);
  const inserted = insert(vertical, wait, 'step-1');
  expect(inserted.slice(2, 4)).toEqual([{ ...vertical[2], inputs: ['wait'] }, vertical[3]]);
  expect(path(inserted).map((s) => s.id)).toEqual(['start', 'step-1', 'wait', 'step-2', 'step-3']);
});

it('fits insertions and drops within the position limits even at the edge of the canvas', () => {
  const steps = initialGraph([], [[100000, -100000]]);
  const wait: Step = {
    id: 'wait',
    inputs: [],
    condition: WorkflowCondition.Success,
    position: { x: 130000, y: -110000 },
    node: { kind: 'Delay', seconds: 10 },
  };
  for (const added of [insert(steps, wait), insert(steps, wait, 'start')]) {
    expect(added[1].position.x).toBe(100000);
    expect(added[1].position.y).toBeGreaterThan(-100000);
    expect(added[1].position.y).toBeLessThanOrEqual(100000);
  }
});

it('branches, joins, inserts into one edge and preserves IDs and dependencies after a round trip', () => {
  const wait: Step = {
    id: 'wait',
    position: { x: 0, y: 0 },
    node: { kind: 'Delay', seconds: 10 },
    inputs: [],
    condition: WorkflowCondition.Success,
  };
  const branch = insert(initialGraph(defaultNodes), wait, 'step-1', null);
  const joined = connect(branch, 'wait', 'step-3');
  expect(path(joined).map((s) => s.id)).toEqual(['start', 'step-1', 'step-2', 'wait', 'step-3']);
  expect(joined[3].inputs).toEqual(['step-2', 'wait']);
  expect(canConnect(joined, 'step-3', 'step-1')).toBe(false);
  expect(canConnect(joined, 'wait', 'step-3')).toBe(false);
  expect(reorder(joined, 'wait', 1)).toBe(joined);
  const cut = disconnect(joined, 'step-1', 'wait');
  expect(path(cut).map((s) => s.id)).toEqual(['start', 'step-1', 'step-2']);
  const inserted = insert(joined, { ...wait, id: 'extra' }, 'step-1', 'wait');
  expect(inserted[2].inputs).toEqual(['step-1']);
  expect(inserted[4].inputs).toEqual(['extra']);
  expect(remove(inserted, 'extra')[4].inputs).toEqual(['step-1']);
  const ordered = path(inserted);
  const actions = ordered.slice(1);
  expect(
    initialGraph(
      actions.map((s) => s.node!),
      ordered.map((s) => [s.position.x, s.position.y]),
      undefined,
      linksFor(actions),
    ),
  ).toEqual(ordered);
});

function link(id: string, needs: string[] = [], condition = WorkflowCondition.Success): WorkflowLink {
  return { id, needs, condition };
}

it('guards sequential Script reuse and disallows failure conditions at entry', () => {
  const script: Node = { kind: 'Script', scriptId: 'test' };
  expect(stepIssues([script, script], undefined, [link('a'), link('b')])[1]).toMatch(/in sequence/);
  expect(
    stepIssues([script, script], undefined, [link('a'), link('b', ['a'], WorkflowCondition.Failure)]).some(Boolean),
  ).toBe(false);
  expect(stepIssues([script], undefined, [link('a', [], WorkflowCondition.Failure)])[0]).toMatch(/previous step/);
});

it('checks successful Stack ancestry and the longest deployment-to-health path, excluding unrelated branches', () => {
  const delay: Node = { kind: 'Delay', seconds: 200 };
  const nodes: Node[] = [{ kind: 'Backup' }, { kind: 'Deploy' }, delay, delay, { kind: 'Health' }];
  const links = [link('a'), link('b', ['a']), link('c', ['b']), link('d', ['b']), link('e', ['c', 'd'])];
  expect(stepIssues(nodes, undefined, links).some(Boolean)).toBe(false);
  expect(stepIssues(nodes, undefined, [...links.slice(0, 3), link('d', ['c']), links[4]])[3]).toMatch(/five minutes/);
  expect(
    stepIssues(nodes, undefined, [
      ...links.slice(0, 2),
      link('c', ['b'], WorkflowCondition.Always),
      links[3],
      link('e', ['c']),
    ])[4],
  ).toMatch(/On success/);
  expect(stepIssues(nodes, undefined, [...links.slice(0, 4), link('e', ['a'])])[4]).toMatch(/Deploy Stack/);
});

it('reserves hand-placed slots for YAML graphs that add unpositioned actions', () => {
  const steps = initialGraph(defaultNodes, [[710, 120], undefined, [272, 0], [272, 128]]);
  expect(steps[0].position).toEqual({ x: 710, y: 120 });
  expect(steps[1].position).toEqual({ x: 272, y: 256 });
  expect(steps[2].position).toEqual({ x: 272, y: 0 });
  expect(steps[3].position).toEqual({ x: 272, y: 128 });
});

it('rejects duplicate IDs, duplicate dependencies, cycles and references to unknown actions', () => {
  const [backup, deploy, health] = defaultNodes;
  const graph = [link('a'), link('b', ['a']), link('c', ['b'])];
  expect(stepIssues(defaultNodes, undefined, [...graph.slice(0, 2), link('b', ['a'])])[2]).toMatch(/unique step ID/);
  expect(stepIssues(defaultNodes, undefined, [...graph.slice(0, 2), link('c', ['b', 'b'])])[2]).toMatch(
    /dependency once/,
  );
  for (const id of ['b', 'c', 'missing', 'start']) {
    expect(stepIssues([backup, deploy, health], undefined, [graph[0], link('b', [id]), graph[2]])[1]).toMatch(
      /earlier step/,
    );
  }
  expect(stepIssues(defaultNodes, undefined, graph.slice(0, 2))[0]).toMatch(/one connection/);
});

it('marks every parallel occurrence of a Script, even when it depends on an earlier attempt', () => {
  const script: Node = { kind: 'Script', scriptId: 'test' };
  const issues = stepIssues([script, script, script], undefined, [link('a'), link('b'), link('c', ['a'])]);
  expect(issues[1]).toMatch(/Step 1/);
  expect(issues[2]).toMatch(/Step 2/);
});

it('reserves enough concurrency for mandatory health delays, independent of the longest path', () => {
  const delay: Node = { kind: 'Delay', seconds: 150 };
  const nodes: Node[] = [{ kind: 'Backup' }, { kind: 'Deploy' }, delay, delay, { kind: 'Health' }];
  const graph = [
    link('backup'),
    link('deploy', ['backup']),
    link('a', ['deploy']),
    link('b', ['deploy']),
    link('health', ['a', 'b']),
  ];
  expect(stepIssues(nodes, undefined, graph, 1)[3]).toMatch(/Parallel steps/);
  expect(stepIssues(nodes, undefined, graph, 2).some(Boolean)).toBe(false);
  expect(stepIssues(nodes, undefined, [...graph.slice(0, 4), link('health', ['a'])], 1).some(Boolean)).toBe(false);
  expect(
    stepIssues(
      nodes,
      undefined,
      [...graph.slice(0, 3), link('b', ['deploy'], WorkflowCondition.Failure), graph[4]],
      1,
    )[4],
  ).toMatch(/would be skipped/);
  const optional: Node[] = [...nodes.slice(0, 4), { kind: 'Script', scriptId: 'cleanup' }, nodes[4]];
  const conditional = [
    ...graph.slice(0, 3),
    link('b', ['deploy'], WorkflowCondition.Failure),
    link('cleanup', ['b'], WorkflowCondition.Always),
    link('health', ['a', 'cleanup']),
  ];
  expect(stepIssues(optional, undefined, conditional, 1).some(Boolean)).toBe(false);
  conditional[4] = link('cleanup', ['b']);
  expect(stepIssues(optional, undefined, conditional, 1)[5]).toMatch(/would be skipped/);
  const five = ['a', 'b', 'c', 'd', 'e'];
  const busy: Node[] = [
    { kind: 'Backup' },
    { kind: 'Deploy' },
    ...five.map((): Node => ({ kind: 'Delay', seconds: 240 })),
    { kind: 'Health' },
  ];
  const many = [graph[0], graph[1], ...five.map((id) => link(id, ['deploy'])), link('health', five)];
  expect(stepIssues(busy, undefined, many).find(Boolean)).toMatch(/Parallel steps/);
  expect(stepIssues(busy, undefined, many, 5).some(Boolean)).toBe(false);
});

it.each([WorkflowCondition.Failure, WorkflowCondition.Always])(
  'preserves %s branches when inserting into a single edge and removing the inserted step',
  (condition) => {
    const nodes: Node[] = [
      { kind: 'Script', scriptId: 'deploy' },
      { kind: 'Script', scriptId: 'notify' },
    ];
    const steps = initialGraph(nodes, undefined, undefined, [link('deploy'), link('notify', ['deploy'], condition)]);
    const wait: Step = {
      id: 'wait',
      inputs: [],
      node: { kind: 'Delay', seconds: 10 },
      position: { x: 0, y: 0 },
      condition: WorkflowCondition.Success,
    };
    const inserted = insert(steps, wait, 'deploy', 'notify');
    expect(linksFor(path(inserted).slice(1))).toEqual([
      link('deploy'),
      link('wait', ['deploy'], condition),
      link('notify', ['wait']),
    ]);
    expect(linksFor(path(remove(inserted, 'wait')).slice(1))).toEqual(linksFor(steps.slice(1)));
    expect(insert(steps, { ...wait, node: { kind: 'Backup' } }, 'deploy', 'notify')).toBe(steps);
    const joined = initialGraph([...nodes, { kind: 'Script', scriptId: 'joined' }], undefined, undefined, [
      link('deploy'),
      link('notify'),
      link('joined', ['deploy', 'notify'], condition),
    ]);
    const splice = insert(joined, wait, 'deploy', 'joined');
    expect(linksFor(path(splice).slice(1))).toEqual([
      link('deploy'),
      link('notify'),
      link('wait', ['deploy']),
      link('joined', ['wait', 'notify'], condition),
    ]);
  },
);

it('balances parallel branches around their input and centres their join without changing order', () => {
  const delay: Node = { kind: 'Delay', seconds: 1 };
  const graph = [link('a'), link('b', ['a']), link('c', ['a']), link('d', ['b', 'c'])];
  const steps = initialGraph([delay, delay, delay, delay], undefined, undefined, graph);
  expect(steps.map((s) => s.position.y)).toEqual([0, 0, -64, 64, 0]);
  expect(steps[2].position.x).toBe(steps[3].position.x);
  expect(steps[4].position.x).toBeGreaterThan(steps[3].position.x);
  expect(linksFor(path(steps).slice(1))).toEqual(graph);
  expect(arrange(steps)).toEqual(steps);
});

it('requires a dependency path for repeated Stack targets across different lifecycle actions', () => {
  const stop: Node = { kind: 'StackAction', stackId: 'api', action: WorkflowStackAction.Stop };
  const start: Node = { ...stop, action: WorkflowStackAction.Start };
  const graph = [link('stop-worker'), link('start-worker')];
  expect(stepIssues([stop, start], undefined, graph)[1]).toMatch(/in sequence/);
  expect(stepIssues([stop, { ...start, stackId: 'other' }], undefined, graph).some(Boolean)).toBe(false);
  expect(stepIssues([stop, { kind: 'Delay', seconds: 10 }, start]).some(Boolean)).toBe(false);
  expect(stepIssues([stop, { kind: 'Backup' }], undefined, undefined, 4, 'api')[0]).toMatch(/different Stack/);
});

it('only auto-links unique typed ancestors and leaves saved mappings and defaults alone', () => {
  const scripts: ScriptOption[] = [
    { value: 'first', contract: { inputs: {}, outputs: { image: 'string', version: 'number', ready: 'string' } } },
    { value: 'second', contract: { inputs: {}, outputs: { image: 'string', other: 'boolean' } } },
    {
      value: 'verify',
      contract: { inputs: { image: 'string', version: 'number', ready: 'boolean' }, outputs: {}, defaults: ['image'] },
    },
  ];
  const steps = initialGraph([
    { kind: 'Script', scriptId: 'first' },
    { kind: 'Script', scriptId: 'second' },
    { kind: 'Delay', seconds: 1 },
    { kind: 'Script', scriptId: 'verify' },
  ]);
  steps[2].inputs = ['start'];
  steps[3].inputs = ['step-1'];
  const resolve = (draft = steps) => resolveDesignerInputs(graphState(draft), { scripts });
  expect(resolve().graph[3].inputs).toBeUndefined();
  const version = '${{ steps.step-1.outputs.version }}';
  const reconnected = connect(disconnect(steps, 'step-3', 'step-4'), 'step-3', 'step-4');
  expect(resolve(reconnected).graph[3].inputs).toEqual({ version });
  steps[4].inputMatching = { useDefaults: [] };
  expect(resolve().graph[3].inputs).toEqual({ image: '${{ steps.step-1.outputs.image }}', version });
  const joined = connect(steps, 'step-2', 'step-4');
  expect(resolve(joined).ambiguous.get('step-4')).toEqual(['image']);
  expect(resolve(joined).graph[3].inputs).toEqual({ version });
  joined[4].bindings = { image: '${{ steps.step-2.outputs.image }}', version: 0 };
  expect(resolve(joined).ambiguous.size).toBe(0);
  expect(resolve(joined).graph[3].inputs).toEqual(joined[4].bindings);
  expect(resolve(disconnect(joined, 'step-2', 'step-4')).graph[3].inputs).toEqual(joined[4].bindings);
  steps[3].condition = WorkflowCondition.Always;
  expect(resolve().graph[3].inputs).toBeUndefined();
  steps[4].condition = WorkflowCondition.Failure;
  expect(resolve().graph[3].inputs).toBeUndefined();
});

it('matches native Deployment metadata to a connected step with the same input type', () => {
  const nodes: Node[] = [
    { kind: 'Deployment', deploymentId: 'app' },
    { kind: 'Script', scriptId: 'check' },
  ];
  const graph = [link('apply'), link('check', ['apply'])];
  const contracts = [undefined, { inputs: { deploymentId: 'string' }, outputs: {} }];
  const matched = matchStepInputs(nodes, graph, 1, contracts, []).link;
  expect(matched.inputs).toEqual({ deploymentId: '${{ steps.apply.outputs.deploymentId }}' });
  expect(bindingIssue(nodes, [graph[0], matched], 1, contracts)).toBeUndefined();
  expect(bindingIssue(nodes, [graph[0], { ...matched, needs: [] }], 1, contracts)).toMatch(/connected upstream/);
  const mismatch = [undefined, { inputs: { deploymentId: 'number' }, outputs: {} }];
  expect(matchStepInputs(nodes, graph, 1, mismatch, []).link.inputs).toBeUndefined();
  expect(bindingIssue(nodes, [graph[0], matched], 1, mismatch)).toMatch(/requires number/);
});
