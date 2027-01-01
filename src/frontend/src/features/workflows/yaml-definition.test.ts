import { graphState, initialGraph } from './designer';
import {
  AlertType,
  WorkflowCondition,
  WorkflowEventOutcome,
  type WorkflowDefinitionView,
} from '@/api/generated/api.types';
import {
  dependencyCompletions,
  earlierSteps,
  inputCompletions,
  readWorkflowYaml,
  stackSuggestions,
  workflowYaml,
  type Catalog,
} from './yaml-definition';

const catalog: Catalog = {
  stacks: [{ label: 'Example', value: 'stack-id' }],
  platforms: [],
  containers: [],
  actionDeployments: [],
  actionStacks: [
    { label: 'Worker · Local', name: 'Worker', value: 'worker-id' },
    { label: 'Example', value: 'stack-id' },
  ],
  policies: [{ label: 'Files', value: 'policy-id' }],
  gitRepositories: [],
  builds: [],
  deployments: [{ label: 'Demo · Local', value: 'deployment-id' }],
  scripts: [{ label: 'Verify', value: 'script-id' }],
  rules: [{ label: 'Oops', value: 'rule-id' }],
};
const draft: WorkflowDefinitionView = {
  id: 'workflow',
  version: 7,
  name: 'Test',
  nodes: [
    { kind: 'Script', scriptId: 'script-id' },
    { kind: 'Delay', seconds: 1 },
    { kind: 'Deployment', deploymentId: 'deployment-id' },
  ],
  graph: [
    { id: 'check', needs: [], condition: WorkflowCondition.Success },
    { id: 'wait', needs: [], condition: WorkflowCondition.Success },
    { id: 'apply', needs: ['check', 'wait'], condition: WorkflowCondition.Always },
  ],
  event: { scriptId: 'script-id', outcome: WorkflowEventOutcome.Failed },
  enabled: false,
  parallelism: 2,
  description: 'Timing',
  positions: [
    [0, 100],
    [120, 0],
    [120, 150],
    [400, -70],
  ],
  failureRuleId: 'rule-id',
};

it('round trips the visual graph, layout and trigger without importing a workflow identity', () => {
  const yaml = workflowYaml(draft, catalog);
  expect(yaml).toContain('script-id # Verify');
  expect(yaml).not.toContain('version:');
  expect(readWorkflowYaml(yaml, { ...draft, id: 'other', version: 0 }, catalog)).toEqual({
    definition: { ...draft, id: 'other', version: 0 },
    targets: { stacks: false, refs: { scripts: ['script-id'], deployments: ['deployment-id'] }, rules: true },
  });
});

it('supports a concise chain with named targets and schedules', () => {
  const result = readWorkflowYaml(
    `name: Stack-rollout
stack: Example
backupPolicy: Files
schedule: {cron: "0 2 * * *", timeZone: UTC}
steps:
  - backup: true
  - deploy: true
  - delay: 5
  - health: true
  - script: Verify
alerts: {failure: Oops}
`,
    draft,
    catalog,
  );
  expect(result.definition).toMatchObject({
    stackId: 'stack-id',
    backupPolicyId: 'policy-id',
    failureRuleId: 'rule-id',
    schedule: { cron: '0 2 * * *', timeZone: 'UTC' },
    nodes: [
      { kind: 'Backup' },
      { kind: 'Deploy' },
      { kind: 'Delay', seconds: 5 },
      { kind: 'Health' },
      { kind: 'Script', scriptId: 'script-id' },
    ],
  });
  expect(result.definition?.graph?.[4].needs).toEqual(['step-4']);
  expect(result.definition?.event).toBeUndefined();
  expect(result.definition?.positions).toHaveLength(6);
  expect(readWorkflowYaml(workflowYaml(result.definition!, catalog), draft, catalog).definition).toEqual(
    result.definition,
  );
});

