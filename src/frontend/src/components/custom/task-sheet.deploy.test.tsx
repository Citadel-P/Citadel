import { screen } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { TaskSheet } from './task-sheet';

const task = vi.hoisted(() => ({
  kind: 'stack',
  payload: { id: 'app', stackId: 'app', releaseId: 'release', name: 'Application' },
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
                    ...(deploy ? { status: 'Applying' } : { type: 'StdOut' }),
                    progressMessage: deploy ? 'Applying deployment to local...' : 'Container web Starting',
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
  const bar = await screen.findByRole('progressbar', {
    name: deploy ? 'Applying deployment to local...' : 'Starting container web...',
  });
  const stages = screen.getByRole('navigation', { name: /stages/ });
  expect(stages).toAppearBefore(bar);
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
            : { type: 'SystemMessage', progressMessage: 'Saving Stack release...' },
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
  const healthHint = screen.queryByText(/Health checks may still be running/);
  if (deploy) expect(healthHint).not.toBeInTheDocument();
  else expect(healthHint).toBeVisible();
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
        { type: 'SystemMessage', progressMessage: 'Submitting Stack deployment to Docker...' },
        { type: 'StdOut', progressMessage: 'Saving Stack release...' },
        { type: 'CommandCompleted', exitCode: 1, message: 'Compose failed.' },
      ]),
    ),
  );
  renderCitadel(<TaskSheet type="Stack" />);
  const stages = await screen.findByRole('navigation', { name: 'Stack stages' });
  expect(await screen.findByText(/Compose failed/)).toAppearBefore(stages);
  expect(screen.queryByText(/Health checks may still be running/)).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Technical logs' })).toHaveAttribute('aria-expanded', 'false');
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
  const error = await screen.findByText(/Could not save result/);
  const stages = screen.getByRole('navigation', { name: 'Deployment stages' });
  expect(error).toAppearBefore(stages);
  expect(stages).toHaveTextContent('Deploy — completed');
  expect(stages).toHaveTextContent('Save — failed');
  expect(deploy).toHaveBeenCalledOnce();
});
