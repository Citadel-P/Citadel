import { screen } from '@testing-library/react';
import { renderCitadel } from '@/test/render-citadel';
import { TaskSheet } from './task-sheet';

const mocks = vi.hoisted(() => ({
  kind: 'backupRunLogs',
  run: {
    status: 'Failed',
    errorMessage: 'No supported volumes or bind mounts were resolved for this resource.',
    errorCode: 'SourceUnavailable',
    items: [],
  },
  logs: '',
  loading: false,
  unavailable: false,
}));
vi.mock('@/lib/atoms', () => ({
  useTaskSheet: () => ({
    state: {
      open: true,
      task: {
        kind: mocks.kind,
        payload: { id: 'run', name: 'wordpress-backup', trigger: 'Manual', status: 'Failed', items: [] },
      },
    },
    close: vi.fn(),
  }),
}));
vi.mock('@/lib/hooks', () => ({
  useRead: (endpoint: string) => ({
    data: { data: endpoint.endsWith('Logs') ? { logs: mocks.logs } : mocks.run },
    isLoading: mocks.loading,
    isError: mocks.unavailable,
  }),
}));
vi.mock('@/lib/monaco', () => ({ MonacoDiff: () => null, MonacoEditor: () => null }));
vi.mock('@/components/custom/log-viewer', async (original) => ({
  ...(await original<typeof import('@/components/custom/log-viewer')>()),
  LogViewer: ({ logs }: { logs: string }) => <pre data-testid="execution-log">{logs}</pre>,
}));

beforeEach(() => {
  mocks.kind = 'backupRunLogs';
  mocks.run = {
    status: 'Failed',
    errorMessage: 'No supported volumes or bind mounts were resolved for this resource.',
    errorCode: 'SourceUnavailable',
    items: [],
  };
  mocks.logs = '';
  mocks.loading = false;
  mocks.unavailable = false;
});
it.each(['backupRunLogs', 'backupRestoreRunLogs'])(
  'shows saved pre-execution failure for %s with no log rows',
  (kind) => {
    mocks.kind = kind;
    renderCitadel(<TaskSheet type="BackupPolicy" />);
    expect(screen.getByText(mocks.run.errorMessage)).toBeVisible();
    expect(screen.getByText('No execution logs were recorded for this run.')).toBeVisible();
    expect(screen.queryByTestId('execution-log')).not.toBeInTheDocument();
  },
);
it('shows the saved failure first and keeps engine output available on demand', async () => {
  mocks.logs = 'repository connection failed';
  const { user } = renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(screen.getByText(mocks.run.errorMessage)).toBeVisible();
  const logs = screen.getByRole('button', { name: 'Technical logs' });
  expect(logs).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByTestId('execution-log')).not.toBeInTheDocument();
  await user.click(logs);
  expect(await screen.findByTestId('execution-log')).toHaveTextContent(mocks.logs);
});
it('does not present a successful empty log as a failure', () => {
  mocks.run = { status: 'Succeeded', errorMessage: '', errorCode: '', items: [] };
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(screen.queryByText('Run failed')).not.toBeInTheDocument();
  expect(screen.getByText('No execution logs were recorded for this run.')).toBeVisible();
});
it('uses the error code when a historical run has no error message', () => {
  mocks.run.errorMessage = '';
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(screen.getByText('SourceUnavailable')).toBeVisible();
});
it('distinguishes cancelled restores from failures', () => {
  mocks.kind = 'backupRestoreRunLogs';
  mocks.run = { status: 'Cancelled', errorMessage: 'Restore cancelled.', errorCode: 'Cancelled', items: [] };
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(screen.getByText('Run cancelled')).toBeVisible();
  expect(screen.queryByText('Run failed')).not.toBeInTheDocument();
});
it('does not show an empty log result while loading', () => {
  mocks.loading = true;
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(screen.getByText('Loading run details and logs...')).toBeVisible();
  expect(screen.queryByText('No execution logs were recorded for this run.')).not.toBeInTheDocument();
});
it('reports read failures instead of claiming there are no logs', () => {
  mocks.unavailable = true;
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(screen.getByText(/Unable to load complete run details and logs/)).toBeVisible();
  expect(screen.queryByText('No execution logs were recorded for this run.')).not.toBeInTheDocument();
});

