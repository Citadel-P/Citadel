import { act, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import {
  AuthorizedProject,
  BuildRunView,
  BuildProjectBuilderKind,
  ResourceControlState,
} from '@/api/generated/api.types';
import { createQueryClient } from '@/query-client-wrapper';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { BuildRunsTab } from './runs';
import { BuildsTable } from '../table';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';

vi.mock('@/components/custom/log-viewer', () => ({
  LogViewer: ({ logs, renderToolbar }: import('@/components/custom/log-viewer').LogViewerProps) => (
    <>
      {renderToolbar?.(null)}
      <pre>{JSON.stringify(logs)}</pre>
    </>
  ),
}));

const projectId = '00000000-0000-0000-0000-000000000201';
const runId = '00000000-0000-0000-0000-000000000202';

const applyProject = {
  id: projectId,
  capabilities: { canRead: true, canApply: true, canExecute: false },
} as AuthorizedProject;

describe('BuildRunsTab', () => {
  it('shows and advances a webhook run without reloading the run list', async () => {
    const read = vi.fn(() => HttpResponse.json({ runs: [] }));
    server.use(
      http.get('http://localhost/api/v1/buildRuns', read),
      http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
    );
    const fake = new FakeRealtimeConnection();
    renderCitadel(<BuildRunsTab resource={{ id: projectId } as AuthorizedProject} />, {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    });
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', `build-runs:${projectId}`));
    const run = {
      id: runId,
      buildProjectId: projectId,
      status: 'Queued',
      trigger: 'Webhook',
      imageReferences: [],
      queuedAt: '2026-10-04T12:00:00Z',
    };
    act(() => fake.emit('BuildRunInfoUpdated', run, 'update'));
    expect(await screen.findByText('Webhook')).toBeVisible();
    expect(screen.getByText('Queued', { selector: '[data-slot="badge"]' })).toBeVisible();
    act(() => fake.emit('BuildRunInfoUpdated', { ...run, status: 'Running' }, 'update'));
    expect(await screen.findByText('Running')).toBeVisible();
    act(() => fake.emit('BuildRunInfoUpdated', { id: runId }, 'delete'));
    await waitFor(() => expect(screen.queryByText('Webhook')).toBeNull());
    expect(read).toHaveBeenCalledTimes(1);
  });

  it.each([
    ['missing snapshot', undefined, 'Not available'],
    ['pool without a platform', { id: null, name: null, address: null }, 'Not available'],
    [
      'platform snapshot',
      { id: 'platform-id', name: 'Local Docker', address: 'http://localhost.docker' },
      'Local Docker',
    ],
  ])('opens newly queued run logs with %s', async (_case, platformSnapshot, label) => {
    const run = {
      id: runId,
      buildProjectId: projectId,
      projectNameSnapshot: 'Application image',
      gitRepositoryId: 'repo-id',
      gitRepositoryNameSnapshot: 'Application source',
      platformSnapshot,
      branch: 'main',
      status: 'Queued',
      trigger: 'Manual',
      queuedAt: '2026-09-22T10:00:00Z',
      startedAt: null,
      completedAt: null,
      imageReferences: [],
      imageRepository: 'test/application',
      dockerfilePath: 'Dockerfile',
      contextPath: '.',
    };
    server.use(
      http.get('http://localhost/api/v1/buildRuns', () => HttpResponse.json({ runs: [run] })),
      http.get(`http://localhost/api/v1/buildRuns/${runId}`, () => HttpResponse.json(run)),
      http.get(`http://localhost/api/v1/buildRuns/${runId}/logs`, () => HttpResponse.json({ runId, logs: [] })),
    );
    const fake = new FakeRealtimeConnection();
    renderCitadel(<BuildRunsTab resource={applyProject} />, {
      route: `/builds/edit/${projectId}?runId=${runId}#runs`,
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    });
    const sheet = await screen.findByRole('dialog');
    expect(sheet).toHaveClass('top-0');
    expect(await within(sheet).findByRole('heading', { name: 'Application image' })).toBeVisible();
    expect(within(sheet).getByText(String(label))).toBeVisible();
    expect(within(sheet).getByRole('button', { name: 'Cancel' })).toBeEnabled();
    expect(within(sheet).getByText('Application source')).toBeVisible();
    act(() => fake.emit('BuildRunInfoUpdated', { id: runId }, 'delete'));
    expect(sheet).toBeVisible();
    act(() => fake.emit('BuildRunInfoUpdated', { id: runId }, 'delete', `build-run:${runId}`));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  });
});

it.each([false, true])(
  'opens logs and requests the actor name only for administrators (admin=%s)',
  async (administrator) => {
    const actorId = 'abcde123-0000-4000-8000-000000000001';
    const run = {
      id: runId,
      buildProjectId: projectId,
      projectNameSnapshot: 'Application',
      triggeredByActorId: actorId,
      status: 'Queued',
      trigger: 'Manual',
      queuedAt: '2026-10-04T12:00:00Z',
      imageReferences: [],
    };
    const readActor = vi.fn(() => HttpResponse.json({ name: 'Build operator', type: 'User' }));
    server.use(
      http.get('http://localhost/api/v1/profile', () =>
        HttpResponse.json({ authorization: { isAdministrator: administrator } }),
      ),
      http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
      http.get('http://localhost/api/v1/buildRuns', () => HttpResponse.json({ runs: [run] })),
      http.get(`http://localhost/api/v1/buildRuns/${runId}`, () => HttpResponse.json(run)),
      http.get(`http://localhost/api/v1/buildRuns/${runId}/logs`, () =>
        HttpResponse.json({
          runId,
          logs: [
            { id: 'line', buildRunId: runId, createdAt: run.queuedAt, stream: 'stdout', message: 'Reading Dockerfile' },
          ],
        }),
      ),
      http.get(`http://localhost/api/v1/actors/${actorId}`, readActor),
    );
    const fake = new FakeRealtimeConnection();
    const { user, queryClient } = renderCitadel(<BuildRunsTab resource={{ id: projectId } as AuthorizedProject} />, {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: (connection) => connection.start(),
      },
    });
    const logs = await screen.findByTitle('View logs');
    const details = screen.getByRole('button', { name: 'View run details, Queued' });
    await user.click(administrator ? logs : details);
    const sheet = await screen.findByRole('dialog');
    await waitFor(() => expect(queryClient.getQueryState(['getCurrentProfile', {}])?.status).toBe('success'));
    expect(await within(sheet).findByText(administrator ? 'Build operator (User)' : 'abcde123...')).toBeVisible();
    expect(await within(sheet).findByText(/Reading Dockerfile/)).toBeVisible();
    expect(readActor).toHaveBeenCalledTimes(administrator ? 1 : 0);
  },
);