it.each([
  ['name: Two words', 'workflow name'],
  ['name: -invalid', 'workflow name'],
  ['name: ' + 'x'.repeat(65), 'workflow name'],
  ['name: "bad\\u0085name"', 'workflow name'],
  ['name: Valid\ndescription: "bad\\0value"', 'description'],
])('rejects invalid metadata at the affected YAML field (%s)', (metadata, field) => {
  const result = readWorkflowYaml(metadata + '\nsteps: [{script: Verify}]', draft, catalog);
  expect(result.issue?.message).toContain(field);
  expect(result.issue?.lineNumber).toBe(metadata.split('\n').length);
});

it.each([
  'id: changed',
  'name: Another',
  'parallelism: 0',
  'schedule: {cron: wrong, timeZone: UTC}',
  'event: {script: Verify, outcome: Invalid}',
  'event: {script: Verify, outcome: Failed}\nschedule: {cron: "0 2 * * *", timeZone: UTC}',
  'steps: [{script: Missing}]',
  'steps: [{id: start, script: Verify}]',
  'steps: [{script: Verify, needs: [future]}]',
  'steps: [{script: Verify, needs: [], condition: Failure}]',
  'steps: [{script: Verify, deployment: demo}]',
  'steps: [{script: Verify, at: [100001, 0]}]',
  'steps: [{script: Verify, custom: 2}]',
  'steps: [&a {script: Verify}, *a]',
  'steps: [{script: Verify}]\n---\nname: Surprise',
])('rejects invalid YAML before updating the draft — %s', (invalid) => {
  const source = 'name: Check\n' + invalid + (invalid.startsWith('steps:') ? '' : '\nsteps: [{script: Verify}]');
  expect(readWorkflowYaml(source, draft, catalog).issue).toBeDefined();
});

it.each([
  'name: Check\nparallelism: 2\nste:\n  - script: Verify',
  'name: Check\nsteps:\n  - id: check\n    scrpt: Verify',
])('rejects unknown fields while leaving their markers to the YAML schema — %s', (source) => {
  const result = readWorkflowYaml(source, draft, catalog);
  expect(result.definition).toBeUndefined();
  expect(result.issue?.message).toContain('Unknown field');
  expect(result.issue?.lineNumber).toBeUndefined();
});

it('reports ambiguous names on the offending step and offers ID-based disambiguation', () => {
  const duplicate = { ...catalog, scripts: [...catalog.scripts, { value: 'script-2', label: 'Verify' }] };
  const source = 'name: Example\nsteps:\n  - script: Verify\n';
  expect(readWorkflowYaml(source, draft, duplicate).issue).toMatchObject({
    lineNumber: 3,
    message: expect.stringMatching(/ambiguous/i),
  });
  expect(readWorkflowYaml(source.replace('Verify', 'script-2'), draft, duplicate).definition?.nodes).toEqual([
    { kind: 'Script', scriptId: 'script-2' },
  ]);
});

it('does not retarget a deleted UUID or cross Stack policy and alert scopes', () => {
  const missing = '01234567-abcd-4567-89ab-cdef12345678';
  const scoped = {
    ...catalog,
    scripts: [{ value: 'other', label: missing }],
    policies: [{ value: 'policy', label: 'Files', stackId: 'other' }],
    rules: [{ value: 'rule', label: 'Oops', type: AlertType.WorkflowFailed }],
  };
  expect(readWorkflowYaml('name: Demo\nsteps: [{script: ' + missing + '}]', draft, scoped).issue?.message).toMatch(
    /available script/,
  );
  const stack = 'name: Demo\nstack: Example\nbackupPolicy: Files\nsteps: [{backup: true}]';
  expect(readWorkflowYaml(stack, draft, scoped).issue?.message).toMatch(/backup policy/);
  const rules = [{ value: 'rule', label: 'Oops', type: AlertType.WorkflowFailed, stackIds: ['other'] }];
  expect(
    readWorkflowYaml(stack + '\nalerts: {success: Oops}', draft, { ...catalog, rules: scoped.rules }).issue?.message,
  ).toMatch(/alert rule/);
  expect(readWorkflowYaml(stack + '\nalerts: {failure: Oops}', draft, { ...catalog, rules }).issue?.message).toMatch(
    /alert rule/,
  );
});

