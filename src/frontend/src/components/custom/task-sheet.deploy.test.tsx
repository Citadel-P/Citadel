import { screen } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { TaskSheet } from './task-sheet';

const task = vi.hoisted(() => ({
  kind: 'stack',
  payload: { id: 'app', stackId: 'app', releaseId: 'release', name: 'Application', platformName: 'p-01' },
}));
vi.mock('@/lib/atoms', async (original) => ({
  ...(await original<typeof import('@/lib/atoms')>()),
  useTaskSheet: () => ({ state: { open: true, task }, close: vi.fn() }),
}));
vi.mock('@/lib/monaco', () => ({ MonacoDiff: () => null, MonacoEditor: () => null }));

it.each([
  ['stack', 'stacks/apply'],
  ['stackRollback', 'stacks/rollback'],
  ['deploy', 'deployments/apply'],
])('shows reported %s activity and policy findings without inventing a percentage', async (kind, path) => {
  task.kind = kind;
  const deploy = kind === 'deploy';
  const encoder = new TextEncoder();
  let stream!: ReadableStreamDefaultController<Uint8Array>;
  const start = vi.fn(
    () =>
      new HttpResponse(
        new ReadableStream<Uint8Array>({
          start(controller) {
            stream = controller;
            controller.enqueue(
              encoder.encode(
                JSON.stringify([
                  {
                    type: 'PolicyFinding',
                    policyViolation: true,
                    progressMessage: 'Review the memory limit.',
                    exitCode: 0,
                  },
                  {
                    ...(deploy ? { status: 'Applying' } : { type: 'SystemMessage', stage: 'apply' }),
                    progressMessage: deploy
                      ? 'Applying deployment to local...'
                      : 'Submitting Stack deployment to Docker...',
                    exitCode: 0,
                  },
                ]).slice(0, -1),
              ),
            );
          },
        }),
      ),
  );
  server.use(http.post('http://localhost/api/v1/' + path, start));
  const { user } = renderCitadel(<TaskSheet type={deploy ? 'Deployment' : 'Stack'} />);
  if (!deploy) {
    const label = kind === 'stackRollback' ? 'Restoring the selected release…' : 'Deploying services to Docker…';
    expect(await screen.findByRole('progressbar', { name: label })).not.toHaveAttribute('aria-valuenow');
    stream.enqueue(encoder.encode(',{"type":"StdOut","progressMessage":"Container web Starting","exitCode":0}'));
  }
  const bar = await screen.findByRole('progressbar', {
    name: deploy ? 'Applying deployment to local...' : 'Starting container web...',
  });
  const stages = screen.getByRole('navigation', { name: /stages/ });
  expect(stages).toAppearBefore(bar);
  const action = kind === 'stackRollback' ? 'Roll back Stack' : deploy ? 'Apply Deployment' : 'Deploy Stack';
  expect(screen.getByRole('heading', { name: 'Application' })).toBeVisible();
  expect(screen.getByText(action + ' · p-01')).toBeVisible();
  expect(screen.getByText('Running')).toBeVisible();
  expect(screen.getByTitle('Elapsed time')).toHaveTextContent(/s$/);
  expect(stages.querySelector('[aria-current]')).toHaveTextContent(kind === 'stackRollback' ? 'Rollback' : 'Deploy');
  expect(bar).not.toHaveAttribute('aria-valuenow');
  expect(screen.getByText('Review the memory limit.')).toBeVisible();
  const logs = screen.getByRole('button', { name: 'Technical logs' });
  expect(logs).toHaveAttribute('aria-expanded', 'false');
  await user.click(logs);
  expect(logs).toHaveAttribute('aria-expanded', 'true');
  expect(screen.queryByRole('button', { name: 'Search logs' })).not.toBeInTheDocument();
  await user.click(logs);
  expect(screen.queryByRole('button', { name: 'Cancel' })).not.toBeInTheDocument();
  stream.enqueue(
    encoder.encode(
      ',' +
        JSON.stringify(
          deploy
            ? { status: 'Saving', progressMessage: 'Saving deployment result...' }
            : { type: 'SystemMessage', stage: 'save', progressMessage: 'Saving Stack release...' },
        ),
    ),
  );
  expect(await screen.findByRole('progressbar', { name: /Saving/ })).not.toHaveAttribute('aria-valuenow');
  expect(stages.querySelector('[aria-current]')).toHaveTextContent('Save');
  stream.enqueue(
    encoder.encode(
      ',' +
        JSON.stringify({
          type: 'CommandCompleted',
          status: 'Completed',
          stackStatus: 'Healthy',
          exitCode: 0,
          progressMessage: 'Operation finished.',
        }) +
        ']',
    ),
  );
  stream.close();
  const result = await screen.findByText('Operation finished.');
  expect(result).toBeVisible();
  expect(screen.queryByText(/Health checks may still be running/)).not.toBeInTheDocument();
  expect(result.closest('.bg-status-success-subtle')).toBeNull();
  expect(screen.getByText('Succeeded')).toBeVisible();
  expect(screen.getByText('1 policy finding')).toBeVisible();
  expect(screen.queryByText('Warnings')).not.toBeInTheDocument();
  expect(result).toAppearBefore(stages);
  expect(stages).toAppearBefore(logs);
  expect(screen.queryByRole('progressbar')).not.toBeInTheDocument();
  expect(screen.getByText('Review the memory limit.')).toBeVisible();
  expect(stages.querySelector('[aria-current]')).toBeNull();
  expect(stages).toHaveTextContent('Save — completed');
  expect(start).toHaveBeenCalledOnce();
});

