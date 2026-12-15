import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { toast } from 'sonner';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { TaskSheet } from './task-sheet';

const task = vi.hoisted(() => ({ kind: 'backupRun', payload: { id: 'policy', name: 'Daily', trigger: 'Manual' } }));
vi.mock('@/lib/atoms', async (original) => ({
  ...(await original<typeof import('@/lib/atoms')>()),
  useTaskSheet: () => ({ state: { open: true, task }, close: vi.fn() }),
}));
vi.mock('@/lib/monaco', () => ({ MonacoDiff: () => null, MonacoEditor: () => null }));

beforeEach(() => {
  task.kind = 'backupRun';
});
afterEach(() => vi.restoreAllMocks());

const backupUrl = 'http://localhost/api/v1/backupPolicies/policy/run';
const restoreUrl = 'http://localhost/api/v1/backupRuns/policy/restoreVolume/run';
const transfer = {
  runId: 'run',
  stream: 'stdout',
  message: '{"message_type":"status","percent_done":1,"files_done":4,"bytes_done":512,"total_bytes":512}',
};

it('shows live file progress, then reads the committed run once for the final summary and warnings', async () => {
  const warning = vi.spyOn(toast, 'warning');
  const success = vi.spyOn(toast, 'success');
  let stream!: ReadableStreamDefaultController<Uint8Array>;
  const encoder = new TextEncoder();
  const detail = vi.fn(() =>
    HttpResponse.json({
      id: 'run',
      status: 'SucceededWithWarnings',
      filesProcessed: 4,
      snapshotAvailability: 'Available',
      warnings: ['Retention failed'],
    }),
  );
  server.use(
    http.post(
      backupUrl,
      () =>
        new HttpResponse(
          new ReadableStream<Uint8Array>({
            start(controller) {
              stream = controller;
              const partial = { ...transfer, message: '{"message_type":"status","percent_done":0.5}' };
              controller.enqueue(encoder.encode('[{"runId":"run","status":"Running"},' + JSON.stringify(partial)));
            },
          }),
        ),
    ),
    http.get('http://localhost/api/v1/backupRuns/run', detail),
  );
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  await waitFor(() => expect(screen.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '50'));
  stream.enqueue(encoder.encode(',' + JSON.stringify(transfer)));
  await waitFor(() => expect(screen.getByRole('progressbar')).toHaveAttribute('aria-valuenow', '100'));
  expect(screen.getByText(/4 files/)).toBeVisible();
  expect(screen.getByText('Running')).toBeVisible();
  expect(detail).not.toHaveBeenCalled();
  expect(success).not.toHaveBeenCalled();
  stream.enqueue(encoder.encode(',{"runId":"run","status":"SucceededWithWarnings"}]'));
  stream.close();
  expect(await screen.findByText('Retention failed')).toBeVisible();
  expect(screen.getByText('Available')).toBeVisible();
  expect(screen.queryByRole('progressbar')).not.toBeInTheDocument();
  expect(detail).toHaveBeenCalledOnce();
  await waitFor(() => expect(warning).toHaveBeenCalledOnce());
  expect(success).not.toHaveBeenCalled();
});

