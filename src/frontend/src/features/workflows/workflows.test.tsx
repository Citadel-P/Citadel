import { ResourceFormView } from '@/pages/resource-form-view';
import * as files from '@/components/custom/workload-file-editor';
import { WorkflowFormComponents } from './form';
import { act, fireEvent, screen, within, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import {
  WorkflowStackAction,
  type PatchWorkflowMetadataInput,
  type WorkflowDefinitionView,
  type WorkflowRunView,
} from '@/api/generated/api.types';
import { renderCitadel, renderCitadelRoutes } from '@/test/render-citadel';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { server } from '@/test/server';
import { WorkflowComponents } from './index';
import { RegularResourceView } from '@/pages/regular-resource';
import { ActiveStackWorkflow } from './runs';
import { checkCron } from './config';
import { stepIssues } from './nodes';
import { WorkflowMembership } from './definitions';
import { nodeState } from './graph';
import { targetStatus } from './target-field';

vi.mock('@/lib/monaco', () => ({
  MonacoDiff: ({ original, modified }: { original: unknown; modified: unknown }) => (
    <div data-testid="changes">
      {String(original)} → {String(modified)}
    </div>
  ),
  MonacoEditor: ({
    value,
    onValueChange,
    readOnly,
  }: {
    value: string;
    onValueChange: (value: string) => void;
    readOnly?: boolean;
  }) =>
    readOnly ? (
      <pre aria-label="Executed workflow YAML">{value}</pre>
    ) : (
      <textarea aria-label="Workflow YAML" value={value} onChange={(event) => onValueChange(event.target.value)} />
    ),
}));

const run: WorkflowRunView = {
  id: 'run',
  stackId: 'stack',
  backupPolicyId: 'policy',
  step: 'Deploy',
  status: 'Running',
  snapshotIds: ['snapshot'],
  startedAt: '2026-12-31T12:00:00Z',
  cancelRequested: false,
  operationId: 'stack-stack-42',
  backupRunId: 'child',
};
function backupWorkflow(version = 1, name = 'Maintenance', id = 'demo'): WorkflowDefinitionView {
  return { id, version, name, stackId: 'stack', backupPolicyId: 'policy', nodes: [{ kind: 'Backup' }] };
}

// Supply the same inventory fixtures through the permission-filtered lookup contract.
function lookupFixture(kind: string, response: () => Response) {
  return http.get('*/api/v1/lookup/targets', async ({ request }) => {
    const params = new URL(request.url).searchParams;
    if (params.get('kind') !== kind) return;
    const result = response();
    if (!result.ok) return result;
    type Row = {
      id: string;
      name: string;
      capabilities: { canApply?: boolean; canExecute?: boolean };
      enabled?: boolean;
      adopted?: boolean;
      platformType?: string;
      hasApplied?: boolean;
    };
    const rows = Object.values((await result.json()) as Record<string, Row[]>)[0];
    const refs = JSON.parse(params.get('refs') ?? '[]') as string[];
    const items = rows
      .filter((r) => !refs.length || refs.includes(r.id) || refs.includes(r.name))
      .filter((r) => {
        if (kind === 'Deployment' || kind === 'Build')
          return r.capabilities.canApply && !r.adopted && r.enabled !== false;
        if (kind === 'StackAction') return r.capabilities.canExecute && r.platformType === 'Docker' && r.hasApplied;
        return r.capabilities.canExecute && r.enabled !== false;
      });
    return HttpResponse.json({ items, hasMore: false });
  });
}
function scriptCatalog(id: string, name: string) {
  return lookupFixture('Script', () =>
    HttpResponse.json({ scripts: [{ id, name, enabled: true, capabilities: { canExecute: true } }] }),
  );
}

function pendingResponse() {
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { gate, release };
}

function saveWorkflow(store: (definition: WorkflowDefinitionView) => void) {
  return http.put('*/api/v1/workflows/definitions', async ({ request }) => {
    const body = (await request.json()) as WorkflowDefinitionView;
    const saved = { ...body, version: body.version + 1 };
    store(saved);
    return HttpResponse.json(saved);
  });
}

function definitionReads(read: () => WorkflowDefinitionView | Response | undefined) {
  return [
    http.get('*/api/v1/workflows/definitions', () => {
      const row = read();
      if (row instanceof Response) return row;
      if (!row) return HttpResponse.json([]);
      const { id, name, version, tagIds = [], stackId, description, enabled, event, schedule, nodes } = row;
      return HttpResponse.json([
        { id, name, version, tagIds, stackId, description, enabled, event, schedule, stepCount: nodes.length },
      ]);
    }),
    http.get('*/api/v1/workflows/definitions/:id', ({ params }) => {
      const row = read();
      if (row instanceof Response) return row;
      return row?.id === params.id ? HttpResponse.json(row) : new HttpResponse(null, { status: 404 });
    }),
  ];
}

const groups: NonNullable<Parameters<typeof renderCitadel>[1]>['groups'] = {
  connectionFactory: () => (fake = new FakeRealtimeConnection()),
  startConnection: (connection) => connection.start(),
};

const saveButton = () => screen.getAllByRole('button', { name: /^(Create Workflow|Save Changes)$/ })[0];
let fake: FakeRealtimeConnection;
let failureStatus: string;
function show(route = '/workflows') {
  return renderCitadelRoutes(
    [
      {
        path: '/workflows/add',
        element: <ResourceFormView type="Workflow" mode="add" Components={WorkflowFormComponents} />,
      },
      {
        path: '/workflows/edit/:id',
        element: <ResourceFormView type="Workflow" mode="edit" Components={WorkflowFormComponents} />,
      },
      {
        path: '/workflows',
        element: <RegularResourceView Components={WorkflowComponents} type="Workflow" showTaskSheet={false} />,
      },
    ],
    {
      route,
      auth: { accessToken: 'header.' + btoa(JSON.stringify({ sub: 'demo' })) + '.signature' },
      groups,
    },
  );
}
async function addStep(user: ReturnType<typeof show>['user'], name: string) {
  await user.click(await screen.findByRole('button', { name: 'Add step' }));
  await user.click(within(await screen.findByRole('dialog')).getByRole('button', { name }));
}

async function moveDelayEarlier(user: ReturnType<typeof show>['user']) {
  await user.click(screen.getByRole('button', { name: 'Move Delay' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Move earlier' }));
}

async function selectBackup(user: ReturnType<typeof show>['user']) {
  await user.click(await screen.findByRole('button', { name: 'Go to step' }));
  await user.click(within(await screen.findByRole('dialog')).getByRole('button', { name: /Back up/ }));
}

async function openTechnicalDetails(user: ReturnType<typeof show>['user']) {
  await user.click(await screen.findByRole('button', { name: 'Run actions' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Technical details' }));
  expect(await screen.findByText('Run ID')).toBeVisible();
}

beforeEach(() => {
  failureStatus = 'Enabled';
  localStorage.clear();
  const capabilities = { canApply: true, canExecute: true };
  const policy = {
    capabilities,
    enabled: true,
    controlState: 'Idle',
    source: { $type: 'Stack', stackId: 'stack' },
    id: 'policy',
    rowVersion: 4,
    name: 'Nightly',
  };
  server.use(
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    ...definitionReads(() => undefined),
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    http.get('*/api/v1/operations/:id/logs', ({ params }) =>
      HttpResponse.json({ id: params.id, entries: [], hasMore: false, expired: false }),
    ),
    http.get('*/api/v1/scripts/:script/runs/:id/logs', ({ params }) =>
      HttpResponse.json({ runId: params.id, logs: 'Script output' }),
    ),
    http.get('*/api/v1/backupRuns/:id/logs', ({ params }) =>
      HttpResponse.json({ runId: params.id, logs: 'Backup output' }),
    ),
    http.get('*/api/v1/license/entitlements', () => HttpResponse.json({ capabilities: [] })),
    http.get('*/api/v1/stacks/stack/backup-source-preview', () =>
      HttpResponse.json({ volumes: [{ name: 'counter_data' }], warnings: [] }),
    ),
    lookupFixture('StackAction', () =>
      HttpResponse.json({
        stacks: [{ id: 'stack', name: 'counter', platformType: 'Docker', hasApplied: true, capabilities }],
      }),
    ),
    http.get('*/api/v1/stacks', () =>
      HttpResponse.json({
        stacks: [
          {
            id: 'stack',
            rowVersion: 7,
            name: 'counter',
            stackSource: 'WebEditor',
            platformType: 'Docker',
            hasApplied: true,
            status: 'Healthy',
            probeHealth: { status: 'Healthy', coverageComplete: true },
            controlState: 'Idle',
            capabilities,
          },
        ],
      }),
    ),
    http.get('*/api/v1/backupPolicies', () =>
      HttpResponse.json({
        policies: [
          policy,
          { ...policy, id: 'other', name: 'Other Stack', source: { $type: 'Stack', stackId: 'different' } },
        ],
      }),
    ),
    http.get('*/api/v1/alertRules', () => {
      const rule = {
        isSystem: true,
        resourceType: 'Workflow',
        type: 'WorkflowFailed',
        status: 'Enabled',
        capabilities,
        limitedTo: [],
        channelIds: ['a', 'b'],
        channels: [
          { name: 'Discord', isActive: true },
          { name: 'Email', isActive: true },
        ],
        severity: 'Critical',
      };
      return HttpResponse.json({
        alertRules: [
          { ...rule, id: 'failure', name: 'Production failed', status: failureStatus },
          { ...rule, id: 'custom', name: 'Custom failure', isSystem: false },
          { ...rule, id: 'success', name: 'All good', type: 'WorkflowSucceeded' },
          { ...rule, id: 'disabled', name: 'Disabled', status: 'Disabled' },
          { ...rule, id: 'other', name: 'Another Stack', limitedTo: [{ resourceType: 'Stack', resourceId: 'other' }] },
          { ...rule, id: 'build', name: 'Build failed', resourceType: 'Build', type: 'BuildRunFailed' },
          { ...rule, id: 'unauthorized', name: 'Read only', capabilities: { canExecute: false } },
        ],
      });
    }),
  );
});
it('filters policies and starts a manual run with a stable request ID on a retry', async () => {
  const keys: string[] = [];
  server.use(
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json(keys.length > 1 ? [run] : [])),
    http.post('*/api/v1/workflows/runs', async ({ request }) => {
      const body = (await request.json()) as { requestId: string };
      expect(body).toMatchObject({
        stackVersion: 7,
        backupPolicyVersion: 4,
        stackId: 'stack',
        backupPolicyId: 'policy',
      });
      expect(body).not.toHaveProperty('alertChannelId');
      expect(body).not.toHaveProperty('failureRuleId');
      keys.push(body.requestId);
      return keys.length === 1 ? new HttpResponse(null, { status: 503 }) : HttpResponse.json(run);
    }),
  );
  const { user } = show('/workflows?quick=stack');
  const start = await selectTargets(user);
  await user.click(start);
  await waitFor(() => expect(start).toBeEnabled());
  await user.click(screen.getByRole('button', { name: 'Refresh settings' }));
  await waitFor(() => expect(start).toBeEnabled());
  await user.click(start);
  expect(await screen.findByRole('tab', { name: 'Execution' })).toBeVisible();
  expect(keys[0]).toBeTruthy();
  expect(keys).toEqual([keys[0], keys[0]]);
});
it('reopens the exact operation, reacts to owner invalidation and requests cancellation', async () => {
  let current = run;
  server.use(
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([current])),
    http.post('*/api/v1/workflows/runs/run/cancel', () =>
      HttpResponse.json((current = { ...run, cancelRequested: true })),
    ),
  );
  const { user } = show('/workflows?run=run');
  const graph = within(await screen.findByRole('list', { name: 'Workflow steps' }));
  expect(graph.queryByRole('link')).toBeNull();
  expect(screen.queryByRole('link', { name: 'View operation' })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: /Deploy Stack/, pressed: true })).toBeVisible();
  await user.click(graph.getByRole('button', { name: /Back up/ }));
  expect(await screen.findByText('Backup output')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Copy step link' })).toBeInTheDocument();
  expect(screen.queryByRole('link', { name: 'View backup' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Cancel run' }));
  expect(await screen.findByRole('button', { name: 'Cancellation requested' })).toBeDisabled();
  current = { ...current, status: 'Cancelled' };
  act(() => fake.emit('WorkflowRunsChanged', null));
  expect(await graph.findByText('Cancelled')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Cancellation requested' })).not.toBeInTheDocument();
});
it('does not imply deployment or health passed when a failure was notified', () => {
  const failed = { ...run, status: 'Failed', failedStep: 'Backup', step: 'Backup', alertStatus: 'Created' };
  expect(nodeState('Backup', failed)).toBe('Failed');
  expect(nodeState('Deploy', failed)).toBe('Skipped');
  expect(nodeState('Health', failed)).toBe('Skipped');
});

it('only adds a workflow link to the participating Stack', async () => {
  server.use(
    http.get('*/api/v1/workflows/runs', ({ request }) =>
      HttpResponse.json(new URL(request.url).searchParams.get('activeStackId') === run.stackId ? [run] : []),
    ),
  );
  renderCitadel(
    <>
      <ActiveStackWorkflow stackId="stack" />
      <ActiveStackWorkflow stackId="unrelated" />
    </>,
    {
      route: '/stacks/edit/stack',
      groups,
    },
  );
  expect(await screen.findByRole('link', { name: 'View active workflow' })).toHaveAttribute(
    'href',
    '/workflows?run=run',
  );
  expect(screen.queryByText('Add workflow')).not.toBeInTheDocument();
});

it('keeps an uncertain Apply distinct from a confirmed failure', () => {
  const unknown = { ...run, status: 'Unconfirmed', failedStep: 'Deploy' };
  expect(nodeState('Deploy', unknown)).toBe('Unconfirmed');
  expect(nodeState('Health', unknown)).toBe('Skipped');
});

it('opens an older run by ID and keeps cancellation available if a target catalog fails', async () => {
  server.use(
    http.get('*/api/v1/workflows/runs', ({ request }) =>
      HttpResponse.json(new URL(request.url).searchParams.get('runId') === run.id ? [run] : []),
    ),
    http.get('*/api/v1/backupPolicies', () => new HttpResponse(null, { status: 503 })),
  );
  show('/workflows?run=run');
  expect(await screen.findByRole('button', { name: 'Cancel run' })).toBeEnabled();
  expect(screen.getByText('Backup policy unavailable')).toBeVisible();
  expect(screen.queryByRole('link', { name: 'View operation' })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: /Deploy Stack/, pressed: true })).toBeVisible();
});

it('shows a completed deployment when cancellation skips health verification', () => {
  const cancelled = { ...run, step: 'Health', status: 'Cancelled', cancelRequested: true, releaseId: 'release' };
  expect(nodeState('Deploy', cancelled)).toBe('Succeeded');
  expect(nodeState('Health', cancelled)).toBe('Cancelled');
});

async function selectTargets(user: ReturnType<typeof renderCitadel>['user']) {
  const start = await screen.findByRole('button', { name: 'Run workflow' });
  expect(start).toBeDisabled();
  for (const [name, value] of [
    ['Stack', 'counter'],
    ['Backup policy', 'Nightly'],
  ]) {
    await user.click(screen.getByRole('combobox', { name }));
    const choice = await screen.findByRole('option', { name: value });
    expect(screen.queryByRole('option', { name: 'Other Stack' })).not.toBeInTheDocument();
    await user.click(choice);
  }

  await waitFor(() => expect(start).toBeEnabled());
  return start;
}

it('blocks submission if the selected backup policy changes in realtime', async () => {
  const { user } = show('/workflows?quick=stack');
  const start = await selectTargets(user);
  changePolicy();
  expect(await screen.findByText(/Stack or backup policy changed/)).toBeVisible();
  expect(start).toBeDisabled();
});

function changePolicy() {
  act(() =>
    fake.emit(
      'BackupPolicyInfoUpdated',
      {
        id: 'policy',
        name: 'Nightly',
        rowVersion: 5,
        enabled: true,
        controlState: 'Idle',
        capabilities: { canExecute: true },
        source: { $type: 'Stack', stackId: 'stack' },
      },
      'update',
    ),
  );
}

it('offers only executable rules matching the outcome and Stack and submits the selected rule', async () => {
  let body: unknown;
  server.use(
    http.post('*/api/v1/workflows/runs', async ({ request }) => {
      body = await request.json();
      return HttpResponse.json(run);
    }),
  );
  const { user } = show('/workflows?quick=stack');
  const start = await selectTargets(user);
  await user.click(screen.getByRole('button', { name: /Alerts/ }));
  await user.click(await screen.findByRole('combobox', { name: 'On failure' }));
  expect(screen.getAllByRole('option').map((o) => o.textContent)).toEqual(['None', 'Production failed']);
  await user.click(screen.getByRole('option', { name: 'Production failed' }));
  expect(await screen.findByText('Critical · Discord, Email')).toBeVisible();
  await user.click(start);
  await waitFor(() => expect(body).toMatchObject({ failureRuleId: 'failure' }));
  expect(body).not.toHaveProperty('successRuleId');
});

it('retains a global rule selected before choosing a Stack', async () => {
  let submitted: unknown;
  server.use(
    http.post('*/api/v1/workflows/runs', async ({ request }) => {
      submitted = await request.json();
      return HttpResponse.json(run);
    }),
  );
  const { user } = show('/workflows?quick=stack');
  await user.click(await screen.findByRole('button', { name: /Alerts/ }));
  await user.click(await screen.findByRole('combobox', { name: 'On failure' }));
  await user.click(await screen.findByRole('option', { name: 'Production failed' }));
  await user.click(screen.getByRole('button', { name: /Alerts/ }));
  const start = await selectTargets(user);
  await user.click(start);
  await waitFor(() => expect(submitted).toMatchObject({ failureRuleId: 'failure', stackId: 'stack' }));
});

it('rechecks a selected rule when reopening Alerts after a remote edit', async () => {
  const { user } = show('/workflows?quick=stack');
  const start = await selectTargets(user);
  const toggle = screen.getByRole('button', { name: /Alerts/ });
  await user.click(toggle);
  await user.click(await screen.findByRole('combobox', { name: 'On failure' }));
  await user.click(await screen.findByRole('option', { name: 'Production failed' }));
  await user.click(toggle);
  failureStatus = 'Disabled';
  await user.click(toggle);
  expect(await screen.findByText(/Rule unavailable/)).toBeVisible();
  expect(start).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Clear selections' }));
  expect(start).toBeEnabled();
});

it.each(['rule removal', 'license downgrade'])(
  'blocks invalid selections after %s even when collapsed',
  async (cause) => {
    let advanced = true;
    server.use(
      http.get('*/api/v1/license/entitlements', () =>
        HttpResponse.json({ capabilities: [{ capability: 'AdvancedAlerting', enabled: advanced }] }),
      ),
    );
    const { user, queryClient } = show('/workflows?quick=stack');
    const start = await selectTargets(user);
    await user.click(screen.getByRole('button', { name: /Alerts/ }));
    await user.click(await screen.findByRole('combobox', { name: 'On failure' }));
    await user.click(await screen.findByRole('option', { name: 'Custom failure' }));
    await user.click(screen.getByRole('button', { name: /Alerts/ }));
    expect(start).toBeEnabled();
    if (cause === 'rule removal') {
      server.use(http.get('*/api/v1/alertRules', () => HttpResponse.json({ alertRules: [] })));
      await act(() => queryClient.invalidateQueries({ queryKey: ['listAlertRules'] }));
    } else {
      advanced = false;
      await act(() => queryClient.invalidateQueries({ queryKey: ['getLicenseEntitlements'] }));
    }
    expect(await screen.findByText('Review selections')).toBeVisible();
    expect(start).toBeDisabled();
    await user.click(screen.getByRole('button', { name: /Alerts/ }));
    expect(await screen.findByText(/Rule unavailable/)).toBeVisible();
    await user.click(screen.getByRole('combobox', { name: 'On failure' }));
    expect(screen.queryByRole('option', { name: 'Custom failure' })).not.toBeInTheDocument();
    await user.click(await screen.findByRole('option', { name: 'None' }));
    expect(start).toBeEnabled();
  },
);

it.each([
  ['Created', /event is no longer available/],
  ['SkippedOnUpgrade', /Notification skipped during upgrade/],
] as const)('explains %s without linking to a missing event', async (alertStatus, message) => {
  server.use(http.get('*/api/v1/workflows/runs', () => HttpResponse.json([{ ...run, alertStatus }])));
  const { user } = show('/workflows?run=run');
  await openTechnicalDetails(user);
  expect(await screen.findByText(message)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'View alert' })).not.toBeInTheDocument();
});

it('shows the total count when the run summary omits snapshot IDs', async () => {
  server.use(http.get('*/api/v1/workflows/runs', () => HttpResponse.json([{ ...run, snapshotCount: 70 }])));
  const { user } = show('/workflows?run=run');
  await openTechnicalDetails(user);
  expect(screen.getByText('Showing 1 of 70 snapshot IDs')).toBeVisible();
});

it('reports alert creation independently from external delivery', async () => {
  server.use(
    http.get('*/api/v1/workflows/runs', () =>
      HttpResponse.json([
        { ...run, step: 'Health', status: 'Succeeded', alertEventId: 'event', alertStatus: 'Created' },
      ]),
    ),
  );
  const { user } = show('/workflows?run=run');
  await screen.findByRole('tab', { name: 'Execution' });
  expect(screen.queryByText('View alert')).not.toBeInTheDocument();
  expect(screen.queryByText('Alert created')).not.toBeInTheDocument();
  await openTechnicalDetails(user);
  expect(screen.getByText('Alert created')).toBeVisible();
  expect(screen.queryByText('Delivered')).not.toBeInTheDocument();
});

it('saves the reordered graph and runs the exact revision with its selected targets', async () => {
  let saved: WorkflowDefinitionView | undefined;
  let submitted: unknown;
  server.use(
    ...definitionReads(() => saved),
    saveWorkflow((d) => {
      saved = d;
    }),
    http.post('*/api/v1/workflows/runs', async ({ request }) => {
      submitted = await request.json();
      return HttpResponse.json({ ...run, definition: saved, cursor: 1 });
    }),
  );
  const { user } = show();
  await user.click(await screen.findByRole('button', { name: 'Add Workflow' }));
  expect(screen.queryByText('Back up and deploy')).not.toBeInTheDocument();
  await addStep(user, 'Back up');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Safe-update');
  for (const [name, value] of [
    ['Stack', 'counter'],
    ['Backup policy', 'Nightly'],
  ]) {
    await user.click(screen.getByRole('combobox', { name }));
    await user.click(await screen.findByRole('option', { name: value }));
  }
  await addStep(user, 'Deploy Stack');
  await addStep(user, 'Check health');
  const designer = within(await screen.findByLabelText('Workflow designer'));
  expect(designer.queryByRole('link', { name: 'React Flow attribution' })).not.toBeInTheDocument();
  await addStep(user, 'Delay');
  await moveDelayEarlier(user);
  await moveDelayEarlier(user);
  await user.click(saveButton());
  await screen.findByRole('button', { name: 'Run workflow' });
  const start = () => screen.getByRole('button', { name: 'Run workflow' });
  const remove = screen.getByRole('button', { name: /Delete/ });
  expect(start().closest('header')).toContainElement(remove);
  expect(start().compareDocumentPosition(remove) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(saved).toMatchObject({
    name: 'Safe-update',
    version: 1,
    stackId: 'stack',
    backupPolicyId: 'policy',
    nodes: [{ kind: 'Backup' }, { kind: 'Delay', seconds: 30 }, { kind: 'Deploy' }, { kind: 'Health' }],
  });
  await waitFor(() => expect(start()).toBeEnabled());
  await user.click(screen.getByRole('button', { name: 'Edit name' }));
  await user.keyboard('{Enter}');
  expect(submitted).toBeUndefined();
  await user.click(start());
  await waitFor(() =>
    expect(submitted).toMatchObject({
      workflow: { id: saved?.id, version: 1 },
      stackVersion: 7,
      backupPolicyVersion: 4,
    }),
  );
});

it('renders a saved run snapshot with distinct results for repeated steps and native logs', async () => {
  server.use(
    http.get('*/api/v1/scripts/script/runs/child-script/logs', () =>
      HttpResponse.json({ runId: 'child-script', logs: 'Output from child-script' }),
    ),
    lookupFixture('Script', () => HttpResponse.json({ scripts: [] })),
    http.get('*/api/v1/workflows/runs', () =>
      HttpResponse.json([
        {
          ...run,
          status: 'Failed',
          step: 'Script',
          cursor: 2,
          nodeOperations: { 2: 'child-script' },
          steps: [
            { id: 'backup', status: 'Succeeded' },
            { id: 'wait', status: 'Succeeded' },
            { id: 'script', status: 'Failed', output: { kind: 'Script', scriptRunId: 'child-script', exitCode: 1 } },
            { id: 'delay', status: 'Skipped' },
          ],
          definition: {
            id: 'saved',
            name: 'Old workflow',
            nodes: [
              { kind: 'Backup' },
              { kind: 'Delay', seconds: 20 },
              { kind: 'Script', scriptId: 'script' },
              { kind: 'Delay', seconds: 20 },
            ],
          },
        },
      ]),
    ),
  );
  show('/workflows?run=run');
  const graph = within(await screen.findByRole('list', { name: 'Workflow steps' }));
  expect(graph.getByText('Failed')).toBeVisible();
  expect(graph.getByText('Skipped')).toBeVisible();
  expect(graph.getAllByText('Succeeded')).toHaveLength(2);
  expect(await screen.findByText('Output from child-script')).toBeVisible();
  expect(screen.getByText(/Exit code 1/)).toBeVisible();
  expect(screen.queryByRole('link', { name: 'View operation' })).not.toBeInTheDocument();
});

it('duplicates as a new definition and protects the active editor from concurrent updates', async () => {
  let original = backupWorkflow(3);
  server.use(...definitionReads(() => original));
  const { user, router } = show();
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Duplicate' }));
  expect(await screen.findByRole('textbox', { name: 'Name' })).toHaveValue('Maintenance-copy');
  await waitFor(() => expect(saveButton()).toBeEnabled());
  await act(() => router.navigate('/workflows'));
  await user.click(await screen.findByRole('link', { name: 'Maintenance' }));
  await user.click(await screen.findByRole('button', { name: 'Decrease Parallel steps' }));
  original = { ...original, version: 4, name: 'Remote edit' };
  act(() => fake.emit('WorkflowRunsChanged', null));
  expect(await screen.findByText(/workflow changed elsewhere/i)).toBeVisible();
  expect(screen.getByRole('spinbutton', { name: 'Parallel steps' })).toHaveValue(3);
  expect(saveButton()).toBeDisabled();
});

it('confirms deletion of the displayed revision', async () => {
  let deleted = false;
  server.use(
    ...definitionReads(() => (deleted ? undefined : backupWorkflow(3))),
    http.delete('*/api/v1/workflows/definitions/demo/3', () => {
      deleted = true;
      return HttpResponse.json(true);
    }),
  );
  const { user } = show();
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Delete' }));
  expect(deleted).toBe(false);
  await user.type(await screen.findByRole('textbox', { name: 'Enter Maintenance to confirm' }), 'Maintenance');
  await user.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Delete' }));
  await waitFor(() => expect(deleted).toBe(true));
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowDefinition'));
  await waitFor(() => expect(screen.queryByRole('link', { name: 'Maintenance' })).not.toBeInTheDocument());
  expect(deleted).toBe(true);
});

it('links only participating Deployments and removes membership after realtime invalidation', async () => {
  let exists = true;
  server.use(
    http.get('*/api/v1/workflows/definitions', ({ request }) => {
      const id = new URL(request.url).searchParams.get('deploymentId');
      return HttpResponse.json(
        exists && id === 'api' ? [{ id: 'demo', version: 1, name: 'Maintenance', stepCount: 2, tagIds: [] }] : [],
      );
    }),
  );
  const { user } = renderCitadel(
    <>
      <WorkflowMembership deploymentId="api" />
      <WorkflowMembership deploymentId="other" />
    </>,
    {
      route: '/deployments/edit/api',
      groups,
    },
  );
  const button = await screen.findByRole('button', { name: 'Linked workflows' });
  await user.click(button);
  expect(await screen.findByRole('link', { name: 'Maintenance' })).toHaveAttribute('href', '/workflows/edit/demo/');
  exists = false;
  act(() => fake.emit('WorkflowRunsChanged', null));
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Linked workflows' })).not.toBeInTheDocument());
});

it('limits the node pickers to enabled executable Scripts and applicable Deployments', async () => {
  server.use(
    lookupFixture('Script', () =>
      HttpResponse.json({
        scripts: [
          { id: 'check', name: 'Smoke test', enabled: true, capabilities: { canExecute: true } },
          { id: 'disabled', name: 'Disabled', enabled: false, capabilities: { canExecute: true } },
          { id: 'read', name: 'Read only', enabled: true, capabilities: { canExecute: false } },
        ],
      }),
    ),
    lookupFixture('Deployment', () =>
      HttpResponse.json({
        deployments: [
          { id: 'api', name: 'API', platformName: 'local', capabilities: { canApply: true } },
          { id: 'read', name: 'Read only', capabilities: { canApply: false } },
          { id: 'adopted', name: 'Adopted', adopted: true, capabilities: { canApply: true } },
        ],
      }),
    ),
  );
  const { user } = show('/workflows?workflow=new');
  for (const [action, picker, name] of [
    ['Run Script', 'Script', 'Smoke test'],
    ['Apply Deployment', 'Deployment', 'API · local'],
  ]) {
    await addStep(user, action);
    await user.click(await screen.findByRole('combobox', { name: picker }));
    const choice = await screen.findByRole('option', { name });
    expect(screen.queryByRole('option', { name: /Disabled|Read only|Adopted/ })).not.toBeInTheDocument();
    await user.click(choice);
  }
  expect(screen.queryByRole('button', { name: /Review step/ })).not.toBeInTheDocument();
});

it('rejects delays that consume the health window but allows them after verification', () => {
  const first = [{ kind: 'Backup' }, { kind: 'Deploy' }] as const;
  expect(
    stepIssues([...first, { kind: 'Delay', seconds: 120 }, { kind: 'Delay', seconds: 180 }, { kind: 'Health' }])[3],
  ).toMatch(/five minutes/);
  expect(
    stepIssues([...first, { kind: 'Delay', seconds: 5 }, { kind: 'Health' }, { kind: 'Delay', seconds: 700 }]).find(
      Boolean,
    ),
  ).toBeUndefined();
});

it('blocks execution of a saved workflow when a Script is no longer executable', async () => {
  server.use(
    ...definitionReads(() => ({
      ...backupWorkflow(),
      nodes: [{ kind: 'Backup' }, { kind: 'Script', scriptId: 'test' }],
    })),
    lookupFixture('Script', () =>
      HttpResponse.json({
        scripts: [{ id: 'test', name: 'Smoke test', enabled: true, capabilities: { canExecute: false } }],
      }),
    ),
  );
  show('/workflows?workflow=demo');
  expect(await screen.findByText(/Step 2 · This Script is unavailable/)).toBeVisible();
  expect(screen.getByRole('button', { name: 'Run workflow' })).toBeDisabled();
});

it('lists workflows without loading Stack names and shows one trigger per workflow', async () => {
  let stackReads = 0;
  server.use(
    http.get('*/api/v1/stacks', () => {
      stackReads++;
      return HttpResponse.json({ stacks: [{ id: 'stack', name: 'workflow-test' }] });
    }),
    http.get('*/api/v1/workflows/definitions', () =>
      HttpResponse.json([
        { id: 'safe', version: 1, name: 'Safe deployment', stackId: 'stack', stepCount: 5 },
        {
          id: 'nightly',
          version: 2,
          name: 'Nightly',
          description: 'Maintenance',
          stepCount: 2,
          enabled: false,
          schedule: { cron: '0 2 * * *', timeZone: 'UTC' },
        },
        {
          id: 'report',
          version: 1,
          name: 'Report',
          stepCount: 1,
          event: { scriptId: 'test', outcome: 'Failed' },
          lastRun: { ...run, status: 'Unconfirmed' },
        },
      ]),
    ),
  );
  show();
  const manual = within(await screen.findByRole('row', { name: /Safe deployment/ }));
  expect(manual.getByText('Manual')).toBeVisible();
  expect(manual.getByText('No runs')).toBeVisible();
  expect(manual.getByText('5')).toBeVisible();
  expect(screen.queryByText('workflow-test')).not.toBeInTheDocument();
  expect(stackReads).toBe(0);
  const scheduled = within(screen.getByRole('row', { name: /Nightly/ }));
  expect(scheduled.getByText('0 2 * * * · UTC')).toBeVisible();
  expect(scheduled.getByText('Paused')).toBeVisible();
  expect(scheduled.queryByText('Manual')).not.toBeInTheDocument();
  expect(scheduled.queryByText('Maintenance')).not.toBeInTheDocument();
  const event = within(screen.getByRole('row', { name: /Report/ }));
  expect(event.getByText('On Script failure')).toBeVisible();
  const status = event.getByRole('img', { name: 'Last run: Unconfirmed' });
  expect(status.querySelector('svg')).toHaveClass('text-status-warning');
  expect(status.closest('a')).toHaveAttribute('href', '/workflows?run=run');
});

it('shows blocked automatic starts separately from runs and clears the notice on a live catalog change', async () => {
  const rejection = { rejectedAt: '2027-01-01T04:30:00.000Z', reason: 'The workflow or a target was already busy.' };
  let blocked = true;
  server.use(
    http.get('*/api/v1/workflows/definitions', () =>
      HttpResponse.json([
        {
          id: 'nightly',
          name: 'Nightly',
          version: 1,
          stepCount: 1,
          schedule: { cron: '30 4 * * *', timeZone: 'UTC' },
          lastTriggerRejection: blocked ? rejection : null,
        },
      ]),
    ),
  );
  const { user } = show();
  const button = await screen.findByRole('button', { name: 'Automatic start blocked' });
  expect(screen.getByText('No runs')).toBeVisible();
  await user.click(button);
  const details = await screen.findByRole('dialog', { name: 'Automatic start blocked' });
  expect(within(details).getByText(rejection.reason)).toBeVisible();
  expect(details.querySelector('time')).toHaveAttribute('datetime', rejection.rejectedAt);
  expect(within(details).getByRole('link', { name: 'Review workflow' })).toHaveAttribute(
    'href',
    '/workflows/edit/nightly/#config',
  );
  await user.keyboard('{Escape}');
  blocked = false;
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowDefinition'));
  await waitFor(() =>
    expect(screen.queryByRole('button', { name: 'Automatic start blocked' })).not.toBeInTheDocument(),
  );
  expect(screen.getByText('No runs')).toBeVisible();
});

it('keeps the last authorized run outside the recent window and follows a newer live result', async () => {
  const definition = { id: 'quiet', name: 'Quiet workflow', version: 2, nodes: [{ kind: 'Backup' as const }] };
  let catalogReads = 0;
  server.use(
    http.get('*/api/v1/workflows/definitions', () => {
      catalogReads++;
      return HttpResponse.json([
        {
          id: 'quiet',
          name: 'Quiet workflow',
          stepCount: 1,
          version: 2,
          tagIds: [],
          lastRun: { id: 'old', status: 'Failed', startedAt: '2026-12-01T10:00:00Z' },
        },
      ]);
    }),
  );
  show();
  const row = within(await screen.findByRole('row', { name: /Quiet workflow/ }));
  expect(row.getByRole('link', { name: /Failed/ })).toHaveAttribute('href', '/workflows?run=old');
  const before = catalogReads;
  act(() => fake.emit('WorkflowRunUpdated', { ...run, definition, status: 'Succeeded' }));
  expect(await row.findByRole('link', { name: /Succeeded/ })).toHaveAttribute('href', '/workflows?run=run');
  act(() => fake.emit('WorkflowRunUpdated', { ...run, definition }));
  expect(row.getByRole('link', { name: /Succeeded/ })).toBeVisible();
  expect(catalogReads).toBe(before);
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowRun'));
  await waitFor(() => expect(catalogReads).toBeGreaterThan(before));
  const refreshed = within(await screen.findByRole('row', { name: /Quiet workflow/ }));
  expect(refreshed.getByRole('link', { name: /Failed/ })).toHaveAttribute('href', '/workflows?run=old');
  expect(refreshed.queryByRole('link', { name: /Succeeded/ })).not.toBeInTheDocument();
});

it('reconciles definition changes without downloading the recent runs list', async () => {
  let runs = 0,
    definitions = 0;
  server.use(
    http.get('*/api/v1/workflows/runs', () => {
      runs++;
      return HttpResponse.json([]);
    }),
    ...definitionReads(() => {
      definitions++;
      return undefined;
    }),
  );
  show();
  await screen.findByRole('button', { name: 'Add Workflow' });
  await waitFor(() => expect(definitions).toBeGreaterThan(0));
  expect(screen.queryByText('Your recent runs')).not.toBeInTheDocument();
  expect(screen.queryByText(/Back up and deploy/)).not.toBeInTheDocument();
  const baseline = definitions;
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowRun'));
  expect(definitions).toBe(baseline);
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowDefinition'));
  await waitFor(() => expect(definitions).toBeGreaterThan(baseline));
  const after = definitions;
  act(() => fake.emit('WorkflowRunsChanged', null));
  await waitFor(() => expect(definitions).toBeGreaterThan(after));
  expect(runs).toBe(0);
});

it('uses a searchable picker and keeps the same draft and undo stack when expanded', async () => {
  const { user } = show('/workflows/add');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Editor-test');
  expect(screen.queryByRole('complementary', { name: 'Step settings' })).not.toBeInTheDocument();
  await user.click(await screen.findByRole('button', { name: 'Add step' }));
  await user.type(await screen.findByRole('textbox', { name: 'Search steps' }), 'delay');
  expect(screen.queryByRole('button', { name: 'Run Script' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Delay' }));
  const delay = await screen.findByRole('spinbutton', { name: 'Delay in seconds' });
  await user.clear(delay);
  await user.type(delay, '45');
  await user.click(screen.getByRole('button', { name: 'Expand editor' }));
  const full = within(await screen.findByRole('dialog', { name: 'Editor-test' }));
  expect(full.getByRole('spinbutton', { name: 'Delay in seconds' })).toHaveValue(45);
  expect(full.getByRole('button', { name: 'Create Workflow' })).toBeDisabled();
  fireEvent.keyDown(full.getByRole('button', { name: 'Add step' }), { ctrlKey: true, key: 'z' });
  expect(full.getByRole('spinbutton', { name: 'Delay in seconds' })).toHaveValue(4);
  fireEvent.keyDown(full.getByRole('button', { name: 'Add step' }), { ctrlKey: true, shiftKey: true, key: 'z' });
  expect(full.getByRole('spinbutton', { name: 'Delay in seconds' })).toHaveValue(45);
  await user.click(full.getByRole('button', { name: 'Undo' }));
  expect(full.getByRole('spinbutton', { name: 'Delay in seconds' })).toHaveValue(4);
  await user.click(full.getByRole('button', { name: 'Collapse editor' }));
  await user.click(await screen.findByRole('button', { name: 'Redo' }));
  expect(screen.getByRole('spinbutton', { name: 'Delay in seconds' })).toHaveValue(45);
  await user.click(screen.getByRole('button', { name: 'Close step settings' }));
  expect(screen.queryByRole('complementary', { name: 'Step settings' })).not.toBeInTheDocument();
});

it('restores the form and unsaved graph after reload and clears them on discard', async () => {
  const { user, router } = show('/workflows/add');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Nightly-backup');
  await addStep(user, 'Delay');
  expect(saveButton()).toBeDisabled();
  await act(() => router.navigate('/workflows'));
  await act(() => router.navigate('/workflows/add'));
  expect(await screen.findByText(/Restored your settings/)).toBeVisible();
  expect(screen.getByRole('textbox', { name: 'Name' })).toHaveValue('Nightly-backup');
  expect(screen.getByText('1 / 32 steps')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Discard draft' }));
  expect(screen.getByRole('textbox', { name: 'Name' })).toHaveValue('');
  expect(screen.getByText('0 / 32 steps')).toBeVisible();
});

it('authors an independent Script workflow, repairs a detached path and starts the saved version without Stack access', async () => {
  let saved: WorkflowDefinitionView | undefined;
  let submitted: unknown;
  const stackReads: string[] = [];
  const scriptRun = () => ({
    ...run,
    step: 'Script',
    definition: saved,
    stackId: null,
    backupPolicyId: null,
    cursor: 0,
  });
  server.use(
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json(submitted ? [scriptRun()] : [])),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/stacks', () => {
      stackReads.push('stacks');
      return HttpResponse.json({ stacks: [] });
    }),
    http.get('*/api/v1/backupPolicies', () => {
      stackReads.push('policies');
      return HttpResponse.json({ policies: [] });
    }),
    scriptCatalog('script', 'Smoke test'),
    ...definitionReads(() => saved),
    saveWorkflow((d) => {
      saved = d;
    }),
    http.post('*/api/v1/workflows/runs', async ({ request }) => {
      submitted = await request.json();
      return HttpResponse.json(scriptRun());
    }),
  );
  const { user } = show();
  await user.click(await screen.findByRole('button', { name: 'Add Workflow' }));
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Audit');
  expect(screen.queryByRole('combobox', { name: 'Stack' })).not.toBeInTheDocument();
  await addStep(user, 'Run Script');
  await user.click(await screen.findByRole('combobox', { name: 'Script' }));
  await user.click(await screen.findByRole('option', { name: 'Smoke test' }));
  const save = saveButton();
  expect(save).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Disconnect from previous step' }));
  expect(save).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Undo' }));
  expect(save).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Redo' }));
  expect(save).toBeDisabled();
  await user.click(screen.getByRole('combobox', { name: 'Connect after' }));
  await user.click(await screen.findByRole('option', { name: 'Manual start' }));
  await user.click(screen.getByRole('button', { name: 'Expand editor' }));
  await user.click(
    within(await screen.findByRole('dialog', { name: 'Audit' })).getByRole('button', { name: 'Create Workflow' }),
  );
  await screen.findByRole('button', { name: 'Run workflow' });
  const start = () => screen.getByRole('button', { name: 'Run workflow' });
  expect(saved?.nodes).toEqual([{ kind: 'Script', scriptId: 'script' }]);
  expect(saved?.positions).toHaveLength(2);
  expect(saved?.stackId).toBeUndefined();
  expect(saved?.backupPolicyId).toBeUndefined();
  await waitFor(() => expect(start()).toBeEnabled());
  await user.click(start());
  await waitFor(() => expect(submitted).toMatchObject({ workflow: { id: saved?.id, version: 1 } }));
  expect(submitted).not.toHaveProperty('stackId');
  expect(submitted).not.toHaveProperty('backupPolicyId');
  expect(submitted).not.toHaveProperty('stackVersion');
  expect(submitted).not.toHaveProperty('backupPolicyVersion');
  expect(await screen.findByRole('tab', { name: 'Execution' })).toBeVisible();
  expect(stackReads).toEqual([]);
});

it('requires explicit review when a saved link opens a newer revision', async () => {
  server.use(...definitionReads(() => backupWorkflow(3, 'Updated settings', 'demo')));
  const { user } = show('/workflows?workflow=demo&revision=2');
  expect(await screen.findByText(/workflow changed elsewhere/i)).toBeVisible();
  expect(screen.getByRole('button', { name: 'Run workflow' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Open latest version' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Run workflow' })).toBeEnabled());
});

it('blocks a new Stack run while an earlier revision of the same workflow is running elsewhere', async () => {
  const workflow = backupWorkflow(2);
  server.use(
    ...definitionReads(() => workflow),
    http.get('*/api/v1/workflows/runs', () =>
      HttpResponse.json([{ ...run, stackId: 'other', definition: { ...workflow, version: 1, stackId: 'other' } }]),
    ),
  );
  show('/workflows?workflow=demo');
  expect(await screen.findByText('This workflow is already running.')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Run workflow' })).toBeDisabled();
});

it('starts a replacement backup empty and restores its original targets on undo', async () => {
  server.use(...definitionReads(() => backupWorkflow()));
  const { user } = show('/workflows?workflow=demo');
  await waitFor(() => expect(screen.getByRole('button', { name: 'Run workflow' })).toBeEnabled());
  await selectBackup(user);
  await user.click(screen.getByRole('button', { name: 'Remove Back up' }));
  await addStep(user, 'Back up');
  expect(await screen.findByRole('combobox', { name: 'Stack' })).toHaveTextContent('Choose a Stack');
  expect(screen.getByRole('combobox', { name: 'Backup policy' })).toBeDisabled();
  expect(saveButton()).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Undo' }));
  await user.click(screen.getByRole('button', { name: 'Undo' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Run workflow' })).toBeEnabled());
});

it('keeps an untouched workflow quiet and validates the name before allowing creation', async () => {
  show('/workflows/add');
  const name = await screen.findByRole('textbox', { name: 'Name' });
  await screen.findByText('0 / 32 steps');
  expect(screen.queryByText(/Add a Stack action/)).not.toBeInTheDocument();
  expect(screen.queryByText(/Review errors/)).not.toBeInTheDocument();
  expect(saveButton()).toBeDisabled();
  fireEvent.change(name, { target: { value: 'image verification' } });
  expect(await screen.findByText(/Replace spaces in the workflow name/)).toBeVisible();
  expect(saveButton()).toBeDisabled();
  fireEvent.change(name, { target: { value: 'image-verification' } });
  expect(screen.queryByText(/Replace spaces in the workflow name/)).not.toBeInTheDocument();
  expect(saveButton()).toBeDisabled();
  expect(screen.queryByText(/Add a Stack action/)).not.toBeInTheDocument();
  expect(screen.queryByText(/Review errors/)).not.toBeInTheDocument();
});

it('explains unconfigured Scripts and binds a saved input from the connected producer after a realtime update', async () => {
  const producer = {
    id: 'producer',
    name: 'Generate',
    enabled: true,
    capabilities: { canExecute: true },
    contract: { inputs: {}, outputs: { image: 'string', ready: 'boolean' } },
  };
  const consumer = {
    id: 'consumer',
    name: 'Verify',
    enabled: true,
    capabilities: { canExecute: true, canWrite: true },
  };
  server.use(lookupFixture('Script', () => HttpResponse.json({ scripts: [producer, consumer] })));
  const { user } = show('/workflows/add');
  fireEvent.change(await screen.findByRole('textbox', { name: 'Name' }), { target: { value: 'image-verification' } });
  for (const name of ['Generate', 'Verify']) {
    await addStep(user, 'Run Script');
    await user.click(await screen.findByRole('combobox', { name: 'Script' }));
    await user.click(await screen.findByRole('option', { name }));
  }
  expect(screen.getByText(/no configured inputs/)).toBeVisible();
  expect(screen.getByRole('link', { name: 'Configure Script inputs' })).toHaveAttribute(
    'href',
    '/scripts/edit/consumer/?section=script#config',
  );
  Object.assign(consumer, {
    contract: { inputs: { image: 'string' }, outputs: { verified: 'boolean' }, defaults: [] },
  });
  act(() =>
    fake.emit(
      'ScriptSummaryUpdated',
      { ...consumer, contract: { inputs: { image: 'string' }, outputs: { verified: 'boolean' }, defaults: [] } },
      'update',
    ),
  );
  const source = await screen.findByRole('combobox', { name: 'Source for image' });
  expect(source).toHaveTextContent('Step 1 · Run Script · image');
  expect(screen.getByText('Auto-linked')).toBeVisible();
  expect(saveButton()).toBeEnabled();
  await user.click(source);
  const choice = await screen.findByRole('option', { name: 'Step 1 · Run Script · image' });
  expect(screen.queryByRole('option', { name: 'Step 1 · Run Script · ready' })).toBeNull();
  await user.click(choice);
  expect(screen.queryByText('Auto-linked')).toBeNull();
  expect(saveButton()).toBeEnabled();
});

it('automatically links typed Script results and saves only the references and manual overrides', async () => {
  let saved: WorkflowDefinitionView | undefined;
  const types = { image: 'string', ready: 'boolean', version: 'number', tags: 'string[]', timestamp: 'string' };
  const shared = { enabled: true, capabilities: { canExecute: true } };
  server.use(
    ...definitionReads(() => saved),
    lookupFixture('Script', () =>
      HttpResponse.json({
        scripts: [
          { ...shared, id: 'producer', name: 'Generate', contract: { inputs: {}, outputs: types } },
          { ...shared, id: 'consumer', name: 'Verify', contract: { inputs: types, outputs: {}, defaults: ['image'] } },
        ],
      }),
    ),
    saveWorkflow((d) => {
      saved = d;
    }),
  );
  const { user } = show('/workflows/add');
  fireEvent.change(await screen.findByRole('textbox', { name: 'Name' }), { target: { value: 'image-verification' } });
  for (const name of ['Generate', 'Verify']) {
    await addStep(user, 'Run Script');
    await user.click(await screen.findByRole('combobox', { name: 'Script' }));
    await user.click(await screen.findByRole('option', { name }));
  }
  expect(screen.getAllByText('Auto-linked')).toHaveLength(5);
  expect(saveButton()).toBeEnabled();
  await user.click(screen.getByRole('combobox', { name: 'Source for image' }));
  await user.click(await screen.findByRole('option', { name: 'Use Script default' }));
  await user.click(screen.getByRole('combobox', { name: 'Source for ready' }));
  await user.click(await screen.findByRole('option', { name: 'False' }));
  expect(screen.getAllByText('Auto-linked')).toHaveLength(3);
  await user.click(screen.getByRole('radio', { name: 'YAML' }));
  const yaml = await screen.findByRole('textbox', { name: 'Workflow YAML' });
  expect((yaml as HTMLTextAreaElement).value).toContain('steps.script-1.outputs.version');
  await user.click(screen.getByRole('radio', { name: 'Visual' }));
  await user.click(saveButton());
  await screen.findByRole('button', { name: 'Run workflow' });
  expect(saved?.graph?.[1].inputs).toEqual({
    ready: false,
    version: '${{ steps.script-1.outputs.version }}',
    tags: '${{ steps.script-1.outputs.tags }}',
    timestamp: '${{ steps.script-1.outputs.timestamp }}',
  });
  expect(JSON.stringify(saved)).not.toContain('inputMatching');
});

it('asks which matching output to use, even when the input also has a default', async () => {
  const producer = { inputs: {}, outputs: { image: 'string' } };
  const consumer = { inputs: { image: 'string' }, outputs: {}, defaults: ['image'] };
  const names = ['First', 'Second', 'Verify'];
  server.use(
    lookupFixture('Script', () =>
      HttpResponse.json({
        scripts: names.map((name, i) => ({
          id: name,
          name,
          enabled: true,
          capabilities: { canExecute: true },
          contract: i < 2 ? producer : consumer,
        })),
      }),
    ),
  );
  const { user } = show('/workflows/add');
  fireEvent.change(await screen.findByRole('textbox', { name: 'Name' }), { target: { value: 'choose-image' } });
  for (const name of names) {
    await addStep(user, 'Run Script');
    await user.click(await screen.findByRole('combobox', { name: 'Script' }));
    await user.click(await screen.findByRole('option', { name }));
  }
  expect(saveButton()).toBeDisabled();
  const picker = screen.getByRole('combobox', { name: 'Source for image' });
  expect(picker).toHaveTextContent('Choose a source');
  await user.click(picker);
  await user.click(await screen.findByRole('option', { name: 'Step 2 · Run Script · image' }));
  expect(saveButton()).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Undo' }));
  expect(saveButton()).toBeDisabled();
  await user.click(screen.getByRole('combobox', { name: 'Source for image' }));
  await user.click(await screen.findByRole('option', { name: 'Use Script default' }));
  expect(saveButton()).toBeEnabled();
});

it('binds a Script input to an earlier output and keeps it through duplication and undo', async () => {
  let saved: WorkflowDefinitionView | undefined;
  server.use(
    ...definitionReads(() => saved),
    lookupFixture('Script', () =>
      HttpResponse.json({
        scripts: [
          {
            id: 'test',
            name: 'Verify',
            enabled: true,
            capabilities: { canExecute: true },
            contract: {
              inputs: { seconds: 'number', dryRun: 'boolean', target: 'string' },
              outputs: {},
              defaults: ['dryRun'],
            },
          },
        ],
      }),
    ),
    saveWorkflow((d) => {
      saved = d;
    }),
  );
  const { user } = show('/workflows?workflow=new');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Test-inputs');
  await addStep(user, 'Delay');
  await addStep(user, 'Run Script');
  await user.click(await screen.findByRole('combobox', { name: 'Script' }));
  await user.click(await screen.findByRole('option', { name: 'Verify' }));
  expect(saveButton()).toBeDisabled();
  await user.click(screen.getByRole('combobox', { name: 'Source for seconds' }));
  await user.click(await screen.findByRole('option', { name: 'Step 1 · Delay · seconds' }));
  await user.type(screen.getByRole('textbox', { name: 'target' }), 'worker');
  expect(saveButton()).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Disconnect from previous step' }));
  expect(saveButton()).toBeDisabled();
  expect(screen.getByRole('combobox', { name: 'Source for seconds' })).toHaveTextContent('Unavailable');
  await user.click(screen.getByRole('button', { name: 'Undo' }));
  expect(saveButton()).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Duplicate Run Script' }));
  await user.click(screen.getByRole('button', { name: 'Undo' }));
  await user.click(screen.getByRole('button', { name: 'Redo' }));
  await user.click(saveButton());
  await screen.findByRole('button', { name: 'Run workflow' });
  const inputs = { seconds: '${{ steps.delay-1.outputs.seconds }}', target: 'worker' };
  expect(saved?.graph?.map((link) => link.inputs)).toEqual([undefined, inputs, inputs]);
});

it('shows public Script outputs in the selected step without reading Script settings', async () => {
  server.use(
    scriptCatalog('test', 'Collect'),
    http.get('*/api/v1/workflows/runs', () =>
      HttpResponse.json([
        {
          ...run,
          status: 'Succeeded',
          step: 'Script',
          stackId: null,
          backupPolicyId: null,
          nodeOperations: { 0: 'child' },
          cursor: 0,
          definition: { id: 'saved', name: 'Publish', nodes: [{ kind: 'Script', scriptId: 'test' }] },
          steps: [
            {
              id: 'one',
              status: 'Succeeded',
              output: { kind: 'Script', scriptRunId: 'child', exitCode: 0, outputs: { tag: 'v1', updated: true } },
            },
          ],
        },
      ]),
    ),
  );
  const { user } = show('/workflows?run=run');
  await user.click(await screen.findByText('Outputs (2)'));
  expect(await screen.findByText('Script output')).toBeVisible();
  expect(screen.getByText('tag')).toBeVisible();
  expect(screen.getByText('"v1"')).toBeVisible();
  expect(screen.getByText('true')).toBeVisible();
});

it('allows the same Script before and after a delay and saves each occurrence', async () => {
  let saved: WorkflowDefinitionView | undefined;
  server.use(
    ...definitionReads(() => saved),
    scriptCatalog('check', 'Smoke test'),
    saveWorkflow((d) => {
      saved = d;
    }),
  );
  const { user } = show('/workflows?workflow=new');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Repeated-checks');
  await addStep(user, 'Run Script');
  await user.click(await screen.findByRole('combobox', { name: 'Script' }));
  await user.click(await screen.findByRole('option', { name: 'Smoke test' }));
  await user.click(screen.getByRole('button', { name: 'Duplicate Run Script' }));
  await addStep(user, 'Delay');
  await moveDelayEarlier(user);
  const save = saveButton();
  expect(save).toBeEnabled();
  await user.click(save);
  await screen.findByRole('button', { name: 'Run workflow' });
  expect(saved?.nodes).toEqual([
    { kind: 'Script', scriptId: 'check' },
    { kind: 'Delay', seconds: 30 },
    { kind: 'Script', scriptId: 'check' },
  ]);
});

it('explains a disabled Save on hover and jumps to a duplicate Deployment for repair', async () => {
  server.use(
    lookupFixture('Deployment', () =>
      HttpResponse.json({
        deployments: ['API', 'Worker'].map((name) => ({ id: name, name, capabilities: { canApply: true } })),
      }),
    ),
  );
  const { user } = show('/workflows?workflow=new');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Apply-services');
  for (let i = 0; i < 2; i++) {
    await addStep(user, 'Apply Deployment');
    await user.click(await screen.findByRole('combobox', { name: 'Deployment' }));
    await user.click(await screen.findByRole('option', { name: 'API' }));
  }
  expect(saveButton()).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Disconnect from previous step' }));
  await user.click(screen.getByRole('combobox', { name: 'Connect after' }));
  await user.click(await screen.findByRole('option', { name: 'Manual start' }));
  await addStep(user, 'Delay');
  const save = saveButton();
  expect(save).toBeDisabled();
  expect(save).toHaveAttribute('aria-description', expect.stringMatching(/Step 2 · Step 1 already applies/));
  await user.hover(save.parentElement!);
  expect(await screen.findByRole('tooltip')).toHaveTextContent(/Step 1 already applies this Deployment/);
  await user.unhover(save.parentElement!);
  await user.click(screen.getByRole('button', { name: 'Review step 2' }));
  expect(screen.getByRole('complementary', { name: 'Step settings' })).toHaveFocus();
  expect(await screen.findByRole('alert')).toHaveTextContent('Step 1 already applies this Deployment');
  await user.click(screen.getByRole('combobox', { name: 'Deployment' }));
  await user.click(await screen.findByRole('option', { name: 'Worker' }));
  expect(saveButton()).toBeEnabled();
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
});

it('uses the resource table and keeps automation and parallelism on the same draft across tabs', async () => {
  let saved: WorkflowDefinitionView | undefined;
  const workflow: WorkflowDefinitionView = backupWorkflow(1, 'Nightly backup', 'nightly');
  server.use(
    ...definitionReads(() => saved ?? workflow),
    http.patch('*/api/v1/workflows/definitions/nightly', async ({ request }) => {
      const patch = (await request.json()) as PatchWorkflowMetadataInput;
      expect(patch).toEqual({ version: 1, description: 'Before deployment' });
      saved = { ...workflow, description: patch.description, version: 2 };
      return HttpResponse.json(saved);
    }),
    http.put('*/api/v1/workflows/definitions', async ({ request }) => {
      const body = (await request.json()) as WorkflowDefinitionView;
      expect(body.version).toBe(2);
      saved = { ...body, version: 3 };
      return HttpResponse.json(saved);
    }),
  );
  const { user } = show();
  await user.click(await within(await screen.findByRole('table')).findByRole('link', { name: workflow.name }));
  await user.click(await screen.findByRole('tab', { name: 'Config' }));
  await user.click(screen.getByRole('button', { name: 'Edit description' }));
  await user.type(await screen.findByRole('textbox', { name: 'Description' }), 'Before deployment');
  await user.click(screen.getByTitle('Save'));
  await waitFor(() => expect(saved?.description).toBe('Before deployment'));
  await user.click(screen.getByRole('button', { name: 'Decrease Parallel steps' }));
  const event = screen.getByRole('radio', { name: /Script event/ });
  expect(event).toBeDisabled();
  expect(event).toHaveTextContent('Team');
  await user.click(screen.getByRole('radio', { name: 'Schedule' }));
  expect(saveButton()).toBeDisabled();
  await user.type(screen.getByRole('textbox', { name: 'Cron' }), '0 2 * * *');
  await user.click(screen.getByRole('tab', { name: 'Runs' }));
  expect(await screen.findByText('No recent runs.')).toBeVisible();
  expect(screen.queryByRole('tab', { name: 'Designer' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('tab', { name: 'Config' }));
  await selectBackup(user);
  expect(await screen.findByRole('combobox', { name: 'Stack' })).toHaveTextContent('counter');
  await user.click(saveButton());
  await waitFor(() =>
    expect(saved).toMatchObject({
      name: workflow.name,
      version: 3,
      parallelism: 3,
      description: 'Before deployment',
      enabled: true,
      schedule: { cron: '0 2 * * *', timeZone: 'UTC' },
      graph: [{ needs: [], condition: 'Success' }],
      nodes: workflow.nodes,
    }),
  );
  expect(saved?.event).toBeUndefined();
});

it('keeps duplicated schedules paused until enabled and allows Community to edit active schedules', async () => {
  const definition = {
    ...backupWorkflow(2, 'Scheduled', 'nightly'),
    schedule: { cron: '0 2 * * *', timeZone: 'UTC' },
    enabled: true,
  };
  server.use(...definitionReads(() => definition));
  const { user, router } = show('/workflows?copy=nightly#config');
  const enabled = await screen.findByRole('switch', { name: 'Enable automatic runs' });
  expect(enabled).not.toBeChecked();
  expect(enabled).toBeEnabled();
  await user.click(enabled);
  expect(enabled).toBeChecked();
  await waitFor(() => expect(saveButton()).toBeEnabled());
  await act(() => router.navigate('/workflows'));
  await user.click(await screen.findByRole('link', { name: 'Scheduled' }));
  await user.click(await screen.findByRole('tab', { name: 'Config' }));
  await user.click(screen.getByRole('button', { name: 'Decrease Parallel steps' }));
  expect(saveButton()).toBeEnabled();
  await user.click(screen.getByRole('switch', { name: 'Enable automatic runs' }));
  expect(saveButton()).toBeEnabled();
});

it('follows only the selected parallel step, clears ephemeral output and switches to saved logs at completion', async () => {
  let done = false;
  let scriptLogRequests = 0;
  server.use(
    scriptCatalog('script', 'Deploy test'),
    http.get('*/api/v1/scripts/script/runs/script-run/logs', () => {
      scriptLogRequests++;
      return HttpResponse.json({ runId: 'script-run', logs: 'Final saved output' });
    }),
    http.get('*/api/v1/workflows/runs', () =>
      HttpResponse.json([
        {
          ...run,
          status: done ? 'Succeeded' : 'Running',
          step: 'Backup',
          definition: {
            id: 'demo',
            name: 'Parallel',
            version: 1,
            nodes: [{ kind: 'Backup' }, { kind: 'Script', scriptId: 'script' }],
            graph: [
              { id: 'a', needs: [], condition: 'Success' },
              { id: 'b', needs: [], condition: 'Success' },
            ],
          },
          trigger: 'Schedule',
          nodeOperations: { 1: 'script-run' },
          steps: [
            { id: 'a', status: done ? 'Succeeded' : 'Running' },
            { id: 'b', status: done ? 'Succeeded' : 'Running' },
          ],
        },
      ]),
    ),
  );
  const { user } = show('/workflows?run=run');
  const list = within(await screen.findByRole('list', { name: 'Workflow steps' }));
  expect(list.getAllByText('Running')).toHaveLength(2);
  await waitFor(() => expect(fake.listenerCount('RunOutputUpdated')).toBe(1));
  const emit = (kind: string, id: string, logs: string, after: number | null = null) =>
    act(() =>
      fake.emit('RunOutputUpdated', {
        kind,
        id,
        logs,
        stream: 'preview',
        after,
        sequence: (after ?? 0) + new TextEncoder().encode(logs).length,
      }),
    );
  emit('Backup', 'child', 'Backup in ');
  emit('Backup', 'child', 'progress', 10);
  expect(await screen.findByText('Backup in progress')).toBeVisible();
  await user.click(list.getByRole('button', { name: /Run Script/ }));
  await waitFor(() => expect(screen.queryByText('Backup in progress')).not.toBeInTheDocument());
  emit('Script', 'script-run', 'Script ');
  emit('Script', 'script-run', 'in progress', 7);
  expect(await screen.findByText('Script in progress')).toBeVisible();
  emit('Backup', 'script-run', 'Wrong kind');
  emit('Script', 'wrong', 'Wrong run');
  expect(screen.queryByText(/Wrong/)).not.toBeInTheDocument();
  expect(scriptLogRequests).toBe(0);
  const joins = () =>
    fake.invoke.mock.calls.filter(
      ([method, name]) => method === 'JoinGroup' && name === 'script-output:script:script-run',
    ).length;
  const before = joins();
  emit('Script', 'script-run', 'after missing frame', 50);
  await waitFor(() => expect(joins()).toBe(before + 1));
  expect(screen.queryByText('after missing frame')).not.toBeInTheDocument();
  emit('Script', 'script-run', 'Script in progress');
  expect(await screen.findByText('Script in progress')).toBeVisible();
  expect(scriptLogRequests).toBe(0);
  act(() => fake.reconnecting());
  await waitFor(() => expect(screen.queryByText('Script in progress')).not.toBeInTheDocument());
  act(() => fake.reconnected());
  await waitFor(() => expect(fake.listenerCount('RunOutputUpdated')).toBe(1));
  expect(screen.queryByText('Script in progress')).not.toBeInTheDocument();
  emit('Script', 'script-run', 'Restored script output');
  expect(await screen.findByText('Restored script output')).toBeVisible();
  done = true;
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowRun'));
  expect(await screen.findByText('Final saved output')).toBeVisible();
  expect(fake.listenerCount('RunOutputUpdated')).toBe(0);
  expect(scriptLogRequests).toBe(1);
});

it('streams receipt logs inline for the selected deployment', async () => {
  server.use(http.get('*/api/v1/workflows/runs', () => HttpResponse.json([run])));
  show('/workflows?run=run');
  await waitFor(() => expect(fake.listenerCount('OperationLogsUpdated')).toBe(1));
  act(() =>
    fake.emit('OperationLogsUpdated', {
      id: run.operationId,
      entries: [
        {
          sequence: 1,
          kind: 'log',
          message: 'Starting stack service',
          createdAt: run.startedAt,
        },
      ],
      hasMore: false,
      expired: false,
    }),
  );
  expect(await screen.findByText('Starting stack service')).toBeVisible();
});

it('loads only the catalogs referenced by the YAML draft, including flow-style steps', async () => {
  const reads: string[] = [];
  server.use(
    ...definitionReads(() => backupWorkflow()),
    lookupFixture('Deployment', () => {
      reads.push('deployments');
      return HttpResponse.json({ deployments: [{ id: 'api', name: 'API', capabilities: { canApply: true } }] });
    }),
    lookupFixture('Script', () => {
      reads.push('scripts');
      return HttpResponse.json({ scripts: [] });
    }),
  );
  const { user } = show('/workflows/edit/demo/');
  await user.click(await screen.findByRole('radio', { name: 'YAML' }));
  const source = await screen.findByRole('textbox', { name: 'Workflow YAML' });
  fireEvent.change(source, { target: { value: 'name: Test\n# deployment: ignored\nsteps: [{delay: 5}]' } });
  expect(reads).toEqual([]);
  fireEvent.change(source, { target: { value: 'name: Test\nsteps: [{deployment: API}]' } });
  await waitFor(() => expect(screen.getByRole('button', { name: 'Apply YAML' })).toBeEnabled());
  expect(reads).toEqual(['deployments']);
  await user.click(screen.getByRole('button', { name: 'Apply YAML' }));
  expect(await screen.findByText('API')).toBeVisible();
  expect(reads).toEqual(['deployments']);
});

it('restores invalid YAML, previews the actual text against the saved workflow and clears it on Reset', async () => {
  server.use(...definitionReads(() => backupWorkflow(1, 'Nightly backup', 'demo')));
  const { user, router } = show('/workflows/edit/demo/');
  await user.click(await screen.findByRole('radio', { name: 'YAML' }));
  const content = 'name: Editing\nste:\n  - backup: true\n# keep me';
  const editor = () => screen.findByRole('textbox', { name: 'Workflow YAML' });
  fireEvent.change(await editor(), { target: { value: content } });
  await act(() => router.navigate('/workflows'));
  await act(() => router.navigate('/workflows/edit/demo/'));
  expect(await screen.findByText(/Restored your settings/)).toBeVisible();
  expect(await editor()).toHaveValue(content);
  expect(screen.getAllByRole('button', { name: 'Review errors' })[0]).toBeVisible();
  await user.click(screen.getAllByRole('button', { name: 'Preview Changes' })[0]);
  const diff = await screen.findByTestId('changes');
  expect(diff).toHaveTextContent('name: Nightly backup');
  expect(diff).toHaveTextContent('start: [ 0, 0 ]');
  expect(diff).toHaveTextContent('name: Editing ste: - backup: true # keep me');
  await user.keyboard('{Escape}');
  await user.click(screen.getAllByRole('button', { name: 'Reset' })[0]);
  expect(screen.queryByText(/Restored your settings/)).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Review errors' })).not.toBeInTheDocument();
  expect(saveButton()).toBeDisabled();
  await act(() => router.navigate('/workflows'));
  await act(() => router.navigate('/workflows/edit/demo/'));
  await user.click(await screen.findByRole('radio', { name: 'YAML' }));
  expect(((await editor()) as HTMLTextAreaElement).value).toContain('name: Nightly backup');
  expect(screen.queryByText(/Restored your settings/)).not.toBeInTheDocument();
});

it('uses the standard draft exclusions and Preview masking for YAML containing credentials', async () => {
  server.use(...definitionReads(() => backupWorkflow()));
  const { user, router } = show('/workflows/edit/demo/');
  await user.click(await screen.findByRole('radio', { name: 'YAML' }));
  const source = await screen.findByRole('textbox', { name: 'Workflow YAML' });
  fireEvent.change(source, { target: { value: 'name: Private\npassword: test-only-value\n' } });
  expect(JSON.stringify(localStorage)).not.toContain('test-only-value');
  await user.click(screen.getAllByRole('button', { name: 'Preview Changes' })[0]);
  const diff = await screen.findByTestId('changes');
  expect(diff).toHaveTextContent('******');
  expect(diff).not.toHaveTextContent('test-only-value');
  await user.keyboard('{Escape}');
  await act(() => router.navigate('/workflows'));
  await act(() => router.navigate('/workflows/edit/demo/'));
  expect(await screen.findByRole('radio', { name: 'Visual' })).toBeChecked();
  expect(screen.queryByText(/Restored your settings/)).not.toBeInTheDocument();
});

it('restores a valid YAML draft on Add and transfers it to Visual without discarding changes', async () => {
  server.use(scriptCatalog('script', 'Smoke test'));
  const { user, router } = show('/workflows/add');
  await user.click(await screen.findByRole('radio', { name: 'YAML' }));
  const content = 'name: Script-checks\nsteps:\n  - script: Smoke test\n';
  fireEvent.change(await screen.findByRole('textbox', { name: 'Workflow YAML' }), { target: { value: content } });
  await act(() => router.navigate('/workflows'));
  await act(() => router.navigate('/workflows/add'));
  expect(await screen.findByRole('textbox', { name: 'Workflow YAML' })).toHaveValue(content);
  const visual = screen.getByRole('radio', { name: 'Visual' });
  await waitFor(() => expect(visual).toBeEnabled());
  expect(screen.queryByRole('button', { name: 'Review errors' })).not.toBeInTheDocument();
  await user.click(visual);
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  expect(screen.getByRole('textbox', { name: 'Name' })).toHaveValue('Script-checks');
  expect(screen.getByText('1 / 32 steps')).toBeVisible();
  expect(saveButton()).toBeEnabled();
  await act(() => router.navigate('/workflows'));
  await act(() => router.navigate('/workflows/add'));
  expect(await screen.findByText(/Restored your settings/)).toBeVisible();
  expect(screen.getByRole('textbox', { name: 'Name' })).toHaveValue('Script-checks');
  expect(screen.getByRole('radio', { name: 'Visual' })).toBeChecked();
});

it('keeps unapplied YAML out of saves and applies the edited graph, metadata and Script event in one revision', async () => {
  let saved: WorkflowDefinitionView | undefined;
  const workflow = backupWorkflow(1, 'Nightly backup', 'nightly');
  server.use(
    http.get('*/api/v1/license/entitlements', () =>
      HttpResponse.json({ capabilities: [{ capability: 'AutomatedOperations', enabled: true }] }),
    ),
    scriptCatalog('script', 'Smoke test'),
    lookupFixture('Deployment', () => HttpResponse.json({ deployments: [] })),
    ...definitionReads(() => saved ?? workflow),
    saveWorkflow((d) => {
      saved = d;
    }),
  );
  const { user } = show('/workflows?workflow=nightly#designer');
  await user.click(await screen.findByRole('radio', { name: 'YAML' }));
  const source = await screen.findByRole('textbox', { name: 'Workflow YAML' });
  fireEvent.change(source, { target: { value: 'name: Incomplete' } });
  expect(screen.getByRole('button', { name: 'Apply YAML' })).toBeDisabled();
  expect(screen.queryByText(/Apply YAML changes or discard/)).not.toBeInTheDocument();
  expect(screen.getAllByRole('button', { name: 'Review errors' })[0]).toBeVisible();
  expect(screen.queryByText(/Include 1–32 steps/)).not.toBeInTheDocument();
  expect(saveButton()).toBeDisabled();
  expect(saveButton()).toHaveAttribute('aria-description', 'Fix the YAML errors before saving.');
  expect(screen.getByRole('tab', { name: 'History' })).toBeDisabled();
  expect(screen.getByRole('radio', { name: 'Visual' })).toBeDisabled();
  await user.click(screen.getAllByRole('button', { name: 'Review errors' })[0]);
  expect(source).toHaveFocus();
  expect(source).toHaveValue('name: Incomplete');
  let refresh!: () => void;
  const waiting = new Promise<void>((resolve) => {
    refresh = resolve;
  });
  let refreshing = false;
  server.use(
    http.get('*/api/v1/workflows/runs', async () => {
      refreshing = true;
      await waiting;
      return HttpResponse.json([]);
    }),
  );
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowRun'));
  await waitFor(() => expect(refreshing).toBe(true));
  expect(screen.getByRole('textbox', { name: 'Workflow YAML' })).toHaveValue('name: Incomplete');
  refresh();
  fireEvent.change(source, {
    target: {
      value:
        'name: On-failure\ndescription: Check again\nevent: {script: Smoke test, outcome: Failed}\nsteps:\n  - script: Smoke test\n',
    },
  });
  await waitFor(() => expect(screen.getByRole('button', { name: 'Apply YAML' })).toBeEnabled());
  expect(saveButton()).toBeDisabled();
  expect(screen.queryByText(/Review errors/)).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Apply YAML' }));
  expect(screen.getByRole('textbox', { name: 'Name' })).toHaveValue('On-failure');
  expect(saved).toBeUndefined();
  await user.click(screen.getByRole('tab', { name: 'Config' }));
  expect(await screen.findByRole('combobox', { name: 'Source Script' })).toHaveTextContent('Smoke test');
  expect(screen.getByRole('radio', { name: 'Failed' })).toBeChecked();
  await user.click(saveButton());
  await waitFor(() =>
    expect(saved).toMatchObject({
      id: 'nightly',
      name: 'On-failure',
      description: 'Check again',
      event: { scriptId: 'script', outcome: 'Failed' },
      nodes: [{ kind: 'Script', scriptId: 'script' }],
    }),
  );
  expect(saved?.stackId).toBeUndefined();
});

it('checks cron ranges, list members and positive steps before saving', () => {
  expect(checkCron('0/15 8-10 * * 1,2')).toBeNull();
  expect(checkCron('0,60 * * * *')).toMatch(/minute/);
  expect(checkCron('0 2 * 4-2 *')).toMatch(/month/);
  expect(checkCron('*/0 * * * *')).toMatch(/positive steps/);
  expect(checkCron('* * *')).toMatch(/five-field/);
});

it('accepts a terminal cancellation response without waiting for another socket notification', async () => {
  server.use(
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([run])),
    http.post('*/api/v1/workflows/runs/run/cancel', () =>
      HttpResponse.json({ ...run, status: 'Cancelled', cancelRequested: true }),
    ),
  );
  const { user } = show('/workflows?run=run');
  await user.click(await screen.findByRole('button', { name: 'Cancel run' }));
  expect(await within(screen.getByRole('list', { name: 'Workflow steps' })).findByText('Cancelled')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Cancellation requested' })).not.toBeInTheDocument();
});

it('stops showing the editor when an authorized definition becomes inaccessible', async () => {
  let revoked = false;
  server.use(
    ...definitionReads(() =>
      revoked ? new HttpResponse(null, { status: 403 }) : backupWorkflow(1, 'Private workflow', 'demo'),
    ),
  );
  show('/workflows?workflow=demo');
  expect(await screen.findByRole('heading', { name: 'Private workflow' })).toBeVisible();
  revoked = true;
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowDefinition'));
  await waitFor(() => expect(screen.queryByRole('heading', { name: 'Private workflow' })).not.toBeInTheDocument());
  expect(screen.getByText(/do not have permission/)).toBeVisible();
});

it('stops live output when access is revoked and never falls back to the full history', async () => {
  let revoked = false;
  const lookups: (string | null)[] = [];
  server.use(
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/workflows/runs', ({ request }) => {
      lookups.push(new URL(request.url).searchParams.get('runId'));
      return revoked ? new HttpResponse(null, { status: 403 }) : HttpResponse.json([run]);
    }),
  );
  show('/workflows?run=run');
  await waitFor(() => expect(fake.listenerCount('OperationLogsUpdated')).toBe(1));
  revoked = true;
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowRun'));
  await waitFor(() => expect(fake.listenerCount('OperationLogsUpdated')).toBe(0));
  expect(screen.queryByRole('tab', { name: 'Execution' })).not.toBeInTheDocument();
  expect(lookups).toEqual(['run', 'run']);
});

it('clears inline output when expiry is reported while loading older logs', async () => {
  server.use(
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([run])),
    http.get('*/api/v1/operations/:id/logs', ({ request }) => {
      const expired = new URL(request.url).searchParams.has('before');
      return HttpResponse.json({
        id: run.operationId,
        entries: expired ? [] : [{ sequence: 2, kind: 'log', message: 'Old output', createdAt: run.startedAt }],
        hasMore: !expired,
        expired,
      });
    }),
  );
  const { user } = show('/workflows?run=run');
  expect(await screen.findByText('Old output')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Load earlier' }));
  expect(await screen.findByText('Logs expired after 30 days.')).toBeVisible();
  expect(screen.queryByText('Old output')).not.toBeInTheDocument();
});

it('requires explicit review of a changed backup policy when applying unrelated YAML edits', async () => {
  server.use(
    lookupFixture('Script', () => HttpResponse.json({ scripts: [] })),
    lookupFixture('Deployment', () => HttpResponse.json({ deployments: [] })),
    ...definitionReads(() => backupWorkflow(1, 'Nightly backup', 'demo')),
  );
  const { user } = show('/workflows?workflow=demo#designer');
  await user.click(await screen.findByRole('radio', { name: 'YAML' }));
  const source = (await screen.findByRole('textbox', { name: 'Workflow YAML' })) as HTMLTextAreaElement;
  fireEvent.change(source, { target: { value: source.value.replace('Nightly backup', 'Renamed-backup') } });
  changePolicy();
  await waitFor(() => expect(screen.getByRole('button', { name: 'Apply YAML' })).toBeEnabled());
  await user.click(screen.getByRole('button', { name: 'Apply YAML' }));
  expect(await screen.findByText(/Stack or backup policy changed/)).toBeVisible();
  expect(saveButton()).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Refresh settings' }));
  await waitFor(() => expect(saveButton()).toBeEnabled());
});

it('keeps the selected run open if an earlier manual start finishes in the background', async () => {
  const { gate, release } = pendingResponse();
  const earlier = { ...run, id: 'previous', status: 'Succeeded', step: 'Health' };
  let started = false;
  server.use(
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json(started ? [run, earlier] : [earlier])),
    http.post('*/api/v1/workflows/runs', async () => {
      await gate;
      started = true;
      return HttpResponse.json(run);
    }),
  );
  const { user, router, queryClient } = show('/workflows?quick=stack');
  await user.click(await selectTargets(user));
  expect(await screen.findByRole('button', { name: 'Starting…' })).toBeDisabled();
  await act(() => router.navigate('/workflows?run=previous'));
  expect(await screen.findByRole('tab', { name: 'Execution' })).toBeVisible();
  release();
  await waitFor(() =>
    expect(
      queryClient.getQueryData<{ data: WorkflowRunView[] }>(['listWorkflowRuns', { query: { summary: true } }])?.data[0]
        ?.id,
    ).toBe('run'),
  );
  expect(router.state.location.search).toBe('?run=previous');
  expect(screen.queryByRole('button', { name: 'Cancel run' })).not.toBeInTheDocument();
});

it('merges a committed run into a pending exact read without downloading the recent runs list', async () => {
  const { gate, release } = pendingResponse();
  let reads = 0;
  server.use(
    http.get('*/api/v1/workflows/runs', async ({ request }) => {
      reads++;
      expect(new URL(request.url).searchParams.get('runId')).toBe('run');
      await gate;
      return HttpResponse.json([run]);
    }),
  );
  const { user } = show('/workflows?run=run');
  await waitFor(() => {
    expect(reads).toBe(1);
    expect(fake.listenerCount('WorkflowRunUpdated')).toBe(1);
  });
  const finished = { ...run, status: 'Cancelled', cancelRequested: true, finishedAt: '2026-12-31T12:05:00Z' };
  act(() => fake.emit('WorkflowRunUpdated', finished));
  release();
  expect(await screen.findByRole('tab', { name: 'Execution' })).toBeVisible();
  expect(screen.queryByText('Your recent runs')).not.toBeInTheDocument();
  expect(within(screen.getByRole('list', { name: 'Workflow steps' })).getByText('Cancelled')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Cancel run' })).not.toBeInTheDocument();
  act(() => fake.emit('WorkflowRunUpdated', run));
  expect(screen.queryByRole('button', { name: 'Cancel run' })).not.toBeInTheDocument();
  await openTechnicalDetails(user);
  act(() => fake.emit('WorkflowRunUpdated', { ...finished, alertStatus: 'Created', alertEventId: 'event' }));
  expect(await screen.findByText('Alert created')).toBeVisible();
  expect(reads).toBe(1);
});

it('patches an older selected run while preserving recent history ordering and size', async () => {
  let reads = 0;
  const recent = Array.from({ length: 100 }, (_, index) => ({
    ...run,
    id: 'recent-' + index,
    status: 'Succeeded',
    startedAt: '2026-12-31T12:05:00Z',
  }));
  server.use(
    http.get('*/api/v1/workflows/runs', ({ request }) => {
      reads++;
      return HttpResponse.json(new URL(request.url).searchParams.has('runId') ? [run] : recent);
    }),
  );
  const { queryClient } = show('/workflows?run=run');
  queryClient.setQueryData(['listWorkflowRuns', {}], { data: recent });
  await screen.findByRole('button', { name: 'Cancel run' });
  act(() => fake.emit('WorkflowRunUpdated', { ...run, status: 'Cancelled', cancelRequested: true }));
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Cancel run' })).not.toBeInTheDocument());
  expect(within(screen.getByRole('list', { name: 'Workflow steps' })).getByText('Cancelled')).toBeVisible();
  const cached = () => queryClient.getQueryData<{ data: WorkflowRunView[] }>(['listWorkflowRuns', {}])!.data;
  expect(cached()).toHaveLength(100);
  expect(cached().some((r) => r.id === run.id)).toBe(false);
  act(() => fake.emit('WorkflowRunUpdated', { ...run, id: 'new', trigger: 'Schedule' }));
  expect(cached()).toHaveLength(100);
  expect(cached()[0].id).toBe('new');
  expect(reads).toBe(1);
});

it('updates only the matching active Stack and removes the link on settlement without reloading', async () => {
  let reads = 0;
  server.use(
    http.get('*/api/v1/workflows/runs', () => {
      reads++;
      return HttpResponse.json([]);
    }),
  );
  renderCitadel(
    <>
      <ActiveStackWorkflow stackId="stack" />
      <ActiveStackWorkflow stackId="unrelated" />
    </>,
    {
      route: '/stacks/edit/stack',
      auth: { accessToken: 'header.' + btoa(JSON.stringify({ sub: 'demo' })) + '.signature' },
      groups,
    },
  );
  await waitFor(() => expect(reads).toBe(2));
  act(() => fake.emit('WorkflowRunUpdated', run));
  expect(await screen.findByRole('link', { name: 'View active workflow' })).toHaveAttribute(
    'href',
    '/workflows?run=run',
  );
  act(() => fake.emit('WorkflowRunUpdated', { ...run, id: 'older', startedAt: '2026-12-30T12:00:00Z' }));
  expect(screen.getByRole('link', { name: 'View active workflow' })).toHaveAttribute('href', '/workflows?run=run');
  act(() => fake.emit('WorkflowRunUpdated', { ...run, id: 'earlier', status: 'Succeeded' }));
  expect(screen.getByRole('link', { name: 'View active workflow' })).toBeVisible();
  act(() => fake.emit('WorkflowRunUpdated', { ...run, status: 'Succeeded' }));
  await waitFor(() => expect(screen.queryByRole('link', { name: 'View active workflow' })).not.toBeInTheDocument());
  act(() => fake.emit('WorkflowRunUpdated', run));
  act(() => fake.emit('WorkflowRunUpdated', { ...run, id: 'later', startedAt: '2026-12-31T12:05:00Z' }));
  expect(await screen.findByRole('link', { name: 'View active workflow' })).toHaveAttribute(
    'href',
    '/workflows?run=later',
  );
  act(() =>
    fake.emit('WorkflowRunUpdated', { ...run, id: 'later', startedAt: '2026-12-31T12:05:00Z', status: 'Succeeded' }),
  );
  await waitFor(() => expect(screen.queryByRole('link', { name: 'View active workflow' })).not.toBeInTheDocument());
  await act(async () => {
    fake.emit('WorkflowRunUpdated', { ...run, id: 'later', startedAt: '2026-12-31T12:05:00Z' });
    // The first event for a short run may already be its final result.
    const short = { ...run, id: 'short', startedAt: '2026-12-31T12:06:00Z' };
    fake.emit('WorkflowRunUpdated', { ...short, status: 'Succeeded' });
    fake.emit('WorkflowRunUpdated', short);
  });
  expect(screen.queryByRole('link', { name: 'View active workflow' })).not.toBeInTheDocument();
  expect(reads).toBe(2);
});

it('ignores a running snapshot that would regress a parallel step after a newer HTTP read', async () => {
  const existing = {
    ...run,
    cursor: 0,
    steps: [
      { id: 'one', status: 'Succeeded' },
      { id: 'two', status: 'Running' },
    ],
  };
  server.use(http.get('*/api/v1/workflows/runs', () => HttpResponse.json([existing])));
  const { queryClient } = show('/workflows?quick=stack');
  await screen.findByRole('button', { name: 'Run workflow' });
  const cached = () =>
    queryClient.getQueryData<{ data: WorkflowRunView[] }>(['listWorkflowRuns', { query: { summary: true } }])!.data[0];
  act(() =>
    fake.emit('WorkflowRunUpdated', {
      ...existing,
      cursor: 1,
      steps: [
        { id: 'one', status: 'Running' },
        { id: 'two', status: 'Running' },
      ],
    }),
  );
  expect(cached().steps?.[0].status).toBe('Succeeded');
  act(() => fake.emit('WorkflowRunUpdated', { ...existing, cursor: 1, nodeOperations: { 1: 'new-child' } }));
  expect(cached().nodeOperations?.['1']).toBe('new-child');
  act(() => fake.emit('WorkflowRunUpdated', existing));
  expect(cached().nodeOperations?.['1']).toBe('new-child');
});

it('loads the selected workflow runs across revisions and merges only matching live updates', async () => {
  const definition: WorkflowDefinitionView = {
    id: 'nightly',
    version: 3,
    name: 'Nightly',
    nodes: [{ kind: 'Script', scriptId: 'test' }],
  };
  const earlier = {
    ...run,
    id: 'previous',
    status: 'Succeeded',
    trigger: 'Event',
    definition: { ...definition, version: 1 },
    steps: [{ id: 'a', status: 'Succeeded' }],
  };
  let reads = 0;
  server.use(
    ...definitionReads(() => definition),
    scriptCatalog('test', 'Test'),
    http.get('*/api/v1/workflows/runs', ({ request }) => {
      expect(new URL(request.url).searchParams.get('summary')).toBe('true');
      if (new URL(request.url).searchParams.get('definitionId') !== 'nightly') return HttpResponse.json([]);
      reads++;
      return HttpResponse.json([earlier]);
    }),
  );
  const { queryClient } = show('/workflows/edit/nightly/#runs');
  const previous = await screen.findByRole('link', { name: /View succeeded run/ });
  expect(previous).toHaveAttribute('href', '/workflows?run=previous');
  const previousRow = within(previous.closest('tr')!);
  expect(previousRow.getByText('Script event')).toBeVisible();
  expect(previousRow.getByText('1/1 succeeded')).toBeVisible();
  expect(previousRow.getByText('—')).toBeVisible();
  expect(screen.queryByText(/Revision \d/)).not.toBeInTheDocument();
  const active = {
    ...run,
    definition,
    steps: [
      {
        id: 'a',
        status: 'Running',
        output: { kind: 'Script', scriptRunId: 'child', outputs: { tag: 'large output' } },
      },
    ],
  };
  act(() => fake.emit('WorkflowRunUpdated', active));
  const current = await screen.findByRole('link', { name: /View running run/ });
  expect(current).toHaveTextContent('Step 1 · Run Script');
  for (const query of [{ summary: true }, { definitionId: 'nightly', summary: true }]) {
    const page = queryClient.getQueryData<{ data: WorkflowRunView[] }>(['listWorkflowRuns', { query }]);
    expect(page?.data[0].id).toBe('run');
    expect(page?.data[0].steps?.[0].output).toBeUndefined();
  }
  expect(current).toHaveAttribute('href', '/workflows?run=run');
  act(() => fake.emit('WorkflowRunUpdated', { ...active, cancelRequested: true }));
  expect(await screen.findByRole('link', { name: /View cancelling run/ })).toBeVisible();
  act(() => fake.emit('WorkflowRunUpdated', { ...active, cancelRequested: true, status: 'Cancelled' }));
  expect(await screen.findByRole('link', { name: /View cancelled run/ })).toBeVisible();
  const activeRuns = () =>
    queryClient.getQueryData<{ data: WorkflowRunView[] }>(['listWorkflowRuns', { query: { summary: true } }])?.data;
  expect(activeRuns()).toEqual([]);
  act(() => {
    fake.emit('WorkflowRunUpdated', active);
    fake.emit('WorkflowRunUpdated', { ...active, cancelRequested: true, status: 'Succeeded' });
  });
  expect(activeRuns()).toEqual([]);
  expect(screen.getByRole('link', { name: /View cancelled run/ })).toBeVisible();
  act(() =>
    fake.emit('WorkflowRunUpdated', { ...run, id: 'other', definition: { ...definition, id: 'other', version: 6 } }),
  );
  expect(screen.getAllByRole('link', { name: /View .* run,/ })).toHaveLength(2);
  expect(reads).toBe(1);
});

it('prioritizes an unconfirmed parallel step and keeps both results available', async () => {
  const settled: WorkflowRunView = {
    ...run,
    stackId: null,
    backupPolicyId: null,
    status: 'Unconfirmed',
    cursor: 1,
    step: 'Deployment',
    failedStep: 'Deployment',
    reason: 'Deployment outcome unknown.',
    finishedAt: '2026-12-31T12:00:20Z',
    definition: {
      id: 'release',
      name: 'Release',
      version: 1,
      nodes: [
        { kind: 'Script', scriptId: 'test' },
        { kind: 'Deployment', deploymentId: 'web' },
      ],
    },
    steps: [
      { id: 'test', status: 'Failed', reason: 'Script exited with errors.' },
      { id: 'apply', status: 'Unconfirmed' },
    ],
  };
  server.use(http.get('*/api/v1/workflows/runs', () => HttpResponse.json([settled])));
  const { user } = show('/workflows?run=run');
  const list = within(await screen.findByRole('list', { name: 'Workflow steps' }));
  const apply = list.getByRole('button', { name: /Apply Deployment/ });
  expect(apply).toHaveAttribute('aria-pressed', 'true');
  expect(screen.getByText('Deployment outcome unknown.')).toBeVisible();
  await user.click(list.getByRole('button', { name: /Run Script/ }));
  expect(screen.getByText('Script exited with errors.')).toBeVisible();
  await user.click(screen.getByRole('button', { name: '2. Apply Deployment' }));
  expect(apply).toHaveAttribute('aria-pressed', 'true');
});

it('shows parallel progress and the failed step from the run snapshot', async () => {
  const definition: WorkflowDefinitionView = {
    id: 'nightly',
    version: 2,
    name: 'Nightly',
    nodes: [{ kind: 'Delay', seconds: 10 }],
  };
  const active = {
    ...run,
    trigger: 'Schedule',
    definition: {
      ...definition,
      version: 1,
      nodes: [{ kind: 'Backup' }, { kind: 'Deploy' }, { kind: 'Health' }, { kind: 'Delay', seconds: 10 }],
    },
    steps: [
      { id: 'a', status: 'Succeeded' },
      { id: 'b', status: 'Succeeded' },
      { id: 'c', status: 'Running' },
      { id: 'd', status: 'Running' },
    ],
  };
  server.use(
    ...definitionReads(() => definition),
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([active])),
  );
  show('/workflows/edit/nightly/#runs');
  const link = await screen.findByRole('link', { name: /View running run/ });
  expect(link).toHaveTextContent('2 steps running');
  expect(within(link.closest('tr')!).getByText('Schedule')).toBeVisible();
  act(() =>
    fake.emit('WorkflowRunUpdated', {
      ...active,
      status: 'Failed',
      finishedAt: '2026-12-31T12:00:20Z',
      steps: [...active.steps.slice(0, 2), { id: 'c', status: 'Failed' }, { id: 'd', status: 'Skipped' }],
    }),
  );
  const failed = await screen.findByRole('link', { name: /View failed run/ });
  expect(failed).toHaveTextContent('Step 3 · Check health');
  const row = within(failed.closest('tr')!);
  expect(row.getByText('2/4 succeeded')).toBeVisible();
  expect(row.getByText(/1 skipped/)).toBeVisible();
  expect(row.getByText('20s')).toBeVisible();
});

it('saves header edits and tags against the displayed revision and scopes History to that workflow', async () => {
  let definition: WorkflowDefinitionView = {
    id: 'release',
    version: 3,
    tagIds: ['outside-catalog'],
    name: 'Release',
    nodes: [{ kind: 'Script', scriptId: 'test' }],
  };
  const writes: PatchWorkflowMetadataInput[] = [];
  let listReads = 0;
  let scope: URLSearchParams | undefined;
  server.use(
    http.get('*/api/v1/tags', () =>
      HttpResponse.json({ tags: [{ id: 'prod', name: 'Production', color: '#113355', normalizedName: 'production' }] }),
    ),
    scriptCatalog('test', 'Test'),
    http.get('*/api/v1/workflows/definitions', () => {
      listReads++;
      return HttpResponse.json([]);
    }),
    http.get('*/api/v1/workflows/definitions/release', () => HttpResponse.json(definition)),
    http.patch('*/api/v1/workflows/definitions/release', async ({ request }) => {
      const body = (await request.json()) as PatchWorkflowMetadataInput;
      writes.push(body);
      definition = {
        ...definition,
        ...body,
        name: body.name ?? definition.name,
        tagIds: body.tagIds ?? definition.tagIds,
        version: body.version + 1,
      };
      return HttpResponse.json(definition);
    }),
    http.get('*/api/v1/activities', ({ request }) => {
      scope = new URL(request.url).searchParams;
      return HttpResponse.json({ pagedResult: { items: [], totalCount: 0, page: 1, pageSize: 25 } });
    }),
  );
  const { user, router } = show('/workflows/edit/release/?revision=3#config');
  await user.click(await screen.findByRole('button', { name: 'Release' }));
  const name = screen.getByPlaceholderText('Name');
  await user.clear(name);
  await user.type(name, 'Weekly-release{Enter}');
  await screen.findByRole('button', { name: 'Weekly-release' });
  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  await user.click(await screen.findByRole('option', { name: 'Production' }));
  await user.keyboard('{Escape}');
  await waitFor(() => expect(writes).toHaveLength(2));
  expect(router.state.location.search).toBe('');
  expect(router.state.location.hash).toBe('#config');
  expect(listReads).toBe(0);
  expect(writes).toEqual([
    { name: 'Weekly-release', version: 3 },
    { version: 4, tagIds: ['outside-catalog', 'prod'] },
  ]);
  await user.click(screen.getByRole('tab', { name: 'History' }));
  await waitFor(() => expect(scope?.get('ResourceId')).toBe('release'));
  expect(scope?.get('ResourceType')).toBe('Workflow');
  expect(scope?.get('EventType')).toBeNull();
});

it('does not navigate away from the list when a pending header edit settles', async () => {
  const definition: WorkflowDefinitionView = {
    id: 'release',
    version: 3,
    name: 'Release',
    nodes: [{ kind: 'Script', scriptId: 'test' }],
  };
  const { gate, release } = pendingResponse();
  let started = false;
  server.use(
    ...definitionReads(() => definition),
    scriptCatalog('test', 'Test'),
    http.patch('*/api/v1/workflows/definitions/release', async () => {
      started = true;
      await gate;
      return HttpResponse.json({ ...definition, name: 'Updated', version: 4 });
    }),
  );
  const { user, router, queryClient } = show('/workflows/edit/release/?revision=3#config');
  await user.click(await screen.findByRole('button', { name: 'Release' }));
  const name = screen.getByPlaceholderText('Name');
  await user.clear(name);
  await user.type(name, 'Updated{Enter}');
  await waitFor(() => expect(started).toBe(true));
  await act(() => router.navigate('/workflows?keep=1'));
  await screen.findByRole('button', { name: 'Add Workflow' });
  release();
  await waitFor(() => expect(queryClient.isMutating()).toBe(0));
  expect(router.state.location).toMatchObject({ pathname: '/workflows', search: '?keep=1', hash: '' });
});

it('requires every selected tag in the workflow resource list', async () => {
  const definition = { id: 'a', version: 1, name: 'Both tags', tagIds: ['prod', 'ops'], stepCount: 1 };
  server.use(
    http.get('*/api/v1/tags/_filter', () => HttpResponse.json({ Production: 'production', Ops: 'ops' })),
    http.get('*/api/v1/tags', () =>
      HttpResponse.json({
        tags: [
          { id: 'prod', name: 'Production', normalizedName: 'production', color: '#113355' },
          { id: 'ops', name: 'Ops', normalizedName: 'ops', color: '#113355' },
        ],
      }),
    ),
    http.get('*/api/v1/workflows/definitions', ({ request }) => {
      const tags = new URL(request.url).searchParams
        .getAll('tags')
        .map((tag) => tag.toLowerCase())
        .sort();
      return HttpResponse.json(
        tags.join(',') === 'ops,production'
          ? [definition]
          : [definition, { ...definition, id: 'b', name: 'One tag', tagIds: ['ops'] }],
      );
    }),
  );
  show('/workflows?tags=Production&tags=Ops');
  expect(await screen.findByRole('link', { name: 'Both tags' })).toBeVisible();
  expect(screen.queryByRole('link', { name: 'One tag' })).toBeNull();
  expect(screen.getByRole('checkbox', { name: 'Select Workflow' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'Open menu' })).toBeVisible();
});

it('opens a selected step, shows its saved YAML and confirms the current saved workflow before running again', async () => {
  const latest = backupWorkflow(4, 'Updated workflow');
  const old = {
    ...run,
    status: 'Succeeded',
    finishedAt: run.startedAt,
    definition: backupWorkflow(2),
    steps: [{ id: 'backup', status: 'Succeeded' }],
  };
  const submit = vi.fn();
  server.use(
    ...definitionReads(() => latest),
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([old])),
    http.post('*/api/v1/workflows/runs', async ({ request }) => {
      submit(await request.json());
      return HttpResponse.json({ ...run, definition: latest });
    }),
  );
  const { user } = show('/workflows?run=run&step=1');
  expect(await screen.findByText('Backup output')).toBeVisible();
  await user.click(screen.getByRole('tab', { name: 'Graph' }));
  const graph = within(await screen.findByLabelText('Workflow run graph'));
  expect(graph.queryByRole('link', { name: 'React Flow attribution' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('tab', { name: 'YAML' }));
  expect(await screen.findByLabelText('Executed workflow YAML')).toHaveTextContent('name: Maintenance');
  await user.click(screen.getByRole('tab', { name: 'Execution' }));
  expect(screen.getByRole('heading', { name: 'Maintenance' })).toBeVisible();
  expect(screen.queryByRole('link', { name: /Open workflow/ })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Copy run link' })).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Run actions' }));
  const workflow = await screen.findByRole('menuitem', { name: 'Open workflow in new tab' });
  expect(workflow).toHaveAttribute('href', '/workflows/edit/demo/#runs');
  expect(workflow).toHaveAttribute('target', '_blank');
  await user.click(screen.getByRole('menuitem', { name: 'Technical details' }));
  expect(await screen.findByRole('link', { name: 'View backup' })).toHaveAttribute('target', '_blank');
  expect(screen.getByRole('link', { name: 'View backup' })).toHaveAttribute(
    'href',
    '/backup-policies/edit/policy/?runId=child#runs',
  );
  await user.click(await screen.findByRole('button', { name: 'Run again' }));
  expect(await screen.findByText('The workflow has changed since this run.')).toBeVisible();
  expect(submit).not.toHaveBeenCalled();
  const confirm = screen.getByRole('button', { name: 'Run workflow' });
  await waitFor(() => expect(confirm).toBeEnabled());
  await user.click(confirm);
  await waitFor(() =>
    expect(submit).toHaveBeenCalledWith(
      expect.objectContaining({ workflow: { id: 'demo', version: 4 }, stackVersion: 7, backupPolicyVersion: 4 }),
    ),
  );
});

it('downloads a finished run in step order and rejects output for a different child', async () => {
  const save = vi.spyOn(files, 'downloadText').mockImplementation(() => {});
  const old = {
    ...run,
    status: 'Succeeded',
    finishedAt: run.startedAt,
    definition: {
      ...backupWorkflow(),
      nodes: [{ kind: 'Backup' }, { kind: 'Script', scriptId: 'test' }, { kind: 'Deploy' }],
    },
    nodeOperations: { 1: 'script-run' },
    steps: ['backup', 'script', 'deploy'].map((id) => ({ id, status: 'Succeeded' })),
  };
  let wrongChild = false;
  const read = vi.fn();
  server.use(
    scriptCatalog('test', 'Test'),
    ...definitionReads(() => old.definition as WorkflowDefinitionView),
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([old])),
    http.get('*/api/v1/scripts/test/runs/script-run/logs', () => {
      read();
      return HttpResponse.json({ runId: wrongChild ? 'other' : 'script-run', logs: 'Script output' });
    }),
    http.get('*/api/v1/operations/stack-stack-42/logs', () =>
      HttpResponse.json({ id: 'stack-stack-42', entries: [], expired: true, hasMore: false }),
    ),
  );
  try {
    const { user } = show('/workflows?run=run&step=1');
    await screen.findByText('Backup output');
    expect(read).not.toHaveBeenCalled();
    const download = async () => {
      await user.click(screen.getByRole('button', { name: 'Run actions' }));
      await user.click(await screen.findByRole('menuitem', { name: 'Download all logs' }));
    };
    await download();
    await waitFor(() =>
      expect(save).toHaveBeenCalledWith(
        'workflow-run.log',
        expect.stringMatching(/Backup output[\s\S]*Script output[\s\S]*Saved logs expired/),
      ),
    );
    wrongChild = true;
    await download();
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    await user.click(screen.getByRole('button', { name: 'Run actions' }));
    await screen.findByRole('menuitem', { name: 'Download all logs' });
    expect(save).toHaveBeenCalledTimes(1);
  } finally {
    save.mockRestore();
  }
});

it('opens a successful run in a top sheet and fetches only selected output', async () => {
  const reads = vi.fn();
  const finishedAt = '2026-12-31T12:00:20Z';
  const mid = '2026-12-31T12:00:10Z';
  server.use(
    http.get('*/api/v1/workflows/runs', () =>
      HttpResponse.json([
        {
          ...run,
          status: 'Succeeded',
          step: 'Health',
          finishedAt,
          healthyAt: finishedAt,
          releaseId: 'release',
          steps: [
            { id: 'backup', status: 'Succeeded', startedAt: run.startedAt, finishedAt: mid },
            { id: 'deploy', status: 'Succeeded', startedAt: mid, finishedAt: '2026-12-31T12:00:15Z' },
            { id: 'health', status: 'Succeeded', startedAt: '2026-12-31T12:00:15Z', finishedAt },
          ],
        },
      ]),
    ),
    http.get('*/api/v1/backupRuns/child/logs', () => {
      reads();
      return HttpResponse.json({ runId: 'child', logs: 'First line\nSaved snapshot' });
    }),
  );
  const { user, router } = show('/workflows?run=run');
  const sheet = within(await screen.findByRole('dialog', { name: 'Back up and deploy' }));
  expect(sheet.getByText('3/3 steps').parentElement).toHaveTextContent(/Manual · .* · 20s · 3\/3 steps/);
  expect(sheet.queryByText('Started')).not.toBeInTheDocument();
  expect(sheet.queryByText('Duration')).not.toBeInTheDocument();
  expect(sheet.queryByText(/deployed and verified/)).not.toBeInTheDocument();
  expect(within(sheet.getByRole('region', { name: 'Step details' })).queryByText('Succeeded')).not.toBeInTheDocument();
  const list = within(screen.getByRole('list', { name: 'Workflow steps' }));
  expect(screen.getByRole('dialog')).toHaveClass('top-0');
  expect(list.getByRole('button', { name: /Back up.*10s/ })).toBeVisible();
  expect(screen.queryByRole('tab', { name: 'Results' })).not.toBeInTheDocument();
  expect(reads).not.toHaveBeenCalled();
  await user.click(list.getByRole('button', { name: /Check health/ }));
  expect(await screen.findByText('Fresh health checks verified.')).toBeVisible();
  expect(reads).not.toHaveBeenCalled();
  await user.click(list.getByRole('button', { name: /Back up/ }));
  const details = within(screen.getByRole('region', { name: 'Step details' }));
  expect(await details.findByText('Saved snapshot')).toBeVisible();
  expect(reads).toHaveBeenCalledTimes(1);
  expect(list.getByRole('button', { name: /Back up/, pressed: true })).toBeVisible();
  await user.click(details.getByRole('button', { name: 'Copy link to line 2' }));
  const link = new URL(await navigator.clipboard.readText());
  expect(link.pathname + link.search).toBe('/workflows?run=run&step=1&line=2');
  await act(() => router.navigate(link.pathname + link.search));
  const linked = await screen.findByText('Saved snapshot');
  expect(linked.closest('[data-index]')).toHaveClass('bg-primary/10');
  expect(screen.queryByText('Fresh health checks verified.')).not.toBeInTheDocument();
});

it('reports a deployed Stack when health fails and jumps to the failure from a pinned step', async () => {
  const checking = {
    ...run,
    step: 'Health',
    releaseId: 'release',
    steps: [
      { id: 'backup', status: 'Succeeded' },
      { id: 'deploy', status: 'Succeeded' },
      { id: 'health', status: 'Running' },
    ],
  };
  server.use(http.get('*/api/v1/workflows/runs', () => HttpResponse.json([checking])));
  const { user } = show('/workflows?run=run');
  const list = within(await screen.findByRole('list', { name: 'Workflow steps' }));
  const health = list.getByRole('button', { name: /Check health/ });
  expect(health).toHaveAttribute('aria-pressed', 'true');
  await user.click(list.getByRole('button', { name: /Deploy Stack/ }));
  expect(screen.queryByRole('link', { name: 'View releases' })).not.toBeInTheDocument();
  await openTechnicalDetails(user);
  const releases = screen.getByRole('link', { name: 'View releases' });
  expect(releases).toHaveAttribute('href', '/stacks/edit/stack/#releases');
  expect(releases).toHaveAttribute('target', '_blank');
  act(() =>
    fake.emit('WorkflowRunUpdated', {
      ...checking,
      status: 'Failed',
      failedStep: 'Health',
      steps: [...checking.steps.slice(0, 2), { id: 'health', status: 'Failed', reason: 'Health check timed out.' }],
    }),
  );
  expect(await screen.findByText(/Failed step/)).toBeVisible();
  expect(screen.getByText(/Stack deployed/)).toBeVisible();
  expect(health).toHaveAttribute('aria-pressed', 'false');
  await user.click(screen.getByRole('button', { name: '3. Check health' }));
  expect(health).toHaveAttribute('aria-pressed', 'true');
  expect(screen.getByText('Health check timed out.')).toBeVisible();
});

it('resolves a linked deployment line against the full log instead of numbering the latest page', async () => {
  const full = vi.fn();
  const entries = ['Preparing Stack', 'Starting service', 'Stack ready'].map((message, index) => ({
    message,
    sequence: index + 1,
    createdAt: run.startedAt,
    kind: index === 2 ? 'terminal' : 'log',
  }));
  server.use(
    http.get('*/api/v1/workflows/runs', () =>
      HttpResponse.json([
        {
          ...run,
          status: 'Succeeded',
          step: 'Health',
          healthyAt: run.startedAt,
          finishedAt: run.startedAt,
        },
      ]),
    ),
    http.get('*/api/v1/operations/:id/logs', ({ request }) => {
      const all = new URL(request.url).searchParams.has('all');
      if (all) full();
      return HttpResponse.json({
        id: run.operationId,
        entries: all ? entries : entries.slice(-1),
        hasMore: !all,
        expired: false,
      });
    }),
  );
  show('/workflows?run=run&step=2&line=1');
  await waitFor(() => expect(full).toHaveBeenCalledTimes(1));
  const first = await screen.findByText('Preparing Stack');
  expect(first.closest('[data-index]')).toHaveClass('bg-primary/10');
  expect(screen.getByText('Stack ready').closest('[data-index]')).not.toHaveClass('bg-primary/10');
  expect(full).toHaveBeenCalledTimes(1);
});

it('finds Stack actions by verb and saves a sequence using Execute access without any backup reads', async () => {
  let saved: WorkflowDefinitionView | undefined;
  let policyReads = 0;
  const stack = {
    id: 'api',
    name: 'API',
    platformName: 'local',
    stackSource: 'Git',
    platformType: 'Docker',
    hasApplied: true,
    capabilities: { canExecute: true, canApply: false },
  };
  server.use(
    ...definitionReads(() => saved),
    saveWorkflow((d) => {
      saved = d;
    }),
    lookupFixture('StackAction', () =>
      HttpResponse.json({
        stacks: [
          stack,
          { ...stack, id: 'other', name: 'Restricted', capabilities: { canApply: true, canExecute: false } },
          { ...stack, id: 'empty', name: 'Not deployed', hasApplied: false },
          { ...stack, id: 'swarm', name: 'Swarm', platformType: 'DockerSwarm' },
        ],
      }),
    ),
    http.get('*/api/v1/backupPolicies', () => {
      policyReads++;
      return HttpResponse.json({ policies: [] });
    }),
  );
  const { user } = show('/workflows/add');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Maintenance');
  await user.click(await screen.findByRole('button', { name: 'Add step' }));
  await user.type(await screen.findByRole('textbox', { name: 'Search steps' }), 'restart');
  await user.click(screen.getByRole('button', { name: 'Restart' }));
  expect(await screen.findByRole('combobox', { name: 'Action' })).toHaveTextContent('Restart');
  await user.click(screen.getByRole('radio', { name: 'Stack' }));
  await waitFor(() => expect(screen.getByRole('combobox', { name: 'Stack' })).toBeEnabled());
  await user.click(screen.getByRole('combobox', { name: 'Stack' }));
  const option = await screen.findByRole('option', { name: 'API · local' });
  expect(screen.queryByRole('option', { name: /Restricted|Not deployed|Swarm/ })).not.toBeInTheDocument();
  await user.click(option);
  await user.click(screen.getByRole('combobox', { name: 'Action' }));
  await user.click(await screen.findByRole('option', { name: 'Stop' }));
  await user.click(screen.getByRole('button', { name: 'Duplicate Stop Stack' }));
  await user.click(screen.getByRole('combobox', { name: 'Action' }));
  await user.click(await screen.findByRole('option', { name: 'Start' }));
  await user.click(saveButton());
  await screen.findByRole('button', { name: 'Run workflow' });
  expect(saved?.nodes).toEqual([
    { kind: 'StackAction', stackId: 'api', action: 'Stop' },
    { kind: 'StackAction', stackId: 'api', action: 'Start' },
  ]);
  expect(saved?.stackId).toBeUndefined();
  expect(saved?.backupPolicyId).toBeUndefined();
  expect(policyReads).toBe(0);
});

it('blocks overlapping Stack actions and releases the Run button on realtime settlement', async () => {
  const workflow: WorkflowDefinitionView = {
    id: 'demo',
    version: 1,
    name: 'Maintenance',
    nodes: [{ kind: 'StackAction', stackId: 'stack', action: WorkflowStackAction.Restart }],
  };
  server.use(...definitionReads(() => workflow));
  const { user } = show('/workflows/edit/demo/');
  const start = () => screen.getByRole('button', { name: 'Run workflow' });
  await waitFor(() => expect(start()).toBeEnabled());
  const other = {
    ...run,
    stackId: null,
    backupPolicyId: null,
    step: 'StackAction',
    definition: { ...workflow, id: 'other' },
  };
  act(() => fake.emit('WorkflowRunUpdated', other));
  await waitFor(() => expect(start()).toBeDisabled());
  await user.hover(start().parentElement!);
  expect(await screen.findByRole('tooltip')).toHaveTextContent('A workflow is already running on Stack “counter”.');
  act(() => fake.emit('WorkflowRunUpdated', { ...other, status: 'Succeeded' }));
  await waitFor(() => expect(start()).toBeEnabled());
  act(() => fake.emit('WorkflowRunUpdated', { ...run, id: 'protected' }));
  await waitFor(() => expect(start()).toBeDisabled());
});

it('shows action-specific run evidence without treating a Stack control ID as an operation log', async () => {
  let logReads = 0;
  server.use(
    http.get('*/api/v1/workflows/runs', () =>
      HttpResponse.json([
        {
          ...run,
          stackId: null,
          backupPolicyId: null,
          status: 'Succeeded',
          step: 'StackAction',
          definition: {
            id: 'demo',
            name: 'Maintenance',
            version: 1,
            nodes: [{ kind: 'StackAction', stackId: 'stack', action: 'Pause' }],
          },
          nodeOperations: { 0: 'control-id' },
          steps: [{ id: 'pause', status: 'Succeeded', startedAt: run.startedAt, finishedAt: '2026-12-31T12:00:02Z' }],
        },
      ]),
    ),
    http.get('*/api/v1/operations/:id/logs', () => {
      logReads++;
      return HttpResponse.json({});
    }),
  );
  show('/workflows?run=run');
  const list = within(await screen.findByRole('list', { name: 'Workflow steps' }));
  expect(await list.findByRole('button', { name: /Pause Stack.*counter/ })).toBeVisible();
  expect(await screen.findByText('Pause Stack · Succeeded')).toBeVisible();
  expect(logReads).toBe(0);
});

it('links Stack lifecycle targets from realtime run snapshots even without a backup Stack', async () => {
  renderCitadel(<ActiveStackWorkflow stackId="stack" />, { route: '/stacks/edit/stack', groups });
  await waitFor(() => expect(fake.listenerCount('WorkflowRunUpdated')).toBeGreaterThan(0));
  const snapshot = {
    ...run,
    stackId: null,
    backupPolicyId: null,
    step: 'StackAction',
    definition: {
      id: 'maintenance',
      name: 'Maintenance',
      version: 1,
      nodes: [{ kind: 'StackAction', stackId: 'stack', action: 'Pause' }],
    },
  };
  act(() => fake.emit('WorkflowRunUpdated', snapshot));
  expect(await screen.findByRole('link', { name: 'View active workflow' })).toHaveAttribute(
    'href',
    '/workflows?run=run',
  );
  act(() => fake.emit('WorkflowRunUpdated', { ...snapshot, status: 'Succeeded' }));
  await waitFor(() => expect(screen.queryByRole('link', { name: 'View active workflow' })).not.toBeInTheDocument());
});

it.each([
  { scriptId: 'source' },
  { backupPolicyId: 'policy' },
  { buildProjectId: 'project' },
  { gitRepositoryId: 'repo' },
])('queries linked workflows only for the target %o', async (target) => {
  const requests: string[] = [];
  server.use(
    http.get('*/api/v1/workflows/definitions', ({ request }) => {
      requests.push(new URL(request.url).search);
      return HttpResponse.json([{ id: 'demo', version: 1, name: 'Maintenance', stepCount: 2, tagIds: [] }]);
    }),
  );
  const { user } = renderCitadel(<WorkflowMembership {...target} />, { groups });
  await user.click(await screen.findByRole('button', { name: 'Linked workflows' }));
  expect(await screen.findByRole('link', { name: 'Maintenance' })).toHaveAttribute('href', '/workflows/edit/demo/');
  const [key, id] = Object.entries(target)[0];
  expect(requests).toEqual(['?' + key + '=' + id]);
});

it('allows manual Platform builds and Script bindings in Community while protecting Build Pools', async () => {
  let reads = 0;
  server.use(
    http.get('*/api/v1/license/entitlements', () => HttpResponse.json({ capabilities: [] })),
    lookupFixture('Script', () =>
      HttpResponse.json({
        scripts: [
          {
            id: 'verify',
            name: 'verify-build',
            enabled: true,
            capabilities: { canExecute: true },
            contract: {
              inputs: { image: 'string', commitSha: 'string', buildRunId: 'string', imageReferences: 'string[]' },
              outputs: {},
            },
          },
        ],
      }),
    ),
    lookupFixture('Build', () => {
      reads++;
      return HttpResponse.json({
        projects: [
          {
            id: 'app',
            name: 'Application',
            builderKind: 'Platform',
            enabled: true,
            capabilities: { canApply: true, canExecute: false },
          },
          {
            id: 'pool',
            name: 'Pooled',
            builderKind: 'BuildAgentPool',
            enabled: true,
            capabilities: { canApply: true },
          },
          { id: 'disabled', name: 'Disabled', enabled: false, capabilities: { canApply: true, canExecute: false } },
          { id: 'denied', name: 'Read only', enabled: true, capabilities: { canApply: false, canExecute: true } },
        ],
      });
    }),
  );
  const { user } = show('/workflows?workflow=new');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Build-app');
  expect(reads).toBe(0);
  await addStep(user, 'Run Build');
  await user.click(await screen.findByRole('combobox', { name: 'Build Project' }));
  const pool = await screen.findByRole('option', { name: 'Pooled' });
  expect(screen.queryByRole('option', { name: 'Read only' })).toBeNull();
  expect(screen.queryByRole('option', { name: 'Disabled' })).toBeNull();
  await user.click(pool);
  expect((await screen.findAllByText(/requires Elastic Build Execution/)).length).toBeGreaterThan(0);
  expect(saveButton()).toBeDisabled();
  await user.click(screen.getByRole('combobox', { name: 'Build Project' }));
  await user.click(await screen.findByRole('option', { name: 'Application' }));
  await waitFor(() => expect(saveButton()).toBeEnabled());
  expect(reads).toBeGreaterThan(0);
  await addStep(user, 'Run Script');
  await user.click(await screen.findByRole('combobox', { name: 'Script' }));
  await user.click(await screen.findByRole('option', { name: 'verify-build' }));
  expect(screen.getAllByText('Auto-linked')).toHaveLength(4);
  expect(saveButton()).toBeEnabled();
});

it('streams the exact build and reloads the persisted tail and artifacts on completion', async () => {
  let done = false;
  server.use(
    lookupFixture('Build', () => HttpResponse.json({ projects: [] })),
    http.get('*/api/v1/buildRuns/build-child/logs', () =>
      HttpResponse.json({
        runId: 'build-child',
        logs: done
          ? [
              {
                id: 'one',
                buildRunId: 'build-child',
                stream: 'stdout',
                createdAt: run.startedAt,
                message: 'Build finished',
              },
            ]
          : [],
      }),
    ),
    http.get('*/api/v1/workflows/runs', () =>
      HttpResponse.json([
        {
          id: run.id,
          status: done ? 'Succeeded' : 'Running',
          step: 'Build',
          snapshotIds: [],
          startedAt: run.startedAt,
          cursor: 0,
          nodeOperations: { 0: 'build-child' },
          steps: [
            {
              id: 'publish',
              status: done ? 'Succeeded' : 'Running',
              output: done ? { kind: 'Build', buildRunId: 'build-child', image: 'app:42' } : undefined,
            },
          ],
          definition: { id: 'saved', name: 'Build-app', nodes: [{ kind: 'Build', buildProjectId: 'app' }] },
        },
      ]),
    ),
  );
  show('/workflows?run=run');
  await waitFor(() => expect(fake.listenerCount('BuildRunLogsAppended')).toBe(1));
  const line = { id: 'one', stream: 'stdout', createdAt: run.startedAt };
  act(() => {
    fake.emit('BuildRunLogsAppended', 'other', [{ ...line, message: 'Different build' }]);
    fake.emit('BuildRunLogsAppended', 'build-child', [{ ...line, message: 'Building image' }]);
  });
  expect(await screen.findByText(/Building image/)).toBeVisible();
  expect(screen.queryByText(/Different build/)).toBeNull();
  done = true;
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowRun'));
  expect(await screen.findByText(/Build finished/)).toBeVisible();
  expect(fake.listenerCount('BuildRunLogsAppended')).toBe(0);
  expect(screen.getByText(/app:42/)).toBeInTheDocument();
});

it('loads Git repositories on demand and offers only executable sources with their default branch', async () => {
  let reads = 0;
  server.use(
    lookupFixture('GitSync', () => {
      reads++;
      return HttpResponse.json({
        gitRepositories: [
          { id: 'repo', name: 'Source', defaultBranch: 'main', capabilities: { canExecute: true } },
          { id: 'other', name: 'Read only', defaultBranch: 'dev', capabilities: { canExecute: false } },
        ],
      });
    }),
  );
  const { user } = show('/workflows?workflow=new');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Sync-source');
  expect(reads).toBe(0);
  await addStep(user, 'Sync Git Repository');
  await user.click(await screen.findByRole('combobox', { name: 'Git Repository' }));
  const option = await screen.findByRole('option', { name: 'Source · main' });
  expect(screen.queryByRole('option', { name: /Read only/ })).toBeNull();
  await user.click(option);
  await waitFor(() => expect(saveButton()).toBeEnabled());
  expect(reads).toBeGreaterThan(0);
});

it.each([
  ['builds', 'Failed', 'danger', 'Last build failed'],
  ['scripts', 'Running', 'info', 'Script running'],
  ['scripts', null, 'neutral', 'No previous runs'],
  ['policies', 'SucceededWithWarnings', 'warning', 'Last backup succeeded with warnings'],
  ['gitRepositories', 'Degraded', 'danger', 'Last sync failed'],
  ['gitRepositories', 'Syncing', 'info', 'Syncing'],
  ['gitRepositories', null, 'neutral', 'No previous sync'],
  ['actionStacks', 'Paused', 'warning', 'Paused'],
  ['deployments', 'Healthy', 'success', 'Healthy'],
  ['actionDeployments', 'Stopped', 'neutral', 'Stopped'],
  ['containers', 'Unknown', 'unknown', 'Unknown'],
] as const)('explains %s status %s', (catalog, status, tone, tooltip) => {
  expect(targetStatus(catalog, { status })).toEqual({ tone, tooltip });
});

it('browses lifecycle targets only on demand and scopes paged container search to a platform', async () => {
  const requests: URLSearchParams[] = [];
  const platformId = '11111111-2222-4333-8444-555555555555';
  const container = '22222222-2222-4333-8444-555555555555';
  server.use(
    http.get('*/api/v1/lookup/targets', ({ request }) => {
      const params = new URL(request.url).searchParams;
      requests.push(params);
      if (params.get('kind') === 'Platform')
        return HttpResponse.json({ items: [{ id: platformId, name: 'edge', status: 'Online' }], hasMore: false });
      if (params.get('kind') !== 'ContainerAction') return HttpResponse.error();
      const more = !params.get('refs') && !params.get('q') && params.get('offset') === '0';
      return HttpResponse.json({
        items: [
          {
            id: more ? 'a' : container,
            name: more ? 'api' : 'worker',
            platformId,
            platformName: 'edge',
            status: more ? 'running' : 'paused',
          },
        ],
        hasMore: more,
      });
    }),
  );
  const { user } = show('/workflows/add');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'lifecycle');
  await addStep(user, 'Restart');
  expect(screen.getByRole('combobox', { name: 'Deployment' })).toBeEnabled();
  await user.click(screen.getByRole('radio', { name: 'Container' }));
  expect(screen.getByRole('combobox', { name: 'Container' })).toBeDisabled();
  expect(requests).toHaveLength(0);
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(await screen.findByRole('option', { name: 'edge' }));
  await waitFor(() => expect(screen.getByRole('combobox', { name: 'Platform' })).toHaveAccessibleDescription('Online'));
  await user.click(screen.getByRole('combobox', { name: 'Container' }));
  expect((await screen.findByRole('option', { name: 'api · edge' })).querySelector('svg')).toHaveClass(
    'text-status-success',
  );
  await user.click(await screen.findByRole('option', { name: 'Load more' }));
  expect(await screen.findByRole('option', { name: 'worker · edge' })).toBeVisible();
  await user.type(screen.getByPlaceholderText('Search Container…'), 'work');
  await waitFor(() => expect(requests.some((r) => r.get('q') === 'work')).toBe(true));
  await user.click(await screen.findByRole('option', { name: 'worker · edge' }));
  await waitFor(() => expect(saveButton()).toBeEnabled());
  const selected = screen.getByRole('combobox', { name: 'Container' });
  expect(selected).toHaveAccessibleDescription('Paused');
  expect(selected.querySelector('svg')).toHaveClass('text-status-warning');
  const browse = requests.filter((r) => r.get('kind') === 'ContainerAction' && !r.has('refs'));
  expect(browse.map((r) => r.get('offset'))).toEqual(['0', '1', '0']);
  expect(browse.every((r) => r.get('platformId') === platformId)).toBe(true);
});