it('keeps an explicit error on the failing stage and ignores milestone text from Compose', async () => {
  task.kind = 'stack';
  server.use(
    http.post('http://localhost/api/v1/stacks/apply', () =>
      HttpResponse.json([
        { type: 'SystemMessage', stage: 'apply', progressMessage: 'Starting Docker...' },
        { type: 'StdOut', progressMessage: 'Saving Stack release...' },
        { type: 'CommandCompleted', exitCode: 1, message: 'Compose failed.' },
      ]),
    ),
  );
  const { user } = renderCitadel(<TaskSheet type="Stack" />);
  const stages = await screen.findByRole('navigation', { name: 'Stack stages' });
  expect(await screen.findByText(/Compose failed/, { selector: '[role="alert"]' })).toAppearBefore(stages);
  expect(screen.queryByText(/Health checks may still be running/)).not.toBeInTheDocument();
  const logs = screen.getByRole('button', { name: 'Technical logs' });
  expect(logs).toHaveAttribute('aria-expanded', 'true');
  await user.click(logs);
  expect(logs).toHaveAttribute('aria-expanded', 'false');
  expect(stages).toHaveTextContent('Deploy — failed');
  expect(stages).toHaveTextContent('Save — upcoming');
});

it('marks a failed save without retrying the deployment', async () => {
  task.kind = 'deploy';
  const deploy = vi.fn(() =>
    HttpResponse.json([
      { status: 'Applying', progressMessage: 'Deploying...' },
      { status: 'Saving', progressMessage: 'Saving deployment result...' },
      { errorMessage: 'Could not save result.' },
    ]),
  );
  server.use(http.post('http://localhost/api/v1/deployments/apply', deploy));
  renderCitadel(<TaskSheet type="Deployment" />);
  const error = await screen.findByText(/Could not save result/, { selector: '[role="alert"]' });
  const stages = screen.getByRole('navigation', { name: 'Deployment stages' });
  expect(error).toAppearBefore(stages);
  expect(stages).toHaveTextContent('Deploy — completed');
  expect(stages).toHaveTextContent('Save — failed');
  expect(deploy).toHaveBeenCalledOnce();
});

