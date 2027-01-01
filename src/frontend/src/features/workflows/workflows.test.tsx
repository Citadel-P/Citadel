import { ResourceFormView } from '@/pages/resource-form-view';
import { WorkflowFormComponents } from './form';
import { act, fireEvent, screen, within, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import type { PatchWorkflowMetadataInput, WorkflowDefinitionView, WorkflowRunView } from '@/api/generated/api.types';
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

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({ value, onValueChange }: { value: string; onValueChange: (value: string) => void }) => (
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
function definitionReads(read: () => Response) {
  return [
    http.get('*/api/v1/workflows/definitions', async () => {
      const response = read();
      if (!response.ok) return response;
      const rows = (await response.json()) as WorkflowDefinitionView[];
      return HttpResponse.json(
        rows.map(({ id, name, version, tagIds, stackId, description, enabled, event, schedule, nodes }) => ({
          id,
          name,
          version,
          tagIds: tagIds ?? [],
          stackId,
          description,
          enabled,
          event,
          schedule,
          stepCount: nodes.length,
        })),
      );
    }),
    http.get('*/api/v1/workflows/definitions/:id', async ({ params }) => {
      const response = read();
      if (!response.ok) return response;
      const rows = (await response.json()) as WorkflowDefinitionView[];
      const match = rows.find((row) => row.id === params.id);
      return match ? HttpResponse.json(match) : new HttpResponse(null, { status: 404 });
    }),
  ];
}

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
      groups: {
        connectionFactory: () => (fake = new FakeRealtimeConnection()),
        startConnection: (connection) => connection.start(),
      },
    },
  );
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
    ...definitionReads(() => HttpResponse.json([])),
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
  expect(await screen.findByText('Run details')).toBeVisible();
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
  expect(graph.getByText('View deployment logs')).toHaveAttribute(
    'href',
    '/activities?view=operations&operation=stack-stack-42',
  );
  expect(graph.getByText('View backup logs')).toHaveAttribute('href', '/activities?view=operations&operation=child');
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
      groups: {
        connectionFactory: () => new FakeRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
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
  expect(screen.getByText(run.backupPolicyId!)).toBeVisible();
  expect(screen.getByText('View deployment logs')).toBeVisible();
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
  server.use(http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])));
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
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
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
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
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
  server.use(http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])));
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
      http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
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
  show('/workflows?run=run');
  expect(await screen.findByText(message)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'View alert' })).not.toBeInTheDocument();
});

it('reports alert creation independently from external delivery', async () => {
  server.use(
    http.get('*/api/v1/workflows/runs', () =>
      HttpResponse.json([
        { ...run, step: 'Health', status: 'Succeeded', alertEventId: 'event', alertStatus: 'Created' },
      ]),
    ),
  );
  show('/workflows?run=run');
  expect(await screen.findByRole('button', { name: 'View alert' })).toBeEnabled();
  expect(screen.getByText('Alert created')).toBeVisible();
  expect(screen.queryByText('Delivered')).not.toBeInTheDocument();
});