it.each([
  '%YAML 1.1\n---\nname: Test\nsteps: [{script: Verify}]',
  'name: Example\nalerts: !!set { one, two }\nsteps: [{script: Verify}]',
  'name: Example\nalerts: !!timestamp 2000-01-01\nsteps: [{script: Verify}]',
  'name: Example\nalerts: !!omap []\nsteps: [{script: Verify}]',
  'name: Example\nsteps: [{id: same, script: Verify}, {id: same, delay: 1}]',
  'name: Example\nsteps: [{id: step-2, script: Verify}, {delay: 1}]',
  'name: Example\nsteps: [{script: Verify}, {delay: 1, needs: [step-1, step-1]}]',
  'name: Example\nsteps: [{script: Verify, needs: [step-1]}]',
  'name: Example\nsteps: [{script: Verify, condition: never}]',
  'name: Example\nsteps: [{script: Verify, at: [1, .nan]}]',
  'name: Example\nsteps: [{script: Verify}]\nschedule: {cron: "0 0 * * *", timeZone: "+02:00"}',
])('rejects malformed or ambiguous definitions before rendering — %s', (source) => {
  const result = readWorkflowYaml(source, draft, catalog);
  expect(result.issue).toBeDefined();
  expect(result.definition).toBeUndefined();
});

it('preserves string IDs and names resembling YAML scalars, including comments and multiline descriptions', () => {
  const def: WorkflowDefinitionView = {
    ...draft,
    name: 'true',
    description: 'first line\nname: invalid\n',
    graph: [
      { id: 'null', needs: [], condition: WorkflowCondition.Success },
      { id: '123', needs: ['null'], condition: WorkflowCondition.Success },
      { id: 'false', needs: ['123'], condition: WorkflowCondition.Success },
    ],
  };
  const names = { ...catalog, scripts: [{ label: 'Verify\nname: Hidden', value: 'script-id' }] };
  const serialized = workflowYaml(def, names);
  expect(readWorkflowYaml(serialized, draft, names).definition).toEqual(def);
});

it('resolves a unique short Deployment name and rejects ambiguous names across platforms', () => {
  const deployments = [{ name: 'Demo', label: 'Demo · Local', value: 'first' }];
  const source = 'name: Example\nsteps: [{deployment: Demo}]';
  expect(readWorkflowYaml(source, draft, { ...catalog, deployments }).definition?.nodes[0]).toEqual({
    kind: 'Deployment',
    deploymentId: 'first',
  });
  deployments.push({ name: 'Demo', label: 'Demo · Cloud', value: 'second' });
  expect(readWorkflowYaml(source, draft, { ...catalog, deployments }).issue?.message).toMatch(/ambiguous/i);
  expect(
    readWorkflowYaml(source.replace('Demo', 'Demo · Cloud'), draft, { ...catalog, deployments }).definition?.nodes[0],
  ).toEqual({ kind: 'Deployment', deploymentId: 'second' });
});

it('applies the same concurrency limit as the visual editor to health checks', () => {
  const source = `name: Check
parallelism: 1
stack: Example
backupPolicy: Files
steps:
  - backup: true
  - deploy: true
  - delay: 150
    needs: [step-2]
  - delay: 150
    needs: [step-2]
  - health: true
    needs: [step-3, step-4]`;
  expect(readWorkflowYaml(source, draft, catalog).issue?.message).toMatch(/Parallel steps/);
  expect(readWorkflowYaml(source.replace('parallelism: 1', 'parallelism: 2'), draft, catalog).definition).toBeDefined();
});

it('suggests preceding dependencies only, including implicit IDs but excluding comments and descriptions', () => {
  const previous =
    'name: Example\ndescription: |\n  id: fake\nsteps:\n  - script: Verify\n  - id: wait\n    delay: 1\n';
  expect(earlierSteps(previous, false)).toEqual(['step-1']);
  expect(earlierSteps(previous, true)).toEqual(['step-1', 'wait']);
});