it('separates activity from measured progress across sources, summaries and retention', async () => {
  let stream!: ReadableStreamDefaultController<Uint8Array>;
  const encoder = new TextEncoder();
  const send = (item: object) => stream.enqueue(encoder.encode(',' + JSON.stringify(item)));
  server.use(
    http.post(
      backupUrl,
      () =>
        new HttpResponse(
          new ReadableStream<Uint8Array>({
            start(controller) {
              stream = controller;
              controller.enqueue(encoder.encode('[{"runId":"run","status":"Preparing"}'));
            },
          }),
        ),
    ),
    http.get('http://localhost/api/v1/backupRuns/run', () => HttpResponse.json({ status: 'Succeeded' })),
  );
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  const stage = async (label: string) => {
    await waitFor(() => expect(screen.getByText(label).closest('li')).toHaveAttribute('aria-current', 'step'));
    expect(screen.queryByRole('progressbar')).not.toBeInTheDocument();
    expect(screen.queryByText(/^\d+%$/)).not.toBeInTheDocument();
  };
  await stage('Prepare');
  send({ runId: 'run', status: 'Running' });
  await stage('Snapshot');
  // Restic 0.18.1 emitted only this status and a summary for one 818 KiB file.
  const small = {
    ...transfer,
    message:
      '{"message_type":"status","percent_done":1,"total_files":1,"files_done":1,"total_bytes":837632,"bytes_done":837632}',
  };
  const summary = {
    ...transfer,
    message: '{"message_type":"summary","total_files_processed":1,"total_bytes_processed":837632}',
  };
  send(small);
  expect(await screen.findByText(/1 file · 818/i)).toBeVisible();
  await stage('Snapshot');
  send(summary);
  expect(await screen.findByText(/Last snapshot · 1 file · 818/i)).toBeVisible();
  send({ ...transfer, message: '{"message_type":"status","percent_done":0.25}' });
  expect(await screen.findByRole('progressbar', { name: 'Current transfer' })).toHaveAttribute('aria-valuenow', '25');
  send(summary);
  send(small);
  expect(await screen.findByText(/1 file · 818/i)).toBeVisible();
  await stage('Snapshot');
  send(summary);
  send({ runId: 'run', status: 'ApplyingRetention' });
  await stage('Retention');
  expect(screen.getByText(/Last snapshot · 1 file · 818/i)).toBeVisible();
  send({ runId: 'run', status: 'Succeeded' });
  stream.enqueue(encoder.encode(']'));
  stream.close();
  await waitFor(() => expect(screen.queryByRole('navigation', { name: 'Backup stages' })).not.toBeInTheDocument());
  expect(screen.queryByRole('progressbar')).not.toBeInTheDocument();
});

it('never treats a disconnected transfer at 100% as a completed run', async () => {
  const success = vi.spyOn(toast, 'success');
  server.use(http.post(backupUrl, () => HttpResponse.json([transfer])));
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(await screen.findByText(/Check Runs before retrying/)).toBeVisible();
  expect(success).not.toHaveBeenCalled();
  expect(screen.queryByRole('progressbar')).not.toBeInTheDocument();
});

it.each(['Cancelled', 'Interrupted'])('keeps a %s restore distinct from a successful stream', async (status) => {
  task.kind = 'backupRestoreRun';
  const success = vi.spyOn(toast, 'success');
  server.use(
    http.post(restoreUrl, () => HttpResponse.json([{ restoreRunId: 'restore', status }])),
    http.get('http://localhost/api/v1/backupRestoreRuns/restore', () =>
      HttpResponse.json({ status, targetVolumeName: 'recovered', overwriteExisting: false }),
    ),
  );
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(await screen.findByText('recovered')).toBeVisible();
  expect(screen.getByText(status === 'Cancelled' ? 'Run cancelled' : 'Run failed')).toBeVisible();
  expect(success).not.toHaveBeenCalled();
});