it('renders the build list when a queued run has no platform snapshot', async () => {
  const project = {
    capabilities: { canApply: true, canRead: true, canWrite: true, canExecute: true },
    id: projectId,
    name: 'New build',
    normalizedName: 'new-build',
    description: null,
    enabled: true,
    gitRepositoryId: 'repo-id',
    contextPath: '.',
    dockerfilePath: 'Dockerfile',
    target: null,
    buildArgs: [],
    buildSecrets: [],
    buildAgentPoolId: null,
    pushToRegistry: true,
    registryId: 'registry-id',
    webhook: null,
    timeoutSeconds: 300,
    retentionRunCount: 10,
    currentRunId: null,
    controlState: ResourceControlState.Idle,
    controlStartedAt: null,
    createdByActorId: 'actor-id',
    createdAt: '2026-09-22T10:00:00Z',
    updatedAt: '2026-09-22T10:00:00Z',
    archivedAt: null,
    rowVersion: 1,
    branch: 'main',
    platformId: 'platform-fallback',
    builderKind: BuildProjectBuilderKind.Platform,
    imageRepository: 'test/app',
    tagTemplates: ['latest'],
    tags: [],
    latestRun: { id: runId, status: 'Queued', queuedAt: '2026-09-22T10:00:00Z' } as BuildRunView,
  } satisfies AuthorizedProject;
  renderCitadel(<BuildsTable items={[project]} actions={{}} isLoading={false} />);
  expect(await screen.findByText('platform-fallback')).toBeVisible();
});