it('completes one dependency without replacing or repeating siblings', () => {
  const previous =
    'steps:\n  - id: api\n    script: Verify\n  - id: worker\n    delay: 1\n  - id: release\n    script: Verify\n';
  expect(dependencyCompletions(previous, false, '[api, wo', ']')).toEqual([
    { offset: 6, label: 'worker', insertText: '"worker"' },
  ]);
  expect(dependencyCompletions(previous, false, '[', ', "worker"]')).toEqual([
    { offset: 1, label: 'api', insertText: '"api"' },
  ]);
  expect(dependencyCompletions(previous, false, '["api", ', '')).toEqual([
    { offset: 8, label: 'worker', insertText: '"worker"]' },
  ]);
});

it('round trips Stack lifecycle steps without requiring a protected Stack or a policy', () => {
  const source = `name: Maintenance
steps:
  - stackAction: {stack: Worker, action: Stop}
  - delay: 30
  - stackAction:
      stack: Worker
      action: Start`;
  const result = readWorkflowYaml(source, draft, catalog);
  expect(result.targets).toMatchObject({ stacks: false, refs: { actionStacks: expect.any(Array) } });
  const definition = result.definition!;
  expect(definition.nodes).toEqual([
    { kind: 'StackAction', stackId: 'worker-id', action: 'Stop' },
    { kind: 'Delay', seconds: 30 },
    { kind: 'StackAction', stackId: 'worker-id', action: 'Start' },
  ]);
  expect(definition.stackId).toBeUndefined();
  expect(definition.backupPolicyId).toBeUndefined();
  const yaml = workflowYaml(definition, catalog);
  expect(yaml).toContain('stack: worker-id # Worker · Local');
  expect(readWorkflowYaml(yaml, draft, catalog).definition).toEqual(definition);
  expect(readWorkflowYaml(source.replace('action: Start', 'action: Delete'), draft, catalog).issue?.message).toMatch(
    /Stack action/,
  );
  expect(readWorkflowYaml(source, draft, { ...catalog, actionStacks: [] }).issue?.message).toMatch(/available Stack/);
});

it('keeps lifecycle suggestions separate from the backup Stack and rejects conflicting targets', () => {
  const source = `name: Maintenance
stack: Example
backupPolicy: Files
steps:
  - backup: true
  - stackAction:
      stack:
      action: Restart`;
  expect(stackSuggestions(source, 2, catalog)).toEqual(catalog.stacks);
  expect(stackSuggestions(source, 7, catalog)).toEqual([catalog.actionStacks[0]]);
  expect(readWorkflowYaml(source.replace('stack:\n', 'stack: Example\n'), draft, catalog).issue).toMatchObject({
    lineNumber: 6,
    message: expect.stringMatching(/different Stack/),
  });
  expect(readWorkflowYaml(source.replace('stack:\n', 'stack: Worker\n'), draft, catalog).definition).toBeDefined();
});

const scriptCatalog: Catalog = {
  ...catalog,
  scripts: [
    { value: 'source', label: 'Collect', contract: { inputs: {}, outputs: { tag: 'string' } } },
    {
      value: 'sink',
      label: 'Publish',
      contract: {
        inputs: { tag: 'string', enabled: 'boolean', count: 'number', names: 'string[]' },
        outputs: {},
        defaults: ['enabled', 'count', 'names'],
      },
    },
  ],
};
const boundYaml = [
  'name: Publish',
  'steps:',
  '  - id: collect',
  '    script: Collect',
  '  - id: other',
  '    deployment: deployment-id',
  '    needs: []',
  '  - id: wait',
  '    delay: 1',
  '    needs: [collect]',
  '  - script: Publish',
  '    needs: [wait]',
  '    inputs:',
  '      tag: ${{steps.collect.outputs.tag}}',
  '      count: ${{ steps.wait.outputs.seconds }}',
  '      enabled: false',
  '      names: [one, two]',
].join('\n');