it.each([
  ['backupRun', backupUrl, 'backupRuns/active/cancel'],
  ['backupRestoreRun', restoreUrl, 'backupRestoreRuns/active/cancel'],
  ['scriptRun', 'http://localhost/api/v1/scripts/policy/run', 'scripts/policy/runs/active/cancel'],
])('requests cancellation once for the live %s and waits for its outcome', async (kind, url, path) => {
  task.kind = kind;
  const restore = kind === 'backupRestoreRun';
  const script = kind === 'scriptRun';
  Object.assign(task.payload, { canCancel: restore, mode: 'run' });
  const success = vi.spyOn(toast, 'success');
  const cancel = vi.fn(() => new HttpResponse(null, { status: 204 }));
  const encoder = new TextEncoder();
  let stream!: ReadableStreamDefaultController<Uint8Array>;
  const event = (status: string) => JSON.stringify({ [restore ? 'restoreRunId' : 'runId']: 'active', status });
  const start = vi.fn(
    () =>
      new HttpResponse(
        new ReadableStream<Uint8Array>({
          start(controller) {
            stream = controller;
            controller.enqueue(encoder.encode('[' + event('Running')));
          },
        }),
      ),
  );
  server.use(
    http.post(url, start),
    http.post('http://localhost/api/v1/' + path, cancel),
    http.get('http://localhost/api/v1/' + (restore ? 'backupRestoreRuns' : 'backupRuns') + '/active', () =>
      HttpResponse.json({ status: 'Cancelled' }),
    ),
  );
  const { user } = renderCitadel(<TaskSheet type={script ? 'Script' : 'BackupPolicy'} />);
  await user.click(await screen.findByRole('button', { name: 'Cancel' }));
  if (script) expect(screen.getByText('Execute').closest('li')).toHaveAttribute('aria-current', 'step');
  if (restore) {
    expect(cancel).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Cancel restore' }));
  }
  expect(await screen.findByRole('button', { name: 'Cancellation requested' })).toBeDisabled();
  expect(cancel).toHaveBeenCalledOnce();
  expect(start).toHaveBeenCalledOnce();
  stream.enqueue(encoder.encode(',' + event('Cancelled') + ']'));
  stream.close();
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Cancellation requested' })).not.toBeInTheDocument());
  expect(success).not.toHaveBeenCalled();
});

