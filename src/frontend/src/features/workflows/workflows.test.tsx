import { act, screen, within, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import type { WorkflowDefinitionView, WorkflowRunView } from '@/api/generated/api.types';
import { renderCitadel, renderCitadelRoutes } from '@/test/render-citadel';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { server } from '@/test/server';
import { Workflows } from './index';
import { ActiveStackWorkflow } from './runs';
import { stepIssues } from './nodes';
import { WorkflowMembership } from './definitions';
import { nodeState } from './graph';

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
let fake: FakeRealtimeConnection;
let failureStatus: string;
function show(route = '/workflows') {
  return renderCitadelRoutes([{ path: '/workflows', element: <Workflows /> }], {
    route,
    auth: { accessToken: 'header.' + btoa(JSON.stringify({ sub: 'demo' })) + '.signature' },
    groups: {
      connectionFactory: () => (fake = new FakeRealtimeConnection()),
      startConnection: (connection) => connection.start(),
    },
  });
}
beforeEach(() => {
  failureStatus = 'Enabled';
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
    http.get('*/api/v1/workflows/definitions', () => HttpResponse.json([])),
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
  expect(await screen.findByText(/Stack or backup policy changed/)).toBeVisible();
  expect(start).toBeDisabled();
});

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
    http.get('*/api/v1/workflows/definitions', () => HttpResponse.json(saved ? [saved] : [])),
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
  await user.type(await screen.findByLabelText('Name'), 'Safe update');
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
  await user.click(screen.getByRole('button', { name: 'Save workflow' }));
  const start = await screen.findByRole('button', { name: 'Run workflow' });
  expect(saved).toMatchObject({
    name: 'Safe update',
    version: 1,
    stackId: 'stack',
    backupPolicyId: 'policy',
    nodes: [{ kind: 'Backup' }, { kind: 'Delay', seconds: 30 }, { kind: 'Deploy' }, { kind: 'Health' }],
  });
  await waitFor(() => expect(start).toBeEnabled());
  await user.click(screen.getByLabelText('Name'));
  await user.keyboard('{Enter}');
  expect(submitted).toBeUndefined();
  await user.click(start);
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
    http.get('*/api/v1/workflows/definitions', () => HttpResponse.json([original])),
  );
  const { user } = show();
  await user.click(await screen.findByRole('link', { name: 'Duplicate Maintenance' }));
  expect(await screen.findByLabelText('Name')).toHaveValue('Maintenance (copy)');
  expect(screen.getByRole('button', { name: 'Save workflow' })).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Back to workflows' }));
  await user.click(await screen.findByRole('link', { name: 'Open' }));
  const name = await screen.findByLabelText('Name');
  await user.type(name, ' local');
  original = { ...original, version: 4, name: 'Remote edit' };
  act(() => fake.emit('WorkflowRunsChanged', null));
  expect(await screen.findByText(/workflow changed elsewhere/i)).toBeVisible();
  expect(name).toHaveValue('Maintenance local');
  expect(screen.getByRole('button', { name: 'Save workflow' })).toBeDisabled();
});