it('does not repeat a pre-execution error recorded as the only log line', () => {
  mocks.logs = mocks.run.errorMessage + '\n';
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(screen.getAllByText(mocks.run.errorMessage)).toHaveLength(1);
  expect(screen.queryByTestId('execution-log')).not.toBeInTheDocument();
});

it.each(['Failed', 'TimedOut', 'Interrupted', 'Rejected'])(
  'presents %s as a failure, including when diagnostics are missing',
  (status) => {
    mocks.run = { status, errorMessage: '', errorCode: '', items: [] };
    renderCitadel(<TaskSheet type="BackupPolicy" />);
    expect(screen.getByText('Run failed')).toBeVisible();
    expect(screen.getByText('The run failed without a recorded error message.')).toBeVisible();
    expect(screen.queryByText('Run warning')).not.toBeInTheDocument();
  },
);

it('summarizes the saved run and retention without mounting the raw viewer until requested', async () => {
  Object.assign(mocks.run, {
    status: 'Succeeded',
    errorMessage: '',
    errorCode: '',
    filesProcessed: 4,
    bytesProcessed: 756801,
    bytesAdded: 0,
    startedAt: '2026-01-01T10:00:00Z',
    completedAt: '2026-01-01T10:00:08.900Z',
    sourceSnapshot: { $type: 'CitadelSystem' },
    snapshotAvailability: 'Available',
    resticSnapshotId: '0123456789abcdef',
  });
  mocks.logs = [
    ...Array(117).fill('{"message_type":"status","percent_done":1}'),
    '{"message_type":"summary","total_files_processed":99}',
    '[{"keep":[{}],"remove":null},{"keep":[{}],"remove":[{}]}]',
  ].join('\n');
  const { user } = renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(screen.getByText('Succeeded')).toBeVisible();
  expect(screen.getByText('Citadel System')).toBeVisible();
  expect(screen.getByText('4')).toBeVisible();
  expect(screen.getByText('0 B')).toBeVisible();
  expect(screen.getByText('8.9s')).toBeVisible();
  expect(screen.getByText('Available')).toBeVisible();
  expect(screen.getByText('2 kept · 1 removed')).toBeVisible();
  expect(screen.queryByTestId('execution-log')).not.toBeInTheDocument();
  const toggle = screen.getByRole('button', { name: 'Technical logs' });
  await user.click(toggle);
  expect((await screen.findByTestId('execution-log')).textContent).toEqual(mocks.logs);
  await user.click(toggle);
  expect(screen.queryByTestId('execution-log')).not.toBeInTheDocument();
});

it('shows warnings and individual source errors outside the technical logs', () => {
  Object.assign(mocks.run, {
    status: 'SucceededWithWarnings',
    errorMessage: '',
    errorCode: '',
    warnings: ['Retention failed'],
    items: [{ id: 'item', status: 'Failed', hostPath: '/data', errorMessage: 'Source unavailable' }],
  });
  mocks.logs = '{"message_type":"warning","message":"File changed"}\n[{"keep":42,"remove":null}]';
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(screen.getByText('Retention failed')).toBeVisible();
  expect(screen.getByText('File changed')).toBeVisible();
  expect(screen.getByText('/data')).toBeVisible();
  expect(screen.getByText('Source unavailable')).toBeVisible();
  expect(screen.queryByText(/kept ·/)).not.toBeInTheDocument();
  expect(screen.queryByTestId('execution-log')).not.toBeInTheDocument();
});

it('shows restore targets and overwrite mode without backup-only metrics', () => {
  mocks.kind = 'backupRestoreRunLogs';
  Object.assign(mocks.run, {
    status: 'Succeeded',
    errorCode: '',
    errorMessage: '',
    targetHostPath: '/recovered',
    overwriteExisting: false,
  });
  mocks.logs = 'restored 4 files';
  renderCitadel(<TaskSheet type="BackupPolicy" />);
  expect(screen.getByText('/recovered')).toBeVisible();
  expect(screen.getByText('Bind mount restore')).toBeVisible();
  expect(screen.getByText('Overwrite disabled')).toBeVisible();
  expect(screen.queryByText('Snapshot')).not.toBeInTheDocument();
  expect(screen.queryByTestId('execution-log')).not.toBeInTheDocument();
});