it('separates a successful Stack apply from grouped, collapsible policy findings', async () => {
  task.kind = 'stack';
  const cgroup =
    'cgroup: Citadel could not verify a private namespace for this service. Set `cgroup: private` in the Compose service definition.';
  const privileges =
    'security_opt: this service lacks no-new-privileges. Add "no-new-privileges:true" to its security_opt list.';
  const findings = ['counter', 'redis'].flatMap((service) => [
    { type: 'PolicyFinding', service, progressMessage: `Service ${service}: ${cgroup}`, severity: 'warning' },
    { type: 'PolicyFinding', service, progressMessage: privileges, severity: 'warning' },
  ]);
  server.use(
    http.post('*/api/v1/stacks/apply', () =>
      HttpResponse.json([
        ...findings,
        findings[0],
        {
          type: 'CommandCompleted',
          exitCode: 0,
          stackStatus: 'Healthy',
          progressMessage: 'Stack applied with 4 policy findings.',
        },
      ]),
    ),
  );
  const { user } = renderCitadel(<TaskSheet type="Stack" />);
  const result = await screen.findByText('Stack applied successfully.');
  expect(result.closest('.bg-status-success-subtle')).toBeNull();
  expect(screen.getByText('Succeeded')).toBeVisible();
  const dialog = screen.getByRole('dialog');
  expect(dialog.querySelectorAll('.bg-status-warning-subtle')).toHaveLength(1);
  expect(screen.getByRole('heading', { name: 'Application' })).toBeVisible();
  const summary = screen.getByText('4 policy findings across 2 services');
  expect(screen.getAllByText('2 findings')).toHaveLength(2);
  expect(screen.getByText('counter')).toAppearBefore(screen.getByText('redis'));
  expect(screen.getAllByText('cgroup: private')).toHaveLength(2);
  expect(screen.getAllByText('no-new-privileges:true')).toHaveLength(2);
  await user.click(summary);
  expect(screen.getByText('redis')).not.toBeVisible();
  await user.click(summary);
  expect(screen.getByText('redis')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Technical logs' }));
  expect(await screen.findAllByText(/Citadel could not verify a private namespace/)).not.toHaveLength(0);
});

it('preserves a blocked apply and Swarm-specific guidance', async () => {
  task.kind = 'stack';
  const warning = 'security_opt: Docker stack deploy cannot enforce no-new-privileges for a Swarm Stack.';
  server.use(
    http.post('*/api/v1/stacks/apply', () =>
      HttpResponse.json([
        { type: 'PolicyFinding', progressMessage: 'Service worker: ' + warning },
        { type: 'CommandCompleted', exitCode: 1, stackStatus: 'Failed', message: 'Blocked by policy.' },
      ]),
    ),
  );
  renderCitadel(<TaskSheet type="Stack" />);
  expect(
    (await screen.findByText('Blocked by policy.', { selector: '[role="alert"]' })).closest('.bg-status-danger-subtle'),
  ).toBeVisible();
  expect(screen.getByText(warning)).toBeVisible();
  expect(screen.queryByText('no-new-privileges:true')).toBeNull();
});

it('retains early findings through long Compose output and keeps unrelated warnings visible', async () => {
  task.kind = 'stackRollback';
  server.use(
    http.post('*/api/v1/stacks/rollback', () =>
      HttpResponse.json([
        { type: 'PolicyFinding', service: 'api', progressMessage: 'Set a CPU limit.' },
        { type: 'StdErr', severity: 'warning', progressMessage: 'Image pull skipped.' },
        ...Array.from({ length: 2010 }, (_, i) => ({ type: 'StdOut', progressMessage: 'log ' + i })),
        { type: 'StdErr', severity: 'warning', progressMessage: 'Image metadata unavailable.' },
        {
          type: 'CommandCompleted',
          exitCode: 0,
          stackStatus: 'Healthy',
          progressMessage: 'Stack rolled back with 1 policy finding.',
        },
      ]),
    ),
  );
  const { user } = renderCitadel(<TaskSheet type="Stack" />);
  expect(await screen.findByText('Stack rolled back successfully.')).toBeVisible();
  expect(screen.getByText('Set a CPU limit.')).toBeVisible();
  expect(screen.getByText('Image pull skipped.')).toBeVisible();
  expect(screen.getByText('Image metadata unavailable.')).toBeVisible();
  expect(screen.getByText('Succeeded With Warnings')).toBeVisible();
  const summary = screen.getByText('2 warnings');
  await user.click(summary);
  expect(screen.getByText('Image pull skipped.')).not.toBeVisible();
  expect(screen.getByText('Set a CPU limit.')).toBeVisible();
  await user.click(summary);
  expect(screen.getByText('Image metadata unavailable.')).toBeVisible();
});

it('respects masked service names in Stack findings', async () => {
  task.kind = 'stack';
  server.use(
    http.post('*/api/v1/stacks/apply', () =>
      HttpResponse.json([
        { type: 'PolicyFinding', service: 'private-api', progressMessage: 'Service ********: Set a CPU limit.' },
        { type: 'PolicyFinding', service: 'private-db', progressMessage: 'Sensitive output hidden.' },
        {
          type: 'CommandCompleted',
          exitCode: 0,
          stackStatus: 'Healthy',
          progressMessage: 'Stack applied with 2 policy findings.',
        },
      ]),
    ),
  );
  renderCitadel(<TaskSheet type="Stack" />);
  expect(await screen.findByText('Stack applied successfully.')).toBeVisible();
  expect(screen.getByText('********')).toBeVisible();
  expect(screen.getByText('Set a CPU limit.')).toBeVisible();
  expect(screen.queryByText(/private-api|private-db/)).toBeNull();
});

it('separates unscoped findings from the preceding service', async () => {
  task.kind = 'stack';
  server.use(
    http.post('*/api/v1/stacks/apply', () =>
      HttpResponse.json([
        { type: 'PolicyFinding', service: 'api', progressMessage: 'Set a CPU limit.' },
        { type: 'PolicyFinding', progressMessage: 'Check stack permissions.' },
        {
          type: 'CommandCompleted',
          exitCode: 0,
          stackStatus: 'Healthy',
          progressMessage: 'Stack applied with 2 policy findings.',
        },
      ]),
    ),
  );
  renderCitadel(<TaskSheet type="Stack" />);
  expect(await screen.findByText('Stack applied successfully.')).toBeVisible();
  expect(screen.getByText('Other findings').parentElement?.nextElementSibling).toHaveTextContent(
    'Check stack permissions.',
  );
});

it.each([0, 1])('keeps the reported finding count when only %i details arrive', async (received) => {
  task.kind = 'deploy';
  server.use(
    http.post('*/api/v1/deployments/apply', () =>
      HttpResponse.json([
        ...Array.from({ length: received }, () => ({ policyViolation: true, progressMessage: 'Set a CPU limit.' })),
        { status: 'Completed', progressMessage: 'Deployment applied with 2 policy findings.' },
      ]),
    ),
  );
  renderCitadel(<TaskSheet type="Deployment" />);
  expect(await screen.findByText('Deployment applied successfully.')).toBeVisible();
  expect(screen.getByText('2 policy findings').closest('.bg-status-warning-subtle')).toBeVisible();
  expect(screen.getByText(/Open Activities/)).toBeVisible();
  if (received) expect(screen.getByText('Set a CPU limit.')).toBeVisible();
});
