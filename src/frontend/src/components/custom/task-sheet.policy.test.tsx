import { screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { toast } from 'sonner';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { TaskSheet } from './task-sheet';

vi.mock('@/lib/atoms', () => ({
  useTaskSheet: () => ({
    state: {
      open: true,
      task: { kind: 'swarmService', payload: { id: 'api', name: 'API', action: 'scale', replicas: 3 } },
    },
    close: vi.fn(),
  }),
}));
vi.mock('@/lib/monaco', () => ({ MonacoDiff: () => null, MonacoEditor: () => null }));
vi.mock('@/components/custom/log-viewer', () => ({
  LogViewer: ({ logs }: { logs: { message: string }[] }) => (
    <ul>
      {logs.map((line, i) => (
        <li key={i}>{line.message}</li>
      ))}
    </ul>
  ),
}));

const accepted = 'Scale accepted with 1 policy finding. Rollout in progress.';
const failed = 'Service rollout failed.';
const violation = 'Set the memory ceiling on the service.';

it('shows live Swarm activity without policy findings and keeps acceptance distinct from completion', async () => {
  const encoder = new TextEncoder();
  let stream!: ReadableStreamDefaultController<Uint8Array>;
  server.use(
    http.post(
      '*/api/v1/swarmServices/api/scale',
      () =>
        new HttpResponse(
          new ReadableStream<Uint8Array>({
            start(controller) {
              stream = controller;
              controller.enqueue(encoder.encode('[{"stage":"Scaling","message":"Scaling to 3 replicas."}'));
            },
          }),
        ),
    ),
  );
  renderCitadel(<TaskSheet type="SwarmService" />);
  expect(await screen.findByRole('progressbar', { name: 'Scaling to 3 replicas.' })).not.toHaveAttribute(
    'aria-valuenow',
  );
  expect(screen.getByRole('heading', { name: 'API' })).toBeVisible();
  expect(screen.getByText(/Scale service/)).toBeVisible();
  const message = 'Scale accepted. Rollout in progress.';
  stream.enqueue(
    encoder.encode(',' + JSON.stringify({ stage: 'Accepted', message, isCompleted: true, isWarning: true }) + ']'),
  );
  stream.close();
  expect(await screen.findByText(message, { selector: '[role="status"]' })).toBeVisible();
  expect(screen.getByText('Accepted')).toBeVisible();
  expect(screen.queryByText(/Succeeded/)).toBeNull();
  expect(screen.queryByRole('progressbar')).toBeNull();
  expect(screen.getByRole('button', { name: 'Technical logs' })).toHaveAttribute('aria-expanded', 'false');
});

it.each([
  { terminal: { stage: 'Accepted', message: accepted, isCompleted: true, isWarning: true }, expected: accepted },
  { terminal: { stage: 'Failed', errorMessage: failed }, expected: failed },
  { terminal: null, expected: /stream ended before Citadel confirmed/i },
])('shows the reported outcome and keeps earlier policy evidence ($expected)', async ({ terminal, expected }) => {
  const success = vi.spyOn(toast, 'success').mockClear();
  const warning = vi.spyOn(toast, 'warning').mockClear();
  server.use(
    http.post('*/api/v1/swarmServices/api/scale', () =>
      HttpResponse.json([
        { stage: 'PolicyFinding', message: violation, isWarning: true },
        ...(terminal ? [terminal] : []),
      ]),
    ),
  );
  renderCitadel(<TaskSheet type="SwarmService" />);
  expect(
    await screen.findByText(expected, {
      selector: terminal?.stage === 'Accepted' ? '[role="status"]' : '[role="alert"]',
    }),
  ).toBeVisible();
  expect(screen.getByText(violation, { selector: '.bg-status-warning-subtle *' })).toBeVisible();
  if (terminal?.stage === 'Accepted') await waitFor(() => expect(warning).toHaveBeenCalledWith(accepted));
  else expect(warning).not.toHaveBeenCalled();
  expect(success).not.toHaveBeenCalled();
});

it('distinguishes a completed Swarm rollout with advisory findings from acceptance', async () => {
  const success = vi.spyOn(toast, 'success').mockClear();
  server.use(
    http.post('*/api/v1/swarmServices/api/scale', () =>
      HttpResponse.json([
        { stage: 'PolicyFinding', message: violation, isWarning: true },
        { stage: 'Completed', message: 'Service rollout completed with 1 policy finding.', isCompleted: true },
      ]),
    ),
  );
  renderCitadel(<TaskSheet type="SwarmService" />);
  expect(await screen.findByText('Service rollout completed successfully.')).toBeVisible();
  expect(screen.getByText('Succeeded')).toBeVisible();
  expect(screen.getByText(violation).closest('.bg-status-warning-subtle')).toBeVisible();
  await waitFor(() => expect(success).toHaveBeenCalledWith('Service rollout completed with 1 policy finding.'));
});

it('keeps Swarm operational warnings and notices visible alongside findings', async () => {
  const warning = vi.spyOn(toast, 'warning').mockClear();
  const outcome = 'Service rollout completed with 1 policy finding.';
  server.use(
    http.post('*/api/v1/swarmServices/api/scale', () =>
      HttpResponse.json([
        { stage: 'AdmissionNotice', message: 'A memory limit was applied.' },
        { stage: 'PolicyFinding', message: violation, isWarning: true },
        { stage: 'Warning', message: 'Image digest unavailable.', isWarning: true },
        { stage: 'Completed', message: outcome, isCompleted: true },
      ]),
    ),
  );
  renderCitadel(<TaskSheet type="SwarmService" />);
  expect(await screen.findByText('Service rollout completed successfully.')).toBeVisible();
  expect(screen.getByText('Succeeded With Warnings')).toBeVisible();
  expect(screen.getByText('Image digest unavailable.')).toBeVisible();
  expect(screen.getByText('A memory limit was applied.')).toBeVisible();
  expect(screen.getByText(violation)).toBeVisible();
  await waitFor(() => expect(warning).toHaveBeenCalledWith(outcome));
});