it('preserves public inputs through the visual graph, YAML and workflow activity', () => {
  const { definition } = readWorkflowYaml(boundYaml, draft, scriptCatalog);
  expect(definition?.graph?.[3].inputs).toEqual({
    tag: '${{steps.collect.outputs.tag}}',
    count: '${{ steps.wait.outputs.seconds }}',
    enabled: false,
    names: ['one', 'two'],
  });
  const graph = graphState(initialGraph(definition!.nodes, undefined, undefined, definition!.graph!)).graph;
  expect(graph).toEqual(definition?.graph);
  expect(workflowYaml(definition!, scriptCatalog, 'activity')).toContain('${{steps.collect.outputs.tag}}');
  const yaml = workflowYaml(definition!, scriptCatalog);
  expect(readWorkflowYaml(yaml, draft, scriptCatalog).definition).toEqual(definition);
});

it.each([
  ['${{steps.collect.outputs.tag}}', '${{ steps.other.outputs.deploymentId }}', /upstream/],
  ['${{steps.collect.outputs.tag}}', '${{ steps.collect.outputs.logs }}', /upstream/],
  ['${{steps.collect.outputs.tag}}', '${{ steps.wait.outputs.seconds }}', /requires string/],
  ['${{steps.collect.outputs.tag}}', 'v-${{ steps.collect.outputs.tag }}', /entire value/],
  ['${{steps.collect.outputs.tag}}', 'password=example', /public/],
  ['tag: ${{steps.collect.outputs.tag}}', '', /Provide a value/],
  ['tag:', 'unknown:', /does not declare/],
  ['[one, two]', '[one, 2]', /list/],
  ['[one, two]', '["' + 'a'.repeat(4097) + '"]', /4 KiB/],
  ['delay: 1', 'delay: 1\n    inputs: {x: 2}', /does not accept inputs/],
])('rejects invalid Script bindings in case %#', (from, to, reason) => {
  const result = readWorkflowYaml(boundYaml.replace(from, to), draft, scriptCatalog);
  expect(result.issue?.message).toMatch(reason);
});

it('offers only unused Script input names and type-compatible upstream outputs', () => {
  const keys = inputCompletions(boundYaml, 14, '      t', scriptCatalog);
  expect(keys?.map((k) => k.label)).toEqual(['tag']);
  const sources = inputCompletions(boundYaml, 14, '      tag: ', scriptCatalog);
  expect(sources?.map((s) => s.insertText)).toEqual([
    '${{ steps.collect.outputs.scriptRunId }}',
    '${{ steps.collect.outputs.tag }}',
  ]);
  expect(inputCompletions(boundYaml, 11, '    script: ', scriptCatalog)).toBeUndefined();
});

it('accepts a backup snapshot list and omits Script inputs that have defaults', () => {
  const source = [
    'name: Backup',
    'stack: Example',
    'backupPolicy: Files',
    'steps:',
    '  - id: snapshot',
    '    backup: true',
    '  - script: Publish',
    '    inputs:',
    '      tag: nightly',
    '      names: ${{ steps.snapshot.outputs.snapshotIds }}',
  ].join('\n');
  expect(readWorkflowYaml(source, draft, scriptCatalog).definition?.graph?.[1].inputs).toEqual({
    tag: 'nightly',
    names: '${{ steps.snapshot.outputs.snapshotIds }}',
  });
});

it('bounds encoded input maps per step and across the full workflow', () => {
  const block = '  - script: Publish\n    inputs:\n      tag: ' + 'é'.repeat(2048) + '\n';
  const base = 'name: Publish\nsteps:\n';
  const large = block + '      names: [' + 'a'.repeat(4096) + ']';
  expect(readWorkflowYaml(base + large, draft, scriptCatalog).issue?.message).toContain('8 KiB');
  expect(readWorkflowYaml(base + block.repeat(8), draft, scriptCatalog).issue?.message).toContain('32 KiB');
});