it('saves the reordered graph and runs the exact revision with its selected targets', async () => {
  let saved: WorkflowDefinitionView | undefined;
  let submitted: unknown;
  server.use(
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    ...definitionReads(() => HttpResponse.json(saved ? [saved] : [])),
    http.put('*/api/v1/workflows/definitions', async ({ request }) => {
      const body = (await request.json()) as WorkflowDefinitionView;
      saved = { ...body, version: body.version + 1 };
      return HttpResponse.json(saved);
    }),
    http.post('*/api/v1/workflows/runs', async ({ request }) => {
      submitted = await request.json();
      return HttpResponse.json({ ...run, definition: saved, cursor: 1 });
    }),
  );
  const { user } = show();
  await user.click(await screen.findByRole('link', { name: 'Back up and deploy' }));
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Safe update');
  for (const [name, value] of [
    ['Stack', 'counter'],
    ['Backup policy', 'Nightly'],
  ]) {
    await user.click(screen.getByRole('combobox', { name }));
    await user.click(await screen.findByRole('option', { name: value }));
  }
  await user.click(screen.getByRole('button', { name: 'Add step' }));
  await user.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Delay' }));
  await user.click(screen.getByRole('button', { name: 'Move Delay up' }));
  await user.click(screen.getByRole('button', { name: 'Move Delay up' }));
  await user.click(saveButton());
  await screen.findByRole('button', { name: 'Run workflow' });
  const start = () => screen.getByRole('button', { name: 'Run workflow' });
  expect(saved).toMatchObject({
    name: 'Safe update',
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
    http.get('*/api/v1/scripts', () => HttpResponse.json({ scripts: [] })),
    http.get('*/api/v1/workflows/runs', () =>
      HttpResponse.json([
        {
          ...run,
          status: 'Failed',
          step: 'Script',
          cursor: 2,
          nodeOperations: { 2: 'child-script' },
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
  expect(graph.getAllByText('Succeeded')).toHaveLength(3);
  expect(graph.getAllByText('View logs')[1]).toHaveAttribute(
    'href',
    '/activities?view=operations&operation=child-script',
  );
});

it('duplicates as a new definition and protects the active editor from concurrent updates', async () => {
  let original = {
    id: 'demo',
    version: 3,
    name: 'Maintenance',
    stackId: 'stack',
    backupPolicyId: 'policy',
    nodes: [{ kind: 'Backup' }],
  };
  server.use(
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    ...definitionReads(() => HttpResponse.json([original])),
  );
  const { user, router } = show();
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Duplicate' }));
  expect(await screen.findByRole('textbox', { name: 'Name' })).toHaveValue('Maintenance (copy)');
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
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    ...definitionReads(() =>
      HttpResponse.json(
        deleted
          ? []
          : [
              {
                id: 'demo',
                version: 3,
                name: 'Maintenance',
                stackId: 'stack',
                backupPolicyId: 'policy',
                nodes: [{ kind: 'Backup' }],
              },
            ],
      ),
    ),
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
      groups: {
        connectionFactory: () => (fake = new FakeRealtimeConnection()),
        startConnection: (connection) => connection.start(),
      },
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
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    http.get('*/api/v1/scripts', () =>
      HttpResponse.json({
        scripts: [
          { id: 'check', name: 'Smoke test', enabled: true, capabilities: { canExecute: true } },
          { id: 'disabled', name: 'Disabled', enabled: false, capabilities: { canExecute: true } },
          { id: 'read', name: 'Read only', enabled: true, capabilities: { canExecute: false } },
        ],
      }),
    ),
    http.get('*/api/v1/deployments', () =>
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
    await user.click(await screen.findByRole('button', { name: 'Add step' }));
    await user.click(within(await screen.findByRole('dialog')).getByRole('button', { name: action }));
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
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    ...definitionReads(() =>
      HttpResponse.json([
        {
          id: 'demo',
          version: 1,
          name: 'Maintenance',
          stackId: 'stack',
          backupPolicyId: 'policy',
          nodes: [{ kind: 'Backup' }, { kind: 'Script', scriptId: 'test' }],
        },
      ]),
    ),
    http.get('*/api/v1/scripts', () =>
      HttpResponse.json({
        scripts: [{ id: 'test', name: 'Smoke test', enabled: true, capabilities: { canExecute: false } }],
      }),
    ),
  );
  show('/workflows?workflow=demo');
  expect(await screen.findByText(/Step 2 · This Script is unavailable/)).toBeVisible();
  expect(screen.getByRole('button', { name: 'Run workflow' })).toBeDisabled();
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
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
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

it('refreshes only the affected list and reconciles both on reconnect', async () => {
  let runs = 0,
    definitions = 0;
  server.use(
    http.get('*/api/v1/workflows/runs', () => {
      runs++;
      return HttpResponse.json([]);
    }),
    ...definitionReads(() => {
      definitions++;
      return HttpResponse.json([]);
    }),
  );
  show();
  await screen.findByRole('button', { name: 'Add Workflow' });
  await waitFor(() => expect(definitions).toBeGreaterThan(0));
  const baseline = [runs, definitions];
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowRun'));
  await waitFor(() => expect(runs).toBeGreaterThan(baseline[0]));
  expect(definitions).toBe(baseline[1]);
  const before = runs;
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowDefinition'));
  await waitFor(() => expect(definitions).toBeGreaterThan(baseline[1]));
  expect(runs).toBe(before);
  const after = definitions;
  act(() => fake.emit('WorkflowRunsChanged', null));
  await waitFor(() => {
    expect(runs).toBeGreaterThan(before);
    expect(definitions).toBeGreaterThan(after);
  });
});

it('restores the form and unsaved graph after reload and clears them on discard', async () => {
  server.use(http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])));
  const { user, router } = show('/workflows/add');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Nightly backup');
  await user.click(await screen.findByRole('button', { name: 'Delay' }));
  expect(saveButton()).toBeDisabled();
  await act(() => router.navigate('/workflows'));
  await act(() => router.navigate('/workflows/add'));
  expect(await screen.findByText(/Restored your settings/)).toBeVisible();
  expect(screen.getByRole('textbox', { name: 'Name' })).toHaveValue('Nightly backup');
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
    http.get('*/api/v1/scripts', () =>
      HttpResponse.json({
        scripts: [{ id: 'script', name: 'Smoke test', enabled: true, capabilities: { canExecute: true } }],
      }),
    ),
    ...definitionReads(() => HttpResponse.json(saved ? [saved] : [])),
    http.put('*/api/v1/workflows/definitions', async ({ request }) => {
      saved = { ...((await request.json()) as WorkflowDefinitionView), version: 1 };
      return HttpResponse.json(saved);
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
  await user.click(await screen.findByRole('button', { name: 'Run Script' }));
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
  await user.click(save);
  const start = await screen.findByRole('button', { name: 'Run workflow' });
  expect(saved?.nodes).toEqual([{ kind: 'Script', scriptId: 'script' }]);
  expect(saved?.positions).toHaveLength(2);
  expect(saved?.stackId).toBeUndefined();
  expect(saved?.backupPolicyId).toBeUndefined();
  await waitFor(() => expect(start).toBeEnabled());
  await user.click(start);
  await waitFor(() => expect(submitted).toMatchObject({ workflow: { id: saved?.id, version: 1 } }));
  expect(submitted).not.toHaveProperty('stackId');
  expect(submitted).not.toHaveProperty('backupPolicyId');
  expect(submitted).not.toHaveProperty('stackVersion');
  expect(submitted).not.toHaveProperty('backupPolicyVersion');
  expect(await screen.findByText('Run details')).toBeVisible();
  expect(stackReads).toEqual([]);
});

it('requires explicit review when a saved link opens a newer revision', async () => {
  server.use(
    ...definitionReads(() =>
      HttpResponse.json([
        {
          id: 'demo',
          version: 3,
          name: 'Updated settings',
          stackId: 'stack',
          backupPolicyId: 'policy',
          nodes: [{ kind: 'Backup' }],
        },
      ]),
    ),
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
  );
  const { user } = show('/workflows?workflow=demo&revision=2');
  expect(await screen.findByText(/workflow changed elsewhere/i)).toBeVisible();
  expect(screen.getByRole('button', { name: 'Run workflow' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Open latest version' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Run workflow' })).toBeEnabled());
});

it('blocks a new Stack run while an earlier revision of the same workflow is running elsewhere', async () => {
  const workflow = {
    id: 'demo',
    version: 2,
    name: 'Maintenance',
    stackId: 'stack',
    backupPolicyId: 'policy',
    nodes: [{ kind: 'Backup' }],
  };
  server.use(
    ...definitionReads(() => HttpResponse.json([workflow])),
    http.get('*/api/v1/workflows/runs', () =>
      HttpResponse.json([{ ...run, stackId: 'other', definition: { ...workflow, version: 1, stackId: 'other' } }]),
    ),
  );
  show('/workflows?workflow=demo');
  expect(await screen.findByText('This workflow is already running.')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Run workflow' })).toBeDisabled();
});

it('starts a replacement backup empty and restores its original targets on undo', async () => {
  server.use(
    ...definitionReads(() =>
      HttpResponse.json([
        {
          id: 'demo',
          version: 1,
          name: 'Maintenance',
          stackId: 'stack',
          backupPolicyId: 'policy',
          nodes: [{ kind: 'Backup' }],
        },
      ]),
    ),
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
  );
  const { user } = show('/workflows?workflow=demo');
  await waitFor(() => expect(screen.getByRole('button', { name: 'Run workflow' })).toBeEnabled());
  await user.click(screen.getByRole('button', { name: 'Remove Back up' }));
  await user.click(await screen.findByRole('button', { name: 'Back up' }));
  expect(await screen.findByRole('combobox', { name: 'Stack' })).toHaveTextContent('Choose a Stack');
  expect(screen.getByRole('combobox', { name: 'Backup policy' })).toBeDisabled();
  expect(saveButton()).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Undo' }));
  await user.click(screen.getByRole('button', { name: 'Undo' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Run workflow' })).toBeEnabled());
});

it('allows the same Script before and after a delay and saves each occurrence', async () => {
  let saved: WorkflowDefinitionView | undefined;
  server.use(
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    ...definitionReads(() => HttpResponse.json(saved ? [saved] : [])),
    http.get('*/api/v1/scripts', () =>
      HttpResponse.json({
        scripts: [{ id: 'check', name: 'Smoke test', enabled: true, capabilities: { canExecute: true } }],
      }),
    ),
    http.put('*/api/v1/workflows/definitions', async ({ request }) => {
      saved = { ...((await request.json()) as WorkflowDefinitionView), version: 1 };
      return HttpResponse.json(saved);
    }),
  );
  const { user } = show('/workflows?workflow=new');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Repeated checks');
  await user.click(await screen.findByRole('button', { name: 'Run Script' }));
  await user.click(await screen.findByRole('combobox', { name: 'Script' }));
  await user.click(await screen.findByRole('option', { name: 'Smoke test' }));
  await user.click(screen.getByRole('button', { name: 'Duplicate Run Script' }));
  await user.click(screen.getByRole('button', { name: 'Delay' }));
  await user.click(screen.getByRole('button', { name: 'Move Delay up' }));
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
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    http.get('*/api/v1/deployments', () =>
      HttpResponse.json({
        deployments: ['API', 'Worker'].map((name) => ({ id: name, name, capabilities: { canApply: true } })),
      }),
    ),
  );
  const { user } = show('/workflows?workflow=new');
  await user.type(await screen.findByRole('textbox', { name: 'Name' }), 'Apply services');
  for (let i = 0; i < 2; i++) {
    await user.click(await screen.findByRole('button', { name: 'Apply Deployment' }));
    await user.click(await screen.findByRole('combobox', { name: 'Deployment' }));
    await user.click(await screen.findByRole('option', { name: 'API' }));
  }
  await user.click(screen.getByRole('button', { name: 'Delay' }));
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
  const workflow: WorkflowDefinitionView = {
    id: 'nightly',
    version: 1,
    name: 'Nightly backup',
    stackId: 'stack',
    backupPolicyId: 'policy',
    nodes: [{ kind: 'Backup' }],
  };
  server.use(
    http.get('*/api/v1/license/entitlements', () =>
      HttpResponse.json({ capabilities: [{ capability: 'AutomatedOperations', enabled: true }] }),
    ),
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    ...definitionReads(() => HttpResponse.json([saved ?? workflow])),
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
  await user.click(screen.getByRole('radio', { name: 'Schedule' }));
  expect(saveButton()).toBeDisabled();
  await user.type(screen.getByRole('textbox', { name: 'Cron' }), '0 2 * * *');
  await user.click(screen.getByRole('tab', { name: 'Runs' }));
  expect(await screen.findByText('No recent runs.')).toBeVisible();
  expect(screen.queryByRole('tab', { name: 'Designer' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('tab', { name: 'Config' }));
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

it('pauses automation on duplicate and makes saving without a license possible by disabling it', async () => {
  const definition = {
    id: 'nightly',
    version: 2,
    name: 'Scheduled',
    stackId: 'stack',
    backupPolicyId: 'policy',
    nodes: [{ kind: 'Backup' }],
    schedule: { cron: '0 2 * * *', timeZone: 'UTC' },
    enabled: true,
  };
  server.use(
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    ...definitionReads(() => HttpResponse.json([definition])),
  );
  const { user, router } = show('/workflows?copy=nightly#config');
  const enabled = await screen.findByRole('switch', { name: 'Enable automatic runs' });
  expect(enabled).not.toBeChecked();
  expect(enabled).toBeDisabled();
  await waitFor(() => expect(saveButton()).toBeEnabled());
  await act(() => router.navigate('/workflows'));
  await user.click(await screen.findByRole('link', { name: 'Scheduled' }));
  await user.click(await screen.findByRole('tab', { name: 'Config' }));
  await user.click(screen.getByRole('button', { name: 'Decrease Parallel steps' }));
  expect(saveButton()).toBeDisabled();
  await user.click(screen.getByRole('switch', { name: 'Enable automatic runs' }));
  expect(saveButton()).toBeEnabled();
});

it('follows only the selected parallel step, clears ephemeral output and switches to saved logs at completion', async () => {
  let done = false;
  let scriptLogRequests = 0;
  server.use(
    http.get('*/api/v1/scripts', () =>
      HttpResponse.json({
        scripts: [{ id: 'script', name: 'Deploy test', enabled: true, capabilities: { canExecute: true } }],
      }),
    ),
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

it('keeps unapplied YAML out of saves and applies the edited graph, metadata and Script event in one revision', async () => {
  let saved: WorkflowDefinitionView | undefined;
  const workflow = {
    id: 'nightly',
    version: 1,
    name: 'Nightly backup',
    stackId: 'stack',
    backupPolicyId: 'policy',
    nodes: [{ kind: 'Backup' }],
  };
  server.use(
    http.get('*/api/v1/license/entitlements', () =>
      HttpResponse.json({ capabilities: [{ capability: 'AutomatedOperations', enabled: true }] }),
    ),
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    http.get('*/api/v1/scripts', () =>
      HttpResponse.json({
        scripts: [{ id: 'script', name: 'Smoke test', enabled: true, capabilities: { canExecute: true } }],
      }),
    ),
    http.get('*/api/v1/deployments', () => HttpResponse.json({ deployments: [] })),
    ...definitionReads(() => HttpResponse.json([saved ?? workflow])),
    http.put('*/api/v1/workflows/definitions', async ({ request }) => {
      saved = { ...((await request.json()) as WorkflowDefinitionView), version: 2 };
      return HttpResponse.json(saved);
    }),
  );
  const { user } = show('/workflows?workflow=nightly#designer');
  await user.click(await screen.findByRole('radio', { name: 'YAML' }));
  const source = await screen.findByRole('textbox', { name: 'Workflow YAML' });
  fireEvent.change(source, { target: { value: 'name: Incomplete' } });
  expect(screen.getByRole('button', { name: 'Apply YAML' })).toBeDisabled();
  expect(saveButton()).toBeDisabled();
  expect(screen.getByRole('tab', { name: 'History' })).toBeDisabled();
  await user.click(screen.getByRole('radio', { name: 'Visual' }));
  await user.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Cancel' }));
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
        'name: On failure\ndescription: Check again\nevent: {script: Smoke test, outcome: Failed}\nsteps:\n  - script: Smoke test\n',
    },
  });
  await waitFor(() => expect(screen.getByRole('button', { name: 'Apply YAML' })).toBeEnabled());
  await user.click(screen.getByRole('button', { name: 'Apply YAML' }));
  expect(screen.getByRole('textbox', { name: 'Name' })).toHaveValue('On failure');
  expect(saved).toBeUndefined();
  await user.click(screen.getByRole('tab', { name: 'Config' }));
  expect(await screen.findByRole('combobox', { name: 'Source Script' })).toHaveTextContent('Smoke test');
  expect(screen.getByRole('radio', { name: 'Failed' })).toBeChecked();
  await user.click(saveButton());
  await waitFor(() =>
    expect(saved).toMatchObject({
      id: 'nightly',
      name: 'On failure',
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
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    ...definitionReads(() =>
      revoked
        ? new HttpResponse(null, { status: 403 })
        : HttpResponse.json([
            {
              id: 'demo',
              version: 1,
              name: 'Private workflow',
              stackId: 'stack',
              backupPolicyId: 'policy',
              nodes: [{ kind: 'Backup' }],
            },
          ]),
    ),
  );
  show('/workflows?workflow=demo');
  expect(await screen.findByRole('heading', { name: 'Private workflow' })).toBeVisible();
  revoked = true;
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowDefinition'));
  await waitFor(() => expect(screen.queryByRole('heading', { name: 'Private workflow' })).not.toBeInTheDocument());
  expect(screen.getByText(/do not have permission/)).toBeVisible();
});

it('stops the live output subscription after losing access without trying the older run fallback', async () => {
  let revoked = false;
  let lookups = 0;
  server.use(
    http.get('*/api/v1/workflows/runs', ({ request }) => {
      if (new URL(request.url).searchParams.has('runId')) lookups++;
      return revoked ? new HttpResponse(null, { status: 403 }) : HttpResponse.json([run]);
    }),
  );
  show('/workflows?run=run');
  await waitFor(() => expect(fake.listenerCount('OperationLogsUpdated')).toBe(1));
  revoked = true;
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowRun'));
  await waitFor(() => expect(fake.listenerCount('OperationLogsUpdated')).toBe(0));
  expect(screen.queryByText('Run details')).not.toBeInTheDocument();
  expect(lookups).toBe(0);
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
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    http.get('*/api/v1/scripts', () => HttpResponse.json({ scripts: [] })),
    http.get('*/api/v1/deployments', () => HttpResponse.json({ deployments: [] })),
    ...definitionReads(() =>
      HttpResponse.json([
        {
          id: 'demo',
          version: 1,
          name: 'Nightly backup',
          stackId: 'stack',
          backupPolicyId: 'policy',
          nodes: [{ kind: 'Backup' }],
        },
      ]),
    ),
  );
  const { user } = show('/workflows?workflow=demo#designer');
  await user.click(await screen.findByRole('radio', { name: 'YAML' }));
  const source = (await screen.findByRole('textbox', { name: 'Workflow YAML' })) as HTMLTextAreaElement;
  fireEvent.change(source, { target: { value: source.value.replace('Nightly backup', 'Renamed backup') } });
  changePolicy();
  await waitFor(() => expect(screen.getByRole('button', { name: 'Apply YAML' })).toBeEnabled());
  await user.click(screen.getByRole('button', { name: 'Apply YAML' }));
  expect(await screen.findByText(/Stack or backup policy changed/)).toBeVisible();
  expect(saveButton()).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Refresh settings' }));
  await waitFor(() => expect(saveButton()).toBeEnabled());
});

it('keeps the selected run open if an earlier manual start finishes in the background', async () => {
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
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
  const { user, router } = show('/workflows?quick=stack');
  await user.click(await selectTargets(user));
  expect(await screen.findByRole('button', { name: 'Starting…' })).toBeDisabled();
  await user.click(screen.getByRole('link', { name: /counter.*Succeeded/ }));
  expect(await screen.findByText('Run details')).toBeVisible();
  release();
  expect(await screen.findByRole('link', { name: /counter.*Running/ })).toBeVisible();
  expect(router.state.location.search).toBe('?run=previous');
  expect(screen.queryByRole('button', { name: 'Cancel run' })).not.toBeInTheDocument();
});

it('merges the committed run into a pending first page and keeps unrelated rows without more reads', async () => {
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  let reads = 0;
  server.use(
    http.get('*/api/v1/workflows/runs', async () => {
      reads++;
      await gate;
      return HttpResponse.json([run, { ...run, id: 'other', status: 'Succeeded' }]);
    }),
  );
  show('/workflows?run=run');
  await waitFor(() => {
    expect(reads).toBe(1);
    expect(fake.listenerCount('WorkflowRunUpdated')).toBe(1);
  });
  const finished = { ...run, status: 'Cancelled', cancelRequested: true, finishedAt: '2026-12-31T12:05:00Z' };
  act(() => fake.emit('WorkflowRunUpdated', finished));
  release();
  expect(await screen.findByRole('link', { name: /counter.*Cancelled/ })).toBeVisible();
  expect(screen.getByRole('link', { name: /counter.*Succeeded/ })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Cancel run' })).not.toBeInTheDocument();
  act(() => fake.emit('WorkflowRunUpdated', run));
  expect(screen.queryByRole('button', { name: 'Cancel run' })).not.toBeInTheDocument();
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
  expect(reads).toBe(2);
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
      groups: {
        connectionFactory: () => (fake = new FakeRealtimeConnection()),
        startConnection: (connection) => connection.start(),
      },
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
  const { queryClient } = show();
  expect(await screen.findByRole('link', { name: /counter.*Running/ })).toBeVisible();
  const cached = () => queryClient.getQueryData<{ data: WorkflowRunView[] }>(['listWorkflowRuns', {}])!.data[0];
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
  const earlier = { ...run, id: 'previous', status: 'Succeeded', definition: { ...definition, version: 1 } };
  let reads = 0;
  server.use(
    ...definitionReads(() => HttpResponse.json([definition])),
    http.get('*/api/v1/scripts', () =>
      HttpResponse.json({ scripts: [{ id: 'test', enabled: true, capabilities: { canExecute: true }, name: 'Test' }] }),
    ),
    http.get('*/api/v1/workflows/runs', ({ request }) => {
      if (new URL(request.url).searchParams.get('definitionId') !== 'nightly') return HttpResponse.json([]);
      reads++;
      return HttpResponse.json([earlier]);
    }),
  );
  show('/workflows/edit/nightly/#runs');
  expect(await screen.findByRole('link', { name: /Succeeded.*Revision 1/ })).toHaveAttribute(
    'href',
    '/workflows?run=previous',
  );
  act(() => fake.emit('WorkflowRunUpdated', { ...run, definition }));
  expect(await screen.findByRole('link', { name: /Running.*Revision 3/ })).toBeVisible();
  act(() =>
    fake.emit('WorkflowRunUpdated', { ...run, id: 'other', definition: { ...definition, id: 'other', version: 6 } }),
  );
  expect(screen.queryByText('Revision 6')).not.toBeInTheDocument();
  expect(reads).toBe(1);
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
    http.get('*/api/v1/scripts', () =>
      HttpResponse.json({ scripts: [{ id: 'test', name: 'Test', enabled: true, capabilities: { canExecute: true } }] }),
    ),
    http.get('*/api/v1/workflows/definitions', () => {
      listReads++;
      return HttpResponse.json([]);
    }),
    http.get('*/api/v1/workflows/definitions/release', () => HttpResponse.json(definition)),
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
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
  await user.type(name, 'Weekly release{Enter}');
  await screen.findByRole('button', { name: 'Weekly release' });
  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  await user.click(await screen.findByRole('option', { name: 'Production' }));
  await user.keyboard('{Escape}');
  await waitFor(() => expect(writes).toHaveLength(2));
  expect(router.state.location.search).toBe('');
  expect(router.state.location.hash).toBe('#config');
  expect(listReads).toBe(0);
  expect(writes).toEqual([
    { name: 'Weekly release', version: 3 },
    { version: 4, tagIds: ['outside-catalog', 'prod'] },
  ]);
  await user.click(screen.getByRole('tab', { name: 'History' }));
  await waitFor(() => expect(scope?.get('ResourceId')).toBe('release'));
  expect(scope?.get('ResourceType')).toBe('Workflow');
  expect(scope?.get('EventType')).toBeNull();
});

it('does not navigate away from the list when a pending header edit settles', async () => {
  const definition = { id: 'release', version: 3, name: 'Release', nodes: [{ kind: 'Script', scriptId: 'test' }] };
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  let started = false;
  server.use(
    ...definitionReads(() => HttpResponse.json([definition])),
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    http.get('*/api/v1/scripts', () =>
      HttpResponse.json({ scripts: [{ id: 'test', name: 'Test', enabled: true, capabilities: { canExecute: true } }] }),
    ),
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
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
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