it('shows source, image tags and duration with expandable details for a completed run', async () => {
  const run = {
    id: runId,
    buildProjectId: projectId,
    projectNameSnapshot: 'Builder',
    status: 'Succeeded',
    trigger: 'Manual',
    branch: 'main',
    resolvedCommitSha: 'abcdef1234567890',
    gitRepositoryNameSnapshot: 'app',
    dockerfilePath: 'src/Dockerfile',
    contextPath: 'src',
    imageDigest: 'sha256:example',
    exitCode: 0,
    queuedAt: '2026-10-04T11:59:58Z',
    startedAt: '2026-10-04T12:00:00Z',
    completedAt: '2026-10-04T12:00:05Z',
    imageReferences: ['example/app:main', 'example/app:latest'],
  };
  server.use(
    http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('http://localhost/api/v1/profile', () => HttpResponse.json({ authorization: { isAdministrator: false } })),
    http.get('http://localhost/api/v1/buildRuns', () => HttpResponse.json({ runs: [run] })),
    http.get(`http://localhost/api/v1/buildRuns/${runId}`, () => HttpResponse.json(run)),
    http.get(`http://localhost/api/v1/buildRuns/${runId}/logs`, () =>
      HttpResponse.json({
        runId,
        logs: [{ id: 'one', buildRunId: runId, message: 'Done', stream: 'stdout', createdAt: run.completedAt }],
      }),
    ),
  );
  const fake = new FakeRealtimeConnection();
  const { user } = renderCitadel(<BuildRunsTab resource={applyProject} />, {
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  expect(await screen.findByText('main')).toBeVisible();
  expect(screen.getByText('abcdef123456')).toBeVisible();
  expect(screen.getByText('example/app:main')).toBeVisible();
  expect(screen.getByText('+1')).toBeVisible();
  expect(screen.getByText('5s')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'View logs' }));
  const sheet = within(await screen.findByRole('dialog', { name: 'Builder' }));
  expect(sheet.getByRole('button', { name: 'Copy run link' })).toBeVisible();
  expect(sheet.queryByRole('navigation', { name: 'Build stages' })).toBeNull();
  expect(await sheet.findByText(/Done/)).toBeVisible();
  expect(sheet.getByRole('button', { name: 'Copy logs' })).toBeEnabled();
  expect(sheet.getByRole('button', { name: 'Download logs' })).toBeEnabled();
  expect(sheet.getByText('sha256:example')).not.toBeVisible();
  await user.click(sheet.getByText('Build details'));
  expect(sheet.getByText('sha256:example')).toBeVisible();
  expect(sheet.getByText('example/app:latest')).toBeVisible();
  expect(sheet.getByText('src/Dockerfile')).toBeVisible();
  act(() => fake.emit('BuildRunInfoUpdated', { id: runId }, 'delete', `build-run:${runId}`));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});