it('keeps restore-only permissions separate from cancellation', async () => {
  task.kind = 'backupRestoreRun';
  Object.assign(task.payload, { canCancel: false });
  let stream!: ReadableStreamDefaultController<Uint8Array>;
  server.use(
    http.post(
      restoreUrl,
      () =>
        new HttpResponse(
          new ReadableStream<Uint8Array>({
            start(controller) {
              stream = controller;
              controller.enqueue(new TextEncoder().encode('[{"restoreRunId":"other","status":"Running"}'));
            },
          }),
        ),
    ),
  );
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(await screen.findByText('Running')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Cancel' })).not.toBeInTheDocument();
  stream.close();
});

it('tracks preparation and saving separately from restore transfers and waits for confirmation', async () => {
  task.kind = 'backupRestoreRun';
  Object.assign(task.payload, { canCancel: true });
  const encoder = new TextEncoder();
  let stream!: ReadableStreamDefaultController<Uint8Array>;
  const frame = (status: string) => JSON.stringify({ restoreRunId: 'restore', status });
  server.use(
    http.post(
      restoreUrl,
      () =>
        new HttpResponse(
          new ReadableStream<Uint8Array>({
            start(controller) {
              stream = controller;
              stream.enqueue(encoder.encode('[' + frame('Preparing')));
            },
          }),
        ),
    ),
    http.get('http://localhost/api/v1/backupRestoreRuns/restore', () => HttpResponse.json({ status: 'Succeeded' })),
  );
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  const stages = await screen.findByRole('navigation', { name: 'Restore stages' });
  expect(stages.querySelector('[aria-current]')).toHaveTextContent('Prepare');
  expect(await screen.findByRole('button', { name: 'Cancel' })).toBeVisible();
  stream.enqueue(encoder.encode(',' + frame('Running') + ',' + JSON.stringify({ message: transfer.message })));
  await waitFor(() => expect(stages.querySelector('[aria-current]')).toHaveTextContent('Restore'));
  expect(screen.queryByRole('progressbar')).not.toBeInTheDocument();
  stream.enqueue(encoder.encode(',' + frame('Processing')));
  await waitFor(() => expect(stages.querySelector('[aria-current]')).toHaveTextContent('Save'));
  expect(screen.queryByRole('button', { name: 'Cancel' })).not.toBeInTheDocument();
  expect(screen.queryByText('Succeeded')).not.toBeInTheDocument();
  stream.enqueue(encoder.encode(',' + frame('Succeeded') + ']'));
  stream.close();
  expect(await screen.findByText('Succeeded')).toBeVisible();
});

it.each([
  ['backupRun', backupUrl, 'backupRuns', 'BackupRunInfoUpdated'],
  ['backupRestoreRun', restoreUrl, 'backupRestoreRuns', 'BackupRestoreRunInfoUpdated'],
])(
  'follows the same %s after a stream disconnect without repeating the POST',
  async (kind, url, resource, eventName) => {
    task.kind = kind;
    const restore = kind === 'backupRestoreRun';
    Object.assign(task.payload, { canCancel: !restore, policyId: 'policy' });
    const connection = new FakeRealtimeConnection();
    const run = {
      id: 'existing',
      ...(restore ? { backupRunId: 'original', targetVolumeName: 'restore-target' } : { backupPolicyId: 'policy' }),
      status: 'Running',
      completedAt: null,
    };
    const start = vi.fn(() => HttpResponse.json([{ [restore ? 'restoreRunId' : 'runId']: run.id, status: 'Running' }]));
    const detail = vi.fn(() => HttpResponse.json(run));
    const path = 'http://localhost/api/v1/' + resource + '/existing';
    server.use(
      http.post(url, start),
      http.get(path, detail),
      http.get(path + '/logs', () => HttpResponse.json({ logs: '' })),
    );
    const { queryClient } = renderCitadel(<TaskSheet type="BackupPolicy" />, {
      groups: { connectionFactory: () => connection },
    });
    const history = [
      restore ? 'listBackupRestoreRuns' : 'listBackupRuns',
      { query: { policyId: 'policy', limit: 50 } },
    ];
    queryClient.setQueryData(history, { data: { runs: [run] } });
    expect(await screen.findByText(/Tracking the saved run status/)).toBeVisible();
    expect(queryClient.getQueryState(history)?.isInvalidated).toBe(false);
    expect(screen.queryByText('Run status unavailable')).not.toBeInTheDocument();
    expect(!!screen.queryByRole('button', { name: 'Cancel' })).toBe(!restore);
    await waitFor(() => expect(connection.listenerCount(eventName)).toBeGreaterThan(0));
    const failed = {
      ...run,
      status: 'Failed',
      errorMessage: 'The S3 repository check timed out.',
      completedAt: '2026-12-15T22:18:06Z',
    };
    act(() => connection.emit(eventName, { ...failed, id: 'unrelated' }, 'update'));
    expect(screen.getByText('Running')).toBeVisible();
    act(() => connection.emit(eventName, failed, 'update'));
    expect(await screen.findByText(failed.errorMessage)).toBeVisible();
    await waitFor(() => expect(queryClient.getQueryState(history)?.isInvalidated).toBe(true));
    expect(screen.queryByText(/Tracking the saved run status/)).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Cancel' })).not.toBeInTheDocument();
    expect(start).toHaveBeenCalledOnce();
    expect(detail).toHaveBeenCalledOnce();
  },
);

it('recovers a committed backup after a network error and discards stale transfer progress', async () => {
  let stream!: ReadableStreamDefaultController<Uint8Array>;
  const start = vi.fn(
    () =>
      new HttpResponse(
        new ReadableStream<Uint8Array>({
          start(controller) {
            stream = controller;
            controller.enqueue(
              new TextEncoder().encode(
                '[{"runId":"run","status":"Running"}\n, ' +
                  JSON.stringify({ ...transfer, message: '{"message_type":"status","percent_done":0.5}' }),
              ),
            );
          },
        }),
      ),
  );
  server.use(
    http.post(backupUrl, start),
    http.get('http://localhost/api/v1/backupRuns/run', () =>
      HttpResponse.json({
        id: 'run',
        backupPolicyId: 'policy',
        status: 'Succeeded',
        snapshotAvailability: 'Available',
        completedAt: '2026-12-15T22:18:06Z',
      }),
    ),
    http.get('http://localhost/api/v1/backupRuns/run/logs', () => HttpResponse.json({ logs: '' })),
  );
  renderCitadel(<TaskSheet type="BackupPolicy" />, { groups: { realtimeTransport: undefined } });
  expect(await screen.findByRole('progressbar')).toHaveAttribute('aria-valuenow', '50');
  stream.error(new Error('network error'));
  expect(await screen.findByText('Available')).toBeVisible();
  expect(screen.queryByRole('progressbar')).not.toBeInTheDocument();
  expect(screen.queryByText('network error')).not.toBeInTheDocument();
  expect(start).toHaveBeenCalledOnce();
});

it('refreshes only an active disconnected run when realtime is unavailable', async () => {
  vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
  try {
    const run = { id: 'existing', backupPolicyId: 'policy', status: 'Running', completedAt: null };
    const start = vi.fn(() => HttpResponse.json([{ runId: run.id, status: 'Queued' }]));
    const detail = vi
      .fn()
      .mockImplementationOnce(() => HttpResponse.json(run))
      .mockImplementationOnce(() => new HttpResponse(null, { status: 503 }))
      .mockImplementation(() =>
        HttpResponse.json({
          ...run,
          status: 'Failed',
          completedAt: '2026-12-15T22:18:06Z',
          errorMessage: 'Repository unreachable',
        }),
      );
    server.use(
      http.post(backupUrl, start),
      http.get('http://localhost/api/v1/backupRuns/existing', detail),
      http.get('http://localhost/api/v1/backupRuns/existing/logs', () => HttpResponse.json({ logs: '' })),
    );
    const { queryClient } = renderCitadel(<TaskSheet type="BackupPolicy" />, {
      groups: { realtimeTransport: undefined },
    });
    const policy = ['getBackupPolicy', { id: 'policy' }];
    const other = ['getBackupPolicy', { id: 'other' }];
    queryClient.setQueryData(policy, { data: { status: 'Processing' } });
    queryClient.setQueryData(other, { data: { status: 'Processing' } });
    expect(await screen.findByText('Running')).toBeVisible();
    act(() => vi.advanceTimersByTime(15_000));
    expect(await screen.findByText(/keep checking the same run/)).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Cancel' })).toBeNull();
    act(() => vi.advanceTimersByTime(15_000));
    expect(await screen.findByText('Repository unreachable')).toBeVisible();
    await waitFor(() => expect(queryClient.getQueryState(policy)?.isInvalidated).toBe(true));
    expect(queryClient.getQueryState(other)?.isInvalidated).toBe(false);
    act(() => vi.advanceTimersByTime(30_000));
    expect(detail).toHaveBeenCalledTimes(3);
    expect(start).toHaveBeenCalledOnce();
  } finally {
    vi.useRealTimers();
  }
});

it('stops tracking and hides cached status when access to a disconnected run is revoked', async () => {
  vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
  try {
    const run = { id: 'existing', backupPolicyId: 'policy', status: 'Running', completedAt: null };
    const detail = vi
      .fn()
      .mockImplementationOnce(() => HttpResponse.json(run))
      .mockImplementation(() => new HttpResponse(null, { status: 403 }));
    server.use(
      http.post(backupUrl, () => HttpResponse.json([{ runId: run.id, status: 'Running' }])),
      http.get('http://localhost/api/v1/backupRuns/existing', detail),
    );
    renderCitadel(<TaskSheet type="BackupPolicy" />, { groups: { realtimeTransport: undefined } });
    expect(await screen.findByText('Running')).toBeVisible();
    act(() => vi.advanceTimersByTime(15_000));
    expect(await screen.findByText(/Unable to load complete run details/)).toBeVisible();
    expect(screen.queryByText('Running')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Cancel' })).toBeNull();
    act(() => vi.advanceTimersByTime(30_000));
    expect(detail).toHaveBeenCalledTimes(2);
  } finally {
    vi.useRealTimers();
  }
});
