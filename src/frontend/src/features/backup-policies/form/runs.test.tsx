import { act, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import type { BackupPolicyView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { TaskSheet } from '@/components/custom/task-sheet';
import { server } from '@/test/server';
import { BackupPolicyRunsTab } from './runs';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';

it('keeps completed backups and restores when older history requests finish late', async () => {
  const id = '00000000-0000-0000-0000-000000000201';
  const run = {
    id: '00000000-0000-0000-0000-000000000202',
    backupPolicyId: id,
    status: 'Running',
    trigger: 'Manual',
    snapshotAvailability: 'Unknown',
    queuedAt: '2026-09-22T10:00:00Z',
    items: [],
  };
  const restore = {
    id: '00000000-0000-0000-0000-000000000203',
    backupRunId: run.id,
    status: 'Running',
    queuedAt: run.queuedAt,
    targetVolumeName: 'demo',
  };
  let release!: () => void;
  const response = new Promise<void>((resolve) => {
    release = resolve;
  });
  const list = vi.fn(async () => {
    await response;
    return HttpResponse.json({ runs: [run] });
  });
  const restores = vi.fn(async () => {
    await response;
    return HttpResponse.json({ runs: [restore] });
  });
  server.use(
    http.get('http://localhost/api/v1/backupRuns', list),
    http.get('http://localhost/api/v1/backupRestoreRuns', restores),
    http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
  );
  const fake = new FakeRealtimeConnection();
  const { queryClient } = renderCitadel(
    <BackupPolicyRunsTab resource={{ id, capabilities: { canExecute: true } } as BackupPolicyView} />,
    {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    },
  );
  await waitFor(() => expect(list).toHaveBeenCalled());
  await waitFor(() => expect(restores).toHaveBeenCalled());
  await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', `backup-restore-runs:${id}`));
  act(() => {
    fake.emit('BackupRunInfoUpdated', { ...run, status: 'Succeeded', completedAt: '2026-09-22T10:01:00Z' }, 'update');
    fake.emit(
      'BackupRestoreRunInfoUpdated',
      { ...restore, status: 'Succeeded', completedAt: '2026-09-22T10:01:00Z' },
      'update',
    );
  });
  release();
  await waitFor(() => expect(queryClient.isFetching({ queryKey: ['listBackupRuns'] })).toBe(0));
  await waitFor(() => expect(queryClient.isFetching({ queryKey: ['listBackupRestoreRuns'] })).toBe(0));
  await waitFor(() => expect(screen.getAllByText('Succeeded')).toHaveLength(2));
  expect(screen.queryByTitle('Cancel run')).toBeNull();
  expect(screen.queryByTitle('Cancel restore')).toBeNull();
  act(() => fake.emit('BackupRunInfoUpdated', { id: run.id }, 'delete'));
  expect(await screen.findByText('No backup runs yet')).toBeVisible();
  expect(screen.getByText('Succeeded')).toBeVisible();
});

it.each([
  ['backup', 'logs'],
  ['restore', 'logs'],
  ['backup', 'status'],
  ['restore', 'status'],
])('refreshes an open %s sheet once on completion via %s', async (kind, entry) => {
  const restoring = kind === 'restore';
  const path = restoring ? 'backupRestoreRuns' : 'backupRuns';
  const policyId = '00000000-0000-0000-0000-000000000201';
  const run = {
    id: '00000000-0000-0000-0000-000000000202',
    status: 'Running',
    queuedAt: '2026-09-22T10:00:00Z',
    ...(restoring
      ? { targetVolumeName: 'data', backupRunId: 'original' }
      : {
          backupPolicyId: policyId,
          trigger: 'Manual',
          policyNameSnapshot: 'Daily',
          snapshotAvailability: 'Unknown',
          items: [],
        }),
  };
  let output = '';
  const logs = vi.fn(() => HttpResponse.json({ logs: output }));
  const api = 'http://localhost/api/v1';
  server.use(
    http.get(`${api}/backupRuns`, () => HttpResponse.json({ runs: restoring ? [] : [run] })),
    http.get(`${api}/backupRestoreRuns`, () => HttpResponse.json({ runs: restoring ? [run] : [] })),
    http.get(`${api}/${path}/${run.id}`, () => HttpResponse.json(run)),
    http.get(`${api}/${path}/${run.id}/logs`, logs),
    http.get(`${api}/profile/preferences`, () => HttpResponse.json({})),
  );
  const fake = new FakeRealtimeConnection();
  const { user, queryClient } = renderCitadel(
    <>
      <BackupPolicyRunsTab resource={{ id: policyId } as BackupPolicyView} />
      <TaskSheet type="BackupPolicy" />
    </>,
    {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    },
  );
  await screen.findByTitle('View logs');
  await waitFor(() => expect(queryClient.isFetching()).toBe(0));
  await user.click(
    entry === 'logs'
      ? screen.getByTitle('View logs')
      : screen.getByRole('button', { name: 'View run details, Running' }),
  );
  const sheet = await screen.findByRole('dialog');
  expect(await within(sheet).findByText(/Execution logs will be available/)).toBeVisible();
  output = 'Done';
  const event = restoring ? 'BackupRestoreRunInfoUpdated' : 'BackupRunInfoUpdated';
  const finished = { ...run, status: 'Succeeded', completedAt: '2026-09-22T10:01:00Z' };
  act(() => fake.emit(event, finished, 'update'));
  expect(await within(sheet).findByText('Succeeded')).toBeVisible();
  expect(await within(sheet).findByText('Technical logs')).toBeVisible();
  act(() => fake.emit(event, finished, 'update'));
  expect(logs).toHaveBeenCalledTimes(2);
  await user.keyboard('{Escape}');
});