it('confirms deletion of the displayed revision', async () => {
  let deleted = false;
  server.use(
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    http.get('*/api/v1/workflows/definitions', () =>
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
  await user.click(await screen.findByRole('button', { name: 'Delete Maintenance' }));
  expect(deleted).toBe(false);
  await user.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Delete' }));
  await waitFor(() => expect(screen.queryByRole('link', { name: 'Open' })).not.toBeInTheDocument());
  expect(deleted).toBe(true);
});

it('links only participating Deployments and removes membership after realtime invalidation', async () => {
  let exists = true;
  server.use(
    http.get('*/api/v1/workflows/definitions', () =>
      HttpResponse.json(
        exists
          ? [
              {
                id: 'demo',
                version: 1,
                name: 'Maintenance',
                stackId: 'stack',
                backupPolicyId: 'policy',
                nodes: [{ kind: 'Backup' }, { kind: 'Deployment', deploymentId: 'api' }],
              },
            ]
          : [],
      ),
    ),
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
  expect(await screen.findByRole('link', { name: 'Maintenance' })).toHaveAttribute('href', '/workflows?workflow=demo');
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
    http.get('*/api/v1/workflows/definitions', () =>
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

it('refreshes only the affected list and reconciles both on reconnect', async () => {
  let runs = 0,
    definitions = 0;
  server.use(
    http.get('*/api/v1/workflows/runs', () => {
      runs++;
      return HttpResponse.json([]);
    }),
    http.get('*/api/v1/workflows/definitions', () => {
      definitions++;
      return HttpResponse.json([]);
    }),
  );
  show();
  await screen.findByRole('link', { name: 'New workflow' });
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

it('protects unsaved graph edits when leaving and allows explicit discard', async () => {
  server.use(http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])));
  const { user } = show('/workflows?workflow=new');
  await user.type(await screen.findByLabelText('Name'), 'Nightly backup');
  await user.click(screen.getByRole('button', { name: 'Back to workflows' }));
  const prompt = within(await screen.findByRole('dialog'));
  await user.click(prompt.getByRole('button', { name: 'Cancel' }));
  expect(screen.getByLabelText('Name')).toHaveValue('Nightly backup');
  expect(window.dispatchEvent(new Event('beforeunload', { cancelable: true }))).toBe(false);
  await user.click(screen.getByRole('button', { name: 'Back to workflows' }));
  await user.click(within(await screen.findByRole('dialog')).getByRole('button', { name: 'Discard' }));
  expect(await screen.findByRole('link', { name: 'New workflow' })).toBeVisible();
  expect(window.dispatchEvent(new Event('beforeunload', { cancelable: true }))).toBe(true);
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
    http.get('*/api/v1/workflows/definitions', () => HttpResponse.json(saved ? [saved] : [])),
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
  await user.click(await screen.findByRole('link', { name: 'New workflow' }));
  await user.type(await screen.findByLabelText('Name'), 'Audit');
  expect(screen.queryByRole('combobox', { name: 'Stack' })).not.toBeInTheDocument();
  await user.click(await screen.findByRole('button', { name: 'Run Script' }));
  await user.click(await screen.findByRole('combobox', { name: 'Script' }));
  await user.click(await screen.findByRole('option', { name: 'Smoke test' }));
  const save = screen.getByRole('button', { name: 'Save workflow' });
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
    http.get('*/api/v1/workflows/definitions', () =>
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
    http.get('*/api/v1/workflows/definitions', () => HttpResponse.json([workflow])),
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
    http.get('*/api/v1/workflows/definitions', () =>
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
  expect(screen.getByRole('button', { name: 'Save workflow' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Undo' }));
  await user.click(screen.getByRole('button', { name: 'Undo' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Run workflow' })).toBeEnabled());
});

it('allows the same Script before and after a delay and saves each occurrence', async () => {
  let saved: WorkflowDefinitionView | undefined;
  server.use(
    http.get('*/api/v1/workflows/runs', () => HttpResponse.json([])),
    http.get('*/api/v1/workflows/definitions', () => HttpResponse.json(saved ? [saved] : [])),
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
  await user.type(await screen.findByLabelText('Name'), 'Repeated checks');
  await user.click(await screen.findByRole('button', { name: 'Run Script' }));
  await user.click(await screen.findByRole('combobox', { name: 'Script' }));
  await user.click(await screen.findByRole('option', { name: 'Smoke test' }));
  await user.click(screen.getByRole('button', { name: 'Duplicate Run Script' }));
  await user.click(screen.getByRole('button', { name: 'Delay' }));
  await user.click(screen.getByRole('button', { name: 'Move Delay up' }));
  const save = screen.getByRole('button', { name: 'Save workflow' });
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
  await user.type(await screen.findByLabelText('Name'), 'Apply services');
  for (let i = 0; i < 2; i++) {
    await user.click(await screen.findByRole('button', { name: 'Apply Deployment' }));
    await user.click(await screen.findByRole('combobox', { name: 'Deployment' }));
    await user.click(await screen.findByRole('option', { name: 'API' }));
  }
  await user.click(screen.getByRole('button', { name: 'Delay' }));
  const save = screen.getByRole('button', { name: 'Save workflow' });
  expect(save).toBeDisabled();
  expect(save).toHaveAccessibleDescription(/Step 2 · Step 1 already applies/);
  await user.hover(save.parentElement!);
  expect(await screen.findByRole('tooltip')).toHaveTextContent(/Step 1 already applies this Deployment/);
  await user.unhover(save.parentElement!);
  await user.click(screen.getByRole('button', { name: 'Review step 2' }));
  expect(screen.getByRole('complementary', { name: 'Step settings' })).toHaveFocus();
  expect(await screen.findByRole('alert')).toHaveTextContent('Step 1 already applies this Deployment');
  await user.click(screen.getByRole('combobox', { name: 'Deployment' }));
  await user.click(await screen.findByRole('option', { name: 'Worker' }));
  expect(screen.getByRole('button', { name: 'Save workflow' })).toBeEnabled();
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
});
