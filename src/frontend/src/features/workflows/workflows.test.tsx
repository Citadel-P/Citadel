import { act, screen, within, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import type { WorkflowRunView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { server } from '@/test/server';
import { Workflows } from './index';
import { ActiveStackWorkflow } from './runs';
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
  return renderCitadel(<Workflows />, {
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
  const { user } = show();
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
  expect(screen.getByText(run.backupPolicyId)).toBeVisible();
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
  const { user } = show();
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
  const { user } = show();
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
  const { user } = show();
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
  const { user } = show();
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
    const { user, queryClient } = show();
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