it('round trips a Build Project and validates its typed outputs as Script inputs', () => {
  const options = {
    ...catalog,
    builds: [{ label: 'Application', value: 'project' }],
    scripts: [
      {
        label: 'Verify',
        value: 'verify',
        contract: { inputs: { image: 'string', references: 'string[]' }, outputs: {} },
      },
    ],
  };
  const source = [
    'name: Build-and-verify',
    'steps:',
    '  - id: publish',
    '    build: Application',
    '  - script: Verify',
    '    inputs:',
    '      image: ${{ steps.publish.outputs.image }}',
    '      references: ${{ steps.publish.outputs.imageReferences }}',
  ].join('\n');
  const result = readWorkflowYaml(source, draft, options);
  expect(result.issue).toBeUndefined();
  expect(result.targets?.refs.builds).toEqual(['Application']);
  expect(result.definition?.nodes[0]).toEqual({ kind: 'Build', buildProjectId: 'project' });
  expect(readWorkflowYaml(workflowYaml(result.definition!, options), draft, options).definition).toEqual(
    result.definition,
  );
  expect(
    readWorkflowYaml(source.replace('outputs.imageReferences', 'outputs.imageDigest'), draft, options).issue?.message,
  ).toContain('string[]');
  expect(readWorkflowYaml(source + '\n  - build: Application', draft, options).issue?.message).toMatch(
    /different Build Project/,
  );
});

it('round trips a Git sync and binds typed results to a downstream Script', () => {
  const options = {
    ...catalog,
    gitRepositories: [{ name: 'Source', label: 'Source · main', value: 'repo' }],
    scripts: [
      {
        label: 'Verify',
        value: 'verify',
        contract: { inputs: { commitSha: 'string', changed: 'boolean', branch: 'string' }, outputs: {} },
      },
    ],
  };
  const source = [
    'name: Sync-and-verify',
    'steps:',
    '  - id: source',
    '    gitSync: Source',
    '  - script: Verify',
    '    inputs:',
    '      branch: ${{ steps.source.outputs.branch }}',
    '      commitSha: ${{ steps.source.outputs.commitSha }}',
    '      changed: ${{ steps.source.outputs.changed }}',
  ].join('\n');
  const result = readWorkflowYaml(source, draft, options);
  expect(result.issue).toBeUndefined();
  expect(result.targets?.refs.gitRepositories).toEqual(['Source']);
  expect(result.definition?.nodes[0]).toEqual({ kind: 'GitSync', gitRepositoryId: 'repo' });
  expect(readWorkflowYaml(workflowYaml(result.definition!, options), draft, options).definition).toEqual(
    result.definition,
  );
  expect(
    readWorkflowYaml(source.replace('outputs.changed', 'outputs.branch'), draft, options).issue?.message,
  ).toContain('boolean');
  expect(readWorkflowYaml(source + '\n  - gitSync: Source', draft, options).issue?.message).toContain('only once');
});

it('round trips lifecycle targets and rejects a Container from another Platform', () => {
  const catalogWithActions = {
    ...catalog,
    actionDeployments: [{ value: 'app', label: 'App' }],
    platforms: [{ value: 'p1', label: 'Host' }],
    containers: [{ value: 'c1', label: 'web', platformId: 'p1' }],
  };
  const source =
    'name: cycle\nsteps:\n  - deploymentAction: {deployment: App, action: Stop}\n  - containerAction: {platform: Host, container: c1, action: Resume}';
  const result = readWorkflowYaml(source, draft, catalogWithActions);
  expect(result.definition?.nodes).toEqual([
    { kind: 'DeploymentAction', deploymentId: 'app', action: 'Stop' },
    { kind: 'ContainerAction', platformId: 'p1', containerId: 'c1', action: 'Resume' },
  ]);
  expect(
    readWorkflowYaml(workflowYaml(result.definition!, catalogWithActions), draft, catalogWithActions).definition,
  ).toEqual(result.definition);
  expect(
    readWorkflowYaml(source, draft, {
      ...catalogWithActions,
      containers: [{ value: 'c1', label: 'web', platformId: 'p2' }],
    }).issue?.message,
  ).toContain('available Container');
});