it('streams build logs without fetching them on status changes and catches up after reconnect', async () => {
  const run = {
    id: runId,
    buildProjectId: projectId,
    projectNameSnapshot: 'Application',
    status: 'Queued',
    trigger: 'Manual',
    queuedAt: '2026-10-04T12:00:00Z',
    imageReferences: [],
  };
  let savedLogs: unknown[] = [];
  const readLogs = vi.fn(() => HttpResponse.json({ runId, logs: savedLogs }));
  server.use(
    http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('http://localhost/api/v1/buildRuns', () => HttpResponse.json({ runs: [run] })),
    http.get(`http://localhost/api/v1/buildRuns/${runId}`, () => HttpResponse.json(run)),
    http.get(`http://localhost/api/v1/buildRuns/${runId}/logs`, readLogs),
  );
  const fake = new FakeRealtimeConnection();
  const { queryClient } = renderCitadel(<BuildRunsTab resource={{ id: projectId } as AuthorizedProject} />, {
    route: `/builds/edit/${projectId}?runId=${runId}#runs`,
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  await screen.findByRole('dialog');
  await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', `build-run:${runId}`));
  await waitFor(() => expect(readLogs).toHaveBeenCalled());
  await waitFor(() => expect(queryClient.isFetching({ queryKey: ['getBuildRunLogs'] })).toBe(0));
  expect(screen.getByRole('progressbar', { name: 'Waiting for a build worker' })).not.toHaveAttribute('aria-valuenow');
  expect(screen.queryByRole('button', { name: 'Cancel' })).not.toBeInTheDocument();
  const stages = screen.getByRole('navigation', { name: 'Build stages' });
  expect(stages.querySelector('[aria-current]')).toHaveTextContent('Queue');
  expect(stages).toHaveTextContent('Skipped');
  const readsBefore = readLogs.mock.calls.length;
  await act(async () => {
    fake.emit('BuildRunInfoUpdated', { ...run, status: 'Running' }, 'update');
    fake.emit('BuildRunLogsAppended', runId, [
      {
        id: 'log-1',
        buildRunId: runId,
        createdAt: '2026-10-04T12:00:01Z',
        stream: 'stdout',
        message: '#7 [builder 3/5] RUN make\nLive build output',
      },
    ]);
  });
  expect(await screen.findByText(/Live build output/)).toBeVisible();
  expect(screen.getByRole('progressbar', { name: 'builder · Step 3 of 5' })).not.toHaveAttribute('aria-valuenow');
  expect(readLogs).toHaveBeenCalledTimes(readsBefore);
  expect(stages.querySelector('[aria-current]')).toHaveTextContent('Build');
  savedLogs = [
    {
      id: 'log-2',
      buildRunId: runId,
      createdAt: '2026-10-04T12:00:02Z',
      stream: 'stdout',
      message: 'Missed while offline',
    },
  ];
  act(() => {
    fake.reconnecting();
    fake.reconnected();
  });
  expect(await screen.findByText(/Missed while offline/)).toBeVisible();
  expect(readLogs).toHaveBeenCalledTimes(readsBefore + 1);
  await act(async () => fake.reconnecting());
  await act(async () => fake.reconnected());
  await waitFor(() => expect(readLogs).toHaveBeenCalledTimes(readsBefore + 2));
  await waitFor(() => expect(queryClient.isFetching({ queryKey: ['getBuildRunLogs'] })).toBe(0));
  expect(readLogs).toHaveBeenCalledTimes(readsBefore + 2);
});

it('waits for a build outcome after cancellation is accepted and allows completion to win the race', async () => {
  const run = {
    id: runId,
    buildProjectId: projectId,
    projectNameSnapshot: 'Application',
    status: 'Running',
    registryId: 'registry-id',
    trigger: 'Manual',
    queuedAt: '2026-10-04T12:00:00Z',
    imageReferences: [],
  };
  const cancel = vi.fn(() => new HttpResponse(null, { status: 204 }));
  server.use(
    http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('http://localhost/api/v1/profile', () => HttpResponse.json({ authorization: { isAdministrator: false } })),
    http.get('http://localhost/api/v1/buildRuns', () => HttpResponse.json({ runs: [run] })),
    http.get(`http://localhost/api/v1/buildRuns/${runId}`, () => HttpResponse.json(run)),
    http.get(`http://localhost/api/v1/buildRuns/${runId}/logs`, () => HttpResponse.json({ runId, logs: [] })),
    http.post(`http://localhost/api/v1/buildRuns/${runId}/cancel`, cancel),
  );
  const fake = new FakeRealtimeConnection();
  const { user } = renderCitadel(<BuildRunsTab resource={applyProject} />, {
    route: `/builds/edit/${projectId}?runId=${runId}#runs`,
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  const sheet = within(await screen.findByRole('dialog'));
  const cancelButton = await sheet.findByRole('button', { name: 'Cancel' });
  const stages = sheet.getByRole('navigation', { name: 'Build stages' });
  expect(stages.querySelector('[aria-current]')).toHaveTextContent('Build');
  const log = {
    id: 'push',
    buildRunId: runId,
    createdAt: '2026-10-04T12:00:02Z',
    stream: 'stdout',
    message: 'The push refers to repository [registry/project]',
  };
  act(() => fake.emit('BuildRunLogsAppended', runId, [log]));
  expect(await sheet.findByRole('progressbar', { name: 'Pushing image' })).toBeVisible();
  act(() =>
    fake.emit('BuildRunLogsAppended', runId, [{ ...log, id: 'layers', message: 'Layer already exists\n'.repeat(100) }]),
  );
  expect(stages.querySelector('[aria-current]')).toHaveTextContent('Publish');
  await user.click(cancelButton);
  expect(await sheet.findByRole('button', { name: 'Cancellation requested' })).toBeDisabled();
  expect(sheet.getByRole('progressbar')).toBeVisible();
  expect(cancel).toHaveBeenCalledOnce();
  act(() => fake.emit('BuildRunInfoUpdated', { ...run, status: 'Succeeded' }, 'update'));
  expect(await sheet.findByText('Succeeded')).toBeVisible();
  expect(sheet.queryByRole('progressbar')).not.toBeInTheDocument();
  expect(sheet.queryByRole('button', { name: /Cancel/ })).not.toBeInTheDocument();
});

it('does not open or subscribe to logs from another project through a deep link', async () => {
  const logs = vi.fn(() => HttpResponse.json({ runId, logs: [] }));
  server.use(
    http.get('http://localhost/api/v1/buildRuns', () => HttpResponse.json({ runs: [] })),
    http.get(`http://localhost/api/v1/buildRuns/${runId}`, () =>
      HttpResponse.json({ id: runId, buildProjectId: 'other' }),
    ),
    http.get(`http://localhost/api/v1/buildRuns/${runId}/logs`, logs),
  );
  const fake = new FakeRealtimeConnection();
  renderCitadel(<BuildRunsTab resource={{ id: projectId } as AuthorizedProject} />, {
    route: `/builds/edit/${projectId}?runId=${runId}#runs`,
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  expect(await screen.findByText('This run is unavailable for this build project.')).toBeVisible();
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(fake.invoke).not.toHaveBeenCalledWith('JoinGroup', `build-run:${runId}`);
  expect(logs).not.toHaveBeenCalled();
});

it('keeps a completed build when the older history request finishes late', async () => {
  const run = {
    id: runId,
    buildProjectId: projectId,
    status: 'Running',
    trigger: 'Webhook',
    imageReferences: [],
    queuedAt: '2026-09-22T10:00:00Z',
  };
  let release!: () => void;
  const response = new Promise<void>((resolve) => {
    release = resolve;
  });
  const list = vi.fn(async () => {
    await response;
    return HttpResponse.json({ runs: [run] });
  });
  server.use(http.get('http://localhost/api/v1/buildRuns', list));
  const fake = new FakeRealtimeConnection();
  const queryClient = createQueryClient();
  queryClient.setQueryData(['listBuildRuns', { query: { projectId, limit: 50 } }], {
    data: { runs: [run, { ...run, id: 'expired', trigger: 'Manual' }] },
  });
  renderCitadel(<BuildRunsTab resource={applyProject} />, {
    queryClient,
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  await waitFor(() => expect(list).toHaveBeenCalled());
  await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', `build-runs:${projectId}`));
  expect(screen.getByText('Manual')).toBeVisible();
  act(() => fake.emit('RunHistoryWindow', { group: 'build-runs:another', ids: [] }));
  expect(screen.getByText('Manual')).toBeVisible();
  act(() => fake.emit('RunHistoryWindow', { group: `build-runs:${projectId}`, ids: [runId] }));
  act(() =>
    fake.emit('BuildRunInfoUpdated', { ...run, status: 'Succeeded', completedAt: '2026-09-22T10:01:00Z' }, 'update'),
  );
  release();
  await waitFor(() => expect(queryClient.isFetching({ queryKey: ['listBuildRuns'] })).toBe(0));
  expect(await screen.findByText('Succeeded')).toBeVisible();
  expect(screen.queryByText('Manual')).toBeNull();
  expect(screen.queryByTitle('Cancel build')).toBeNull();
  expect(list).toHaveBeenCalledTimes(1);
});

it('sorts builds by the visible runner and last run time, with missing runs last', async () => {
  const project = (name: string, runner: string, completedAt?: string) =>
    ({
      id: name,
      name,
      tagTemplates: ['latest'],
      enabled: true,
      branch: 'main',
      imageRepository: name,
      builderKind: BuildProjectBuilderKind.Platform,
      platformId: name,
      latestRun: completedAt
        ? { status: 'Succeeded', queuedAt: '2026-09-22T10:00:00Z', completedAt, platformSnapshot: { name: runner } }
        : null,
    }) as AuthorizedProject;
  const items = [
    project('a', 'Zulu', '2026-09-22T10:03:00Z'),
    project('b', 'Alpha', '2026-09-22T10:01:00Z'),
    project('c', 'c'),
  ];
  const { user } = renderCitadel(<BuildsTable items={items} actions={{}} isLoading={false} />);
  const order = () => screen.getAllByRole('link').map((link) => link.textContent);
  await user.click(screen.getByTitle('Sort by Runner'));
  expect(order()).toEqual(['b', 'c', 'a']);
  await user.click(screen.getByTitle('Sort by Last run'));
  expect(order()).toEqual(['b', 'a', 'c']);
  await user.click(screen.getByTitle('Sort by Last run'));
  expect(order()).toEqual(['a', 'b', 'c']);
});
