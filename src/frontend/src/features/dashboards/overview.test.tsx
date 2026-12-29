import { act, screen, waitFor, within } from '@testing-library/react';
import { collectionEventKey } from '@/lib/collection-scope';
import { focusManager } from '@tanstack/react-query';
import { http, HttpResponse } from 'msw';
import { Route, Routes } from 'react-router';
import { createQueryClient } from '@/query-client-wrapper';
import { AppProvider } from '@/lib/context/app-provider';
import * as transport from '@/lib/createRealtimeConnection';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { ActivityTaskSheet } from '@/features/alerters/alert-events/alert-task-sheet';
import Board from './board';
import { DashboardGrid } from './grid';
import { makeWidget, metricSettings, supportedConfiguration, type WidgetKind } from './catalogue';
import {
  DashboardAttentionTab,
  DashboardFleetKind,
  DashboardSourceKind,
  DashboardMetric,
  DashboardStateKind,
} from '@/api/generated/api.types';
import { fromTemplate } from './templates';

it.each([
  { kind: 'ResourceSummary' },
  { kind: 'Platforms', limit: 5 },
  { kind: 'Workloads', limit: 5, resourceKind: 'Deployment' },
])('rejects the retired $kind widget', (settings) => {
  const board = fromTemplate('Overview');
  expect(supportedConfiguration(board)).toBe(true);
  expect(supportedConfiguration({ ...board, widgets: [{ ...board.widgets[0], settings }] })).toBe(false);
});

it('accepts container state counts and rejects individual container pins', () => {
  const board = fromTemplate('Blank');
  const source = { kind: 'Container', id: '91a05d4c-f022-403a-bf11-c2e93fa9c617' };
  const supports = (settings: unknown) =>
    supportedConfiguration({ ...board, widgets: [{ ...makeWidget('ResourceState'), settings }] });
  expect(supports({ kind: 'ResourceState', resourceKind: 'Container' })).toBe(true);
  expect(supports({ ...metricSettings(), source })).toBe(false);
  expect(supports({ kind: 'Watchlist', pins: [source] })).toBe(false);
});

function activityBoard() {
  const kinds: WidgetKind[] = ['OpenAlerts', 'Backups', 'RecentActivity'];
  return {
    ...fromTemplate('Blank'),
    widgets: kinds.map((kind, index) => ({ ...makeWidget(kind), layout: { x: 0, y: index * 4, w: 12, h: 4 } })),
  };
}

it('shares reads and realtime listeners across the activity and alert widgets of a private board', async () => {
  localStorage.removeItem('resource-header-open');
  const config = { ...activityBoard(), description: 'Live fleet status' };
  const alertsTile = config.widgets.find((w) => w.settings.kind === 'OpenAlerts')!;
  config.widgets.push({
    ...alertsTile,
    title: 'Second alert list',
    id: 'second',
    layout: { x: 0, y: 20, w: 12, h: 4 },
  });
  const live = new FakeRealtimeConnection();
  vi.spyOn(transport, 'createRealtimeConnection').mockReturnValue(live);
  const platforms = vi.fn(() => HttpResponse.json({ platforms: [] }));
  const alerts = vi.fn(() => HttpResponse.json({ pagedResult: { items: [], totalCount: 0, pageSize: 5 } }));
  const recent = vi.fn(({ request }: { request: Request }) => {
    const query = new URL(request.url).searchParams;
    return HttpResponse.json([
      {
        id: 'event',
        eventType: query.get('eventType') ?? 'StackApplied',
        resourceName: query.has('eventType') ? 'Nightly volumes' : 'Web',
        createdAt: '2026-11-01T10:00:00Z',
        status: 'Success',
      },
    ]);
  });
  server.use(
    http.get('*/api/v1/application/info', () => HttpResponse.json({ realtimeTransport: 'WebSocketV1' })),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/profile', () => HttpResponse.json({ authorization: { isAdministrator: false } })),
    http.get('*/api/v1/dashboards/mine', () =>
      HttpResponse.json({
        summary: { id: 'mine', name: 'My overview', visibility: 'Private', canEdit: true },
        configuration: config,
      }),
    ),
    http.get('*/api/v1/platforms', platforms),
    http.get('*/api/v1/alertEvents', alerts),
    http.get('*/api/v1/activities/recent', recent),
  );
  const { unmount, user } = renderCitadel(
    <AppProvider>
      <Routes>
        <Route path="/dashboards/:id" element={<Board />} />
      </Routes>
    </AppProvider>,
    { route: '/dashboards/mine' },
  );
  await screen.findByRole('button', { name: 'Nightly volumes' });
  expect(await screen.findByRole('button', { name: 'Stack Applied · Web' })).toBeVisible();
  await waitFor(() => expect(live.listenerCount('AlertEventReceived')).toBe(1));
  act(() =>
    live.emit('AlertEventReceived', {
      id: 'alert',
      message: 'Disk nearly full',
      resourceName: 'Node pair',
      status: 'Active',
      severity: 'Warning',
    }),
  );
  expect(await screen.findAllByRole('button', { name: 'Disk nearly full' })).toHaveLength(2);
  expect(screen.getAllByText('Node pair')).toHaveLength(2);
  expect(screen.queryByRole('link', { name: 'Node pair' })).toBeNull();
  expect(alerts).toHaveBeenCalledTimes(1);
  expect(platforms).toHaveBeenCalledTimes(1);
  expect(recent).toHaveBeenCalledTimes(2);
  expect(recent.mock.calls.map(([{ request }]) => new URL(request.url).searchParams.get('limit'))).toEqual(['5', '5']);
  const scope = JSON.stringify({
    group: 'dashboard',
    projection: 'listRecentActivities',
    tags: [],
    query: { limit: 5 },
  });
  act(() =>
    live.emit(collectionEventKey(scope, 'DashboardSnapshot'), [
      {
        id: 'changed',
        eventType: 'StackApplied',
        resourceName: 'Updated stack',
        status: 'Failure',
        createdAt: '2026-11-01T10:01:00Z',
      },
    ]),
  );
  expect(await screen.findByRole('button', { name: 'Stack Applied · Updated stack' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'Nightly volumes' })).toBeVisible();
  expect(recent).toHaveBeenCalledTimes(2);
  const timeline = screen.getByRole('region', { name: 'Recent activity' });
  expect(within(timeline).getByText('Failure')).toBeVisible();
  expect(within(timeline).getByRole('button', { name: 'Stack Applied · Updated stack' })).toHaveAccessibleDescription(
    'Failure',
  );
  const liveEvent = collectionEventKey(scope, 'DashboardSnapshot');
  const groupCalls = () => live.invoke.mock.calls.filter(([, group]) => group === scope);
  const initialGroupCalls = groupCalls();
  const description = screen.getByText('Live fleet status');
  const filter = screen.getByRole('button', { name: 'Add tag filter' });
  await user.click(screen.getByRole('button', { name: 'Collapse resource header' }));
  expect(description.closest('[inert]')).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'My overview' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'Add tag filter' })).toBe(filter);
  expect(screen.queryByRole('button', { name: 'Edit dashboard' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'More actions' }));
  expect(screen.getByRole('button', { name: 'Edit dashboard' })).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Expand resource header' }));
  expect(description.closest('[inert]')).toBeNull();
  try {
    act(() => focusManager.setFocused(false));
    expect(live.listenerCount(liveEvent)).toBe(1);
    act(() =>
      live.emit(liveEvent, [
        {
          id: 'while-away',
          eventType: 'StackApplied',
          resourceName: 'Stack updated in background',
          status: 'Success',
          createdAt: '2026-11-01T10:02:00Z',
        },
      ]),
    );
    await within(timeline).findByRole('button', { name: 'Stack Applied · Stack updated in background' });
    act(() => focusManager.setFocused(true));
    expect(screen.getByRole('region', { name: 'Recent activity' })).toBe(timeline);
    expect(groupCalls()).toEqual(initialGroupCalls);
    expect(recent).toHaveBeenCalledTimes(2);
    expect(alerts).toHaveBeenCalledTimes(1);
  } finally {
    act(() => focusManager.setFocused(undefined));
  }
  unmount();
  expect(live.listenerCount('AlertEventReceived')).toBe(0);
});

it('loads activity details only when an event is opened from the timeline', async () => {
  const row = {
    id: 'stack-event',
    eventType: 'StackApplied',
    resourceType: 'Stack',
    resourceName: 'Web',
    createdAt: '2026-11-01T10:00:00Z',
    status: 'Success',
  };
  const details = vi.fn(() =>
    HttpResponse.json({
      ...row,
      actorType: 'System',
      actorName: 'Core',
      info: { $type: 'StackApplied', result: { containerIds: [] } },
    }),
  );
  server.use(
    http.get('*/api/v1/application/info', () => HttpResponse.json({})),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [] })),
    http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
    http.get('*/api/v1/activities/recent', () => HttpResponse.json([row])),
    http.get('*/api/v1/activities/stack-event', details),
  );
  const { user } = renderCitadel(
    <AppProvider>
      <DashboardGrid configuration={{ ...fromTemplate('Blank'), widgets: [makeWidget('RecentActivity')] }} />
      <ActivityTaskSheet />
    </AppProvider>,
  );
  const widget = within(await screen.findByRole('region', { name: 'Recent activity' }));
  const title = { name: 'Stack Applied · Web' };
  expect(await widget.findByRole('button', title)).toHaveAccessibleDescription('Success');
  expect(widget.getByText('Success')).toHaveClass('sr-only');
  expect(widget.queryByRole('button', { name: 'Activity links' })).toBeNull();
  await user.click(widget.getByRole('button', { name: 'View recent activity' }));
  const timeline = within(await screen.findByRole('dialog', { name: 'Recent activity' }));
  const event = await timeline.findByRole('button', title);
  expect(details).not.toHaveBeenCalled();
  await user.click(event);
  expect(await screen.findByRole('dialog', { name: 'Stack Applied' })).toBeVisible();
  expect(details).toHaveBeenCalledTimes(1);
});

it('keeps alerts and activity scoped when tag membership or the selected scope changes', async () => {
  const config = { ...activityBoard(), tags: ['Production'] };
  let ownerTagged = true;
  let prodAlerts = [{ id: 'scoped', message: 'Scoped alert', severity: 'Warning', status: 'Active' }];
  const recent = vi.fn(({ request }: { request: Request }) => {
    const params = new URL(request.url).searchParams;
    const backup = params.has('eventType');
    return HttpResponse.json(
      ownerTagged && params.get('tags') === 'production'
        ? [
            {
              id: backup ? 'backup' : 'stack',
              resourceName: backup ? 'Tagged policy' : 'Tagged stack',
              eventType: backup ? 'BackupRunCompleted' : 'StackApplied',
              status: 'Success',
              createdAt: '2026-11-01T10:00:00Z',
            },
          ]
        : [],
    );
  });
  const alerts = vi.fn(({ request }: { request: Request }) => {
    const tag = new URL(request.url).searchParams.get('tags');
    const items = tag === 'production' ? prodAlerts : [];
    return HttpResponse.json({ pagedResult: { items, pageSize: 5, totalCount: tag ? items.length : 99 } });
  });
  const live = new FakeRealtimeConnection();
  vi.spyOn(transport, 'createRealtimeConnection').mockReturnValue(live);
  server.use(
    http.get('*/api/v1/application/info', () => HttpResponse.json({ realtimeTransport: 'WebSocketV1' })),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [] })),
    http.get('*/api/v1/tags/_filter', ({ request }) => {
      const tags = new URL(request.url).searchParams.getAll('tags');
      return HttpResponse.json(Object.fromEntries(tags.map((name) => [name, name.toLowerCase()])));
    }),
    http.get('*/api/v1/alertEvents', alerts),
    http.get('*/api/v1/activities/recent', recent),
  );
  const renderBoard = (tags: string[]) => (
    <AppProvider>
      <DashboardGrid configuration={{ ...config, tags }} />
    </AppProvider>
  );
  const { rerender } = renderCitadel(renderBoard(config.tags));
  expect(await screen.findByRole('button', { name: 'Scoped alert' })).toBeVisible();
  expect(await screen.findByRole('button', { name: 'Tagged policy' })).toBeVisible();
  expect(await screen.findByRole('button', { name: 'Stack Applied · Tagged stack' })).toBeVisible();
  prodAlerts = [];
  const outside = { id: 'outside', message: 'Outside alert', severity: 'Warning', status: 'Active' };
  act(() => {
    live.emit('AlertEventReceived', outside);
    live.emit('AlertEventsUpdated', [outside]);
  });
  await waitFor(() => expect(screen.queryByText('Scoped alert')).toBeNull());
  expect(screen.queryByText('Outside alert')).toBeNull();
  ownerTagged = false;
  act(() => live.emit('TagCatalogChanged'));
  expect(await screen.findByText('No completed backups.')).toBeVisible();
  expect(await screen.findByText('No recent activity.')).toBeVisible();
  rerender(renderBoard(['Unassigned']));
  expect(await screen.findByText('No completed backups.')).toBeVisible();
  expect(screen.queryByText('Tagged policy')).toBeNull();
  expect(screen.getByText('No recent activity.')).toBeVisible();
  expect(recent.mock.calls.map(([{ request }]) => new URL(request.url).searchParams.get('tags')).sort()).toEqual([
    'production',
    'production',
    'production',
    'production',
    'unassigned',
    'unassigned',
  ]);
  expect(alerts.mock.calls.map(([{ request }]) => new URL(request.url).searchParams.get('tags'))).toEqual([
    null,
    'production',
    'production',
    'production',
    'unassigned',
  ]);
});

it('shows scheduled work and authoritative update status on the Maintenance board', async () => {
  const board = fromTemplate('Maintenance');
  expect(board.widgets.map(({ layout }) => layout)).toEqual([
    { x: 0, y: 0, w: 7, h: 5 },
    { x: 7, y: 0, w: 5, h: 5 },
    { x: 0, y: 5, w: 7, h: 5 },
    { x: 7, y: 5, w: 5, h: 5 },
  ]);
  server.use(
    http.get('*/api/v1/application/info', () => HttpResponse.json({ version: 'fixture', availableUpdate: null })),
    http.get('*/api/v1/profile', () => HttpResponse.json({ authorization: { isAdministrator: true } })),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [] })),
    http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
    http.get('*/api/v1/activities/recent', () => HttpResponse.json([])),
    http.get('*/api/v1/dashboards/fleet', () =>
      HttpResponse.json({ rows: [], states: [], total: 0, problems: 0, updates: 0, alerts: 0 }),
    ),
    http.get('*/api/v1/instance/schedules/upcoming', () =>
      HttpResponse.json({
        items: [
          {
            purpose: 'Backup',
            ownerId: 'backup-id',
            name: 'Nightly volumes',
            cron: '0 2 * * *',
            timeZone: 'Europe/Paris',
            nextAt: '2026-11-29T00:00:00Z',
          },
        ],
      }),
    ),
    http.get('*/api/v1/updates', () =>
      HttpResponse.json({
        installedVersion: '0.1.4',
        available: null,
        checkError: 'Release feed unavailable',
        lastAttempt: '2026-11-23T09:00:00Z',
        lastSuccess: '2026-11-22T08:00:00Z',
        checksEnabled: true,
        databaseVersion: '17.1',
        databaseInstallation: 'Bundled',
        databaseManaged: true,
        databaseAvailable: '17.2',
      }),
    ),
  );
  renderCitadel(
    <AppProvider>
      <DashboardGrid configuration={board} />
    </AppProvider>,
  );
  const schedules = within(await screen.findByRole('region', { name: 'Upcoming schedules' }));
  const schedule = await schedules.findByRole('link', { name: 'Run backup · Nightly volumes' });
  expect(schedule).toHaveAttribute('href', '/backup-policies/edit/backup-id');
  expect(schedule.closest('li')?.querySelector('time')).toHaveAttribute('datetime', '2026-11-29T00:00:00.000Z');
  expect(schedules.getByText('Daily at 02:00 · Europe/Paris')).toBeVisible();
  expect(schedules.getByRole('link', { name: 'View schedules' })).toHaveAttribute('href', '/instance/schedules');
  const updates = within(screen.getByRole('region', { name: 'Instance updates' }));
  expect(await updates.findByText('Check failed')).toBeVisible();
  expect(updates.getByText('Release feed unavailable')).toBeVisible();
  expect(updates.getByText('Last attempt').querySelector('time')).toHaveAttribute(
    'datetime',
    '2026-11-23T09:00:00.000Z',
  );
  expect(updates.getByText('0.1.4')).toBeVisible();
  expect(updates.getByText('Available 17.2')).toBeVisible();
  expect(updates.getByText('Last successful Core check')).toBeVisible();
  expect(updates.getByRole('link', { name: 'View updates' })).toHaveAttribute('href', '/updates');
});

it('explains why database updates are blocked using the shared status read', async () => {
  const config = fromTemplate('Blank');
  config.widgets = [makeWidget('Updates'), makeWidget('Updates')];
  const status = vi.fn(() =>
    HttpResponse.json({
      installedVersion: '0.1.4',
      databaseVersion: '17.1',
      databaseInstallation: 'Bundled',
      databaseManaged: false,
      databaseUpdateReason: 'Database version could not be verified.',
    }),
  );
  server.use(
    http.get('*/api/v1/application/info', () => HttpResponse.json({})),
    http.get('*/api/v1/profile', () => HttpResponse.json({ authorization: { isAdministrator: true } })),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [] })),
    http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
    http.get('*/api/v1/updates', status),
  );
  renderCitadel(
    <AppProvider>
      <DashboardGrid configuration={config} />
    </AppProvider>,
  );
  expect(await screen.findAllByText('Database version could not be verified.')).toHaveLength(2);
  expect(screen.getAllByText('Update blocked')).toHaveLength(2);
  expect(status).toHaveBeenCalledTimes(1);
});

it.each([
  [DashboardStateKind.Platform, 'Platforms', 'Online', 'Offline'],
  [DashboardStateKind.Deployment, 'Deployments', 'Healthy', 'Failed'],
  [DashboardStateKind.Stack, 'Stacks', 'Healthy', 'Failed'],
  [DashboardStateKind.Container, 'Containers', 'Running', 'Exited'],
  [DashboardStateKind.SwarmService, 'Swarm services', 'Healthy', 'Degraded'],
])('shows a donut and status drill-down for %s', async (kind, label, firstState, secondState) => {
  const members = vi.fn(({ request }: { request: Request }) => {
    expect(new URL(request.url).searchParams.get('kinds')).toBe(kind);
    expect(new URL(request.url).searchParams.get('state')).toBe(secondState);
    return HttpResponse.json({ rows: [], total: 0 });
  });
  server.use(
    http.get('*/api/v1/application/info', () => HttpResponse.json({})),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [] })),
    http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
    http.get('*/api/v1/dashboards/fleet', ({ request }) =>
      new URL(request.url).searchParams.get('read') === 'Members'
        ? members({ request })
        : HttpResponse.json({
            states: [
              { kind, state: firstState, count: 3 },
              { kind, state: secondState, count: 1 },
            ],
          }),
    ),
  );
  const tile = { ...makeWidget('ResourceState'), settings: { kind: 'ResourceState', resourceKind: kind } };
  const { user } = renderCitadel(
    <AppProvider>
      <DashboardGrid configuration={{ ...fromTemplate('Blank'), widgets: [tile] }} />
    </AppProvider>,
  );
  const region = await screen.findByRole('region', { name: 'Resource state' });
  const widget = within(region);
  expect(await widget.findByText(label.toLowerCase())).toBeVisible();
  expect(region.querySelectorAll('.dashboard-state-ring > span')).toHaveLength(2);
  expect(widget.getByText('75%')).toBeVisible();
  await user.click(widget.getByRole('button', { name: `${secondState} 1 25%` }));
  expect(await screen.findByRole('dialog', { name: `${secondState} · ${label}` })).toBeVisible();
  await waitFor(() => expect(members).toHaveBeenCalledOnce());
});

it('searches across the paginated resource state sheet and opens the matching container', async () => {
  const widget = {
    ...makeWidget('ResourceState'),
    settings: { kind: 'ResourceState', resourceKind: 'Container' },
  } as const;
  const members = vi.fn(({ request }: { request: Request }) => {
    const query = new URL(request.url).searchParams;
    const matches = query.get('search') === 'postgres';
    return HttpResponse.json({
      total: matches ? 1 : 26,
      rows: [
        {
          id: matches ? 'postgres' : 'web',
          platformId: 'node-id',
          platformName: 'lab',
          kind: 'Container',
          name: matches ? 'database' : 'web',
          state: 'Running',
          image: matches ? 'postgres:17' : 'nginx:latest',
          publishedPorts: matches ? ['5432/tcp'] : ['8080/tcp'],
          reasons: [],
        },
      ],
    });
  });
  server.use(
    http.get('*/api/v1/application/info', () => HttpResponse.json({})),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [] })),
    http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
    http.get('*/api/v1/dashboards/fleet', ({ request }) =>
      new URL(request.url).searchParams.get('read') === 'Members'
        ? members({ request })
        : HttpResponse.json({ states: [{ kind: 'Container', state: 'Running', count: 26 }] }),
    ),
  );
  const { user } = renderCitadel(
    <AppProvider>
      <DashboardGrid configuration={{ ...fromTemplate('Blank'), widgets: [widget] }} />
    </AppProvider>,
  );
  await user.click(await screen.findByRole('button', { name: 'Running 26 100%' }));
  const sheet = within(await screen.findByRole('dialog', { name: 'Running · Containers' }));
  await sheet.findByText('26 matches');
  await user.click(sheet.getByRole('link', { name: /next/i }));
  await waitFor(() => expect(members).toHaveBeenCalledTimes(2));
  await user.type(sheet.getByRole('searchbox'), 'postgres');
  expect(await sheet.findByRole('link', { name: 'database' })).toHaveAttribute(
    'href',
    '/platforms/node-id/containers/postgres',
  );
  expect(sheet.getByText('5432/tcp')).toBeVisible();
  expect(sheet.getByText('postgres:17', { exact: false })).toBeVisible();
  expect(sheet.getByText('lab')).toBeVisible();
  expect(
    members.mock.calls.map(([{ request }]) => {
      const query = new URL(request.url).searchParams;
      return [query.get('search'), query.get('offset'), query.get('state')];
    }),
  ).toEqual([
    [null, '0', 'Running'],
    [null, '25', 'Running'],
    ['postgres', '0', 'Running'],
  ]);
});

it.each([
  [null, 'No Docker service is linked yet. Check the service’s deployment status.'],
  ['docker-id', 'Service statistics require access to the hosting platform.'],
])('explains unavailable Swarm charts without fetching history for %s', async (dockerServiceId, reason) => {
  const id = '10000000-0000-4000-8000-000000000001';
  const config = fromTemplate('Blank');
  config.widgets = [
    {
      ...makeWidget('Metrics'),
      settings: { ...metricSettings(), source: { kind: DashboardSourceKind.SwarmService, id } },
    },
  ];
  const history = vi.fn(() => HttpResponse.json({ stats: [] }));
  server.use(
    http.get('*/api/v1/dashboards/sources', () =>
      HttpResponse.json([
        { id, name: 'Web', platformId: 'host', matchesTags: true, status: 'Failed', dockerServiceId },
      ]),
    ),
    http.get('*/api/v1/platforms/:platformId/swarm/services/:resourceId/stats', history),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/application/info', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [] })),
    http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
  );
  const queryClient = createQueryClient();
  // A platform grant may disappear while an earlier chart read is still cached.
  const key = ['getSwarmServiceStats', { platformId: 'host', resourceId: 'docker-id', query: { minutes: 60 } }];
  queryClient.setQueryData(key, { data: { complete: false, observedTasks: 2, expectedTasks: 3, stats: [] } });
  renderCitadel(
    <AppProvider>
      <DashboardGrid configuration={config} />
    </AppProvider>,
    { queryClient },
  );
  expect(await screen.findByText(reason)).toBeVisible();
  expect(screen.queryByText(/Partial coverage/)).toBeNull();
  expect(queryClient.getQueryCache().find({ queryKey: key })?.getObserversCount()).toBe(0);
  expect(screen.getByRole('link', { name: 'Web' })).toHaveAttribute('href', '/swarm-services/edit/' + id);
  if (dockerServiceId) {
    const setPlatforms = (platforms: { id: string; name: string }[]) =>
      act(() => {
        queryClient.setQueryData(['listPlatforms', {}], { data: { platforms } });
      });
    setPlatforms([{ id: 'host', name: 'Paris' }]);
    expect(await screen.findByText('Partial coverage · 2 of 3 tasks')).toBeVisible();
    expect(screen.getByRole('link', { name: 'Web · Paris' })).toBeVisible();
    setPlatforms([]);
    expect(await screen.findByText(reason)).toBeVisible();
    expect(screen.queryByText(/Partial coverage/)).toBeNull();
    expect(screen.queryByText('Web · Paris')).toBeNull();
    expect(queryClient.getQueryCache().find({ queryKey: key })?.getObserversCount()).toBe(0);
  }
  expect(history).not.toHaveBeenCalled();
});

it.each([DashboardSourceKind.Platform, DashboardSourceKind.Deployment])(
  'shares pinned %s chart history and its live owner across widget layout changes',
  async (kind) => {
    const live = new FakeRealtimeConnection();
    vi.spyOn(transport, 'createRealtimeConnection').mockReturnValue(live);
    const id = '10000000-0000-4000-8000-000000000001';
    const config = fromTemplate('Infrastructure and capacity');
    config.widgets.push({
      ...makeWidget('Metrics'),
      title: 'Network traffic',
      settings: metricSettings(DashboardMetric.Network),
    });
    config.widgets = config.widgets
      .filter((w) => w.settings.kind === 'Metrics')
      .map((w) => (w.settings.kind === 'Metrics' ? { ...w, settings: { ...w.settings, source: { kind, id } } } : w));
    const history = vi.fn(() => HttpResponse.json({ stats: [] }));
    const metadata = vi.fn(() =>
      HttpResponse.json([{ id, name: 'Host', status: 'Online', matchesTags: true, platformId: id }]),
    );
    server.use(
      http.get('*/api/v1/dashboards/sources', metadata),
      http.get(`*/api/v1/${kind === 'Platform' ? 'platforms' : 'deployments'}/:id/stats`, history),
      http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
      http.get('*/api/v1/application/info', () => HttpResponse.json({ realtimeTransport: 'WebSocketV1' })),
      http.get('*/api/v1/platforms', () =>
        HttpResponse.json({ platforms: kind === 'Deployment' ? [{ id, name: 'Paris' }] : [] }),
      ),
      http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
    );
    const board = () => (
      <AppProvider>
        <DashboardGrid configuration={config} />
      </AppProvider>
    );
    const { rerender } = renderCitadel(board());
    await waitFor(() => expect(screen.getAllByText('No measurements in this range.')).toHaveLength(3), {
      timeout: 5000,
    });
    expect(history).toHaveBeenCalledTimes(1);
    expect(metadata).toHaveBeenCalledTimes(1);
    config.widgets = config.widgets.map((w) => ({
      ...w,
      title: w.title + ' edited',
      layout: { ...w.layout, h: w.layout.h + 1 },
    }));
    rerender(board());
    expect(history).toHaveBeenCalledTimes(1);
    expect(metadata).toHaveBeenCalledTimes(1);
    if (kind === DashboardSourceKind.Deployment) {
      expect(screen.getAllByRole('link', { name: 'Host · Paris' })).toHaveLength(3);
      await waitFor(() =>
        expect(
          live.invoke.mock.calls.filter(([op, group]) => op === 'JoinGroup' && group === 'deployment-stats:' + id),
        ).toHaveLength(1),
      );
      expect(live.listenerCount('WorkloadStatsUpdated')).toBe(1);
      expect(live.invoke.mock.calls.some(([, group]) => String(group).startsWith('containers:'))).toBe(false);
    }
  },
);

it('links to full statistics without fetching an oversized stack history', async () => {
  const id = '10000000-0000-4000-8000-000000000002';
  const config = fromTemplate('Infrastructure and capacity');
  config.widgets = config.widgets
    .filter((w) => w.settings.kind === 'Metrics')
    .slice(0, 1)
    .map((w) =>
      w.settings.kind === 'Metrics'
        ? { ...w, settings: { ...w.settings, source: { kind: DashboardSourceKind.Stack, id } } }
        : w,
    );
  const history = vi.fn(() => HttpResponse.json({ services: [] }));
  server.use(
    http.get('*/api/v1/dashboards/sources', () =>
      HttpResponse.json([
        { id, name: 'Large stack', status: 'Running', matchesTags: true, exceedsChartSeriesLimit: true },
      ]),
    ),
    http.get('*/api/v1/stacks/:id/stats', history),
    http.get('*/api/v1/application/info', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [] })),
    http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
  );
  renderCitadel(
    <AppProvider>
      <DashboardGrid configuration={config} />
    </AppProvider>,
  );
  expect(await screen.findByRole('link', { name: 'Full statistics' })).toHaveAttribute(
    'href',
    expect.stringContaining(id),
  );
  expect(history).not.toHaveBeenCalled();
});

it('investigates the full Updates selection with its original scope and server-side paging', async () => {
  const board = fromTemplate('Overview');
  board.widgets = board.widgets.filter((w) => w.settings.kind === 'NeedsAttention');
  for (const w of board.widgets) {
    if (w.settings.kind === 'NeedsAttention') w.settings.kinds = [DashboardFleetKind.Stack];
  }
  const reads: URLSearchParams[] = [];
  server.use(
    http.get('*/api/v1/dashboards/fleet', ({ request }) => {
      const q = new URL(request.url).searchParams;
      reads.push(q);
      const page = Number(q.get('offset') ?? 0);
      const name = q.get('tab') === 'Updates' ? (page === 25 ? 'Last stack' : 'Update only stack') : 'Offline platform';
      return HttpResponse.json({
        rows: [
          {
            id: 'row' + page,
            kind: 'Stack',
            name,
            state: 'Healthy',
            reasons: [{ code: 'New Git commit', occurrences: 1 }],
          },
        ],
        total: 31,
        updates: 30,
        problems: 2,
        alerts: 0,
        states: [],
      });
    }),
    http.get('*/api/v1/application/info', () => HttpResponse.json({})),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [] })),
    http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
  );
  const { user } = renderCitadel(
    <AppProvider>
      <DashboardGrid configuration={board} />
    </AppProvider>,
  );
  await screen.findByText('Offline platform');
  await user.click(screen.getByRole('radio', { name: 'Updates 30' }));
  await screen.findByText('Update only stack');
  await user.click(screen.getByRole('button', { name: 'View all 30 resources' }));
  const sheet = within(await screen.findByRole('dialog', { name: 'Needs attention' }));
  await sheet.findByText('Update only stack');
  const next = sheet.getByRole('link', { name: /next/i });
  await user.click(next);
  expect(await sheet.findByText('Last stack')).toBeVisible();
  expect(reads.every((q) => q.get('kinds') === 'Stack')).toBe(true);
  expect(reads.filter((q) => q.get('limit') === '25').map((q) => [q.get('tab'), q.get('offset')])).toEqual([
    ['Updates', '0'],
    ['Updates', '25'],
  ]);
});

it('details each image update with its workload and platform', async () => {
  const board = fromTemplate('Overview');
  board.widgets = board.widgets.filter((w) => w.settings.kind === 'NeedsAttention');
  const alert = '30000000-0000-4000-8000-000000000001';
  const update = (service: string, image: string, current: string, evidence: string) => ({
    code: 'Image update',
    occurrences: 1,
    observedAt: '2026-12-01T10:00:00Z',
    target: alert,
    service,
    image,
    currentEvidence: current,
    evidence,
  });
  server.use(
    http.get('*/api/v1/dashboards/fleet', () =>
      HttpResponse.json({
        rows: [
          {
            id: 'stack-1',
            kind: 'Stack',
            name: 'voting-app',
            platformName: 'demo-host',
            state: 'Healthy',
            reasons: [
              update('redis', 'redis:7', 'sha256:aaaaaaaaaaaaaaaaaaaa', 'sha256:bbbbbbbbbbbbbbbbbbbb'),
              {
                ...update('vote', 'voting/vote:latest', 'sha256:cccccccccccccccccccc', 'sha256:dddddddddddddddddddd'),
                imageDetails: [
                  {
                    os: 'linux',
                    architecture: 'amd64',
                    currentVersion: '1.8.4',
                    availableVersion: '1.9.0',
                    rebuilt: false,
                  },
                ],
              },
            ],
          },
        ],
        total: 1,
        updates: 1,
        problems: 0,
        alerts: 0,
        states: [],
      }),
    ),
    http.get('*/api/v1/application/info', () => HttpResponse.json({})),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [] })),
    http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
  );
  const { user } = renderCitadel(
    <AppProvider>
      <DashboardGrid configuration={board} />
    </AppProvider>,
  );
  await user.click(await screen.findByRole('button', { name: /voting-app/ }));
  const sheet = within(await screen.findByRole('dialog', { name: 'voting-app' }));
  expect(sheet.getByText('Stack · demo-host')).toBeVisible();
  expect(sheet.getByRole('link', { name: 'Open stack' })).toHaveAttribute('href', '/stacks/edit/stack-1');
  expect(sheet.getByText('Image updates')).toBeVisible();
  expect(sheet.getByText('Image updates').closest('section')).toHaveClass('bg-sidebar');
  expect(sheet.getByText('2 images')).toBeVisible();
  expect(sheet.getByText('redis:7')).toBeVisible();
  expect(sheet.getByText('voting/vote:latest')).toBeVisible();
  expect(sheet.getAllByText('Running digest')).toHaveLength(2);
  expect(sheet.getAllByText('Available digest')).toHaveLength(2);
  expect(sheet.getByText('Image changed · version unknown')).toBeVisible();
  expect(sheet.getAllByText('Last successful check')).toHaveLength(2);
  expect(sheet.getByText('1.8.4 → 1.9.0')).toBeVisible();
  expect(sheet.getByText('linux/amd64')).toBeVisible();
  expect(sheet.getByText('sha256:aaaaaaaaaaaaaaaaaaaa')).toBeVisible();
  expect(sheet.getByText('sha256:dddddddddddddddddddd')).toBeVisible();
  expect(sheet.getAllByRole('button', { name: 'Open alert' })).toHaveLength(1);
});

it('resolves shared watchlist pins once, preserves order, and hides unavailable sources', async () => {
  const board = fromTemplate('Blank');
  const ids = [1, 2, 3, 4].map((i) => '10000000-0000-4000-8000-00000000000' + i);
  const pins = ids.map((id) => ({ kind: DashboardSourceKind.Deployment, id }));
  board.widgets = [
    { ...makeWidget('Watchlist'), title: 'My watchlist', settings: { kind: 'Watchlist', pins } },
    {
      ...makeWidget('Watchlist'),
      title: 'Other watchlist',
      layout: { x: 6, y: 0, w: 6, h: 5 },
      settings: { kind: 'Watchlist', pins: [pins[1]] },
    },
  ];
  const metadata = vi.fn(() =>
    HttpResponse.json([
      { id: ids[1], name: 'Beta app', status: 'Healthy', matchesTags: true },
      { id: ids[0], name: 'Zulu app', status: 'Degraded', matchesTags: true, platformId: 'platform-a' },
      { id: ids[3], name: 'Hidden by filter', status: 'Failed', matchesTags: false },
    ]),
  );
  const details = vi.fn(() =>
    HttpResponse.json({
      id: ids[0],
      name: 'Zulu app',
      status: 'Degraded',
      latestActivityView: {
        status: 'Failure',
        createdAt: '2026-11-01T10:00:00Z',
        info: { $type: 'DeploymentApplied', result: { message: 'Container name is already in use.' } },
      },
    }),
  );
  server.use(
    http.get('*/api/v1/deployments/:id', details),
    http.get('*/api/v1/dashboards/sources', metadata),
    http.get('*/api/v1/application/info', () => HttpResponse.json({})),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [{ id: 'platform-a', name: 'Paris' }] })),
    http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
  );
  const { user } = renderCitadel(
    <AppProvider>
      <DashboardGrid configuration={board} />
    </AppProvider>,
  );
  const widget = within(await screen.findByRole('region', { name: 'My watchlist' }));
  await widget.findByText('Zulu app');
  expect(await widget.findByText('Paris')).toBeVisible();
  expect(widget.getAllByRole('listitem').map((row) => row.textContent)).toEqual([
    expect.stringContaining('Zulu app'),
    expect.stringContaining('Beta app'),
    'Resource unavailable.',
    'Outside current filter.',
  ]);
  expect(screen.queryByText('Hidden by filter')).toBeNull();
  expect(metadata).toHaveBeenCalledTimes(1);
  expect(details).not.toHaveBeenCalled();
  const trigger = widget.getByRole('button', { name: 'View health for Zulu app' });
  await user.hover(trigger);
  const preview = within(await screen.findByRole('dialog', { name: 'Zulu app' }));
  expect(preview.getByText('Degraded')).toBeVisible();
  await user.unhover(trigger);
  await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Zulu app' })).toBeNull());
  await user.hover(trigger);
  const reopened = within(await screen.findByRole('dialog', { name: 'Zulu app' }));
  expect(details).not.toHaveBeenCalled();
  await user.click(reopened.getByRole('button', { name: 'View details' }));
  expect(await screen.findByRole('dialog', { name: 'Health details' })).toBeVisible();
  expect(await screen.findByText('Container name is already in use.')).toBeVisible();
  expect(details).toHaveBeenCalledTimes(1);
});

it.each([false, true])(
  'distinguishes zero affected resources from open events with a summary present: %s',
  async (includeSummary) => {
    const board = fromTemplate('Overview');
    board.widgets = board.widgets.filter(
      (w) => w.settings.kind === 'NeedsAttention' || (includeSummary && w.settings.kind === 'FleetSummary'),
    );
    const summaries = vi.fn();
    server.use(
      http.get('*/api/v1/dashboards/fleet', ({ request }) => {
        const summary = new URL(request.url).searchParams.get('read') === 'Summary';
        if (summary) summaries();
        return HttpResponse.json({ states: [], rows: [], total: 0, updates: 0, problems: 0, alerts: summary ? 25 : 0 });
      }),
      http.get('*/api/v1/application/info', () => HttpResponse.json({})),
      http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
      http.get('*/api/v1/profile', () => HttpResponse.json({ authorization: { writableResourceTypes: [] } })),
      http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [] })),
      http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
    );
    renderCitadel(
      <AppProvider>
        <DashboardGrid configuration={board} />
      </AppProvider>,
    );
    await screen.findByText('No matching resource issues or updates.');
    expect(
      await screen.findByRole('button', { name: includeSummary ? 'Review 25 open alerts' : 'Review open alerts' }),
    ).toBeVisible();
    expect(summaries).toHaveBeenCalledTimes(includeSummary ? 1 : 0);
  },
);

const emptyFleet = {
  states: [],
  rows: [],
  total: 0,
  security: 0,
  alerts: 0,
  updates: 0,
  problems: 0,
  backups: 0,
  securityTotal: 0,
};
const securityScope = JSON.stringify({
  group: 'dashboard',
  projection: 'getDashboardFleet',
  tags: [],
  query: { limit: 5, read: 'Attention', tab: 'Security' },
});
const securitySnapshot = collectionEventKey(securityScope, 'DashboardSnapshot');

function renderAttention(page: Record<string, unknown>, live = false, onRead = vi.fn()) {
  const board = fromTemplate('Overview');
  board.widgets = board.widgets.filter((w) => w.settings.kind === 'NeedsAttention');
  if (live) {
    for (const w of board.widgets) {
      if (w.settings.kind === 'NeedsAttention') w.settings.tab = DashboardAttentionTab.Security;
    }
  }
  server.use(
    http.get('*/api/v1/dashboards/fleet', async () => {
      await onRead();
      return HttpResponse.json({ ...emptyFleet, securityTotal: page.security ?? 0, ...page });
    }),
    http.get('*/api/v1/application/info', () => HttpResponse.json(live ? { realtimeTransport: 'WebSocketV1' } : {})),
    http.get('*/api/v1/profile', () => HttpResponse.json({ authorization: { writableResourceTypes: [] } })),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [] })),
    http.get('*/api/v1/alertEvents', () => HttpResponse.json({ pagedResult: { items: [], totalCount: 0 } })),
  );
  return renderCitadel(
    <AppProvider>
      <DashboardGrid configuration={board} />
    </AppProvider>,
  );
}

it.each([
  ['Disabled', 'Workload security checks are disabled on all matching platforms.'],
  ['Pending', 'Waiting for the first security check.'],
  ['Incomplete', 'Some security checks are pending or out of date.'],
  ['NoWorkloads', 'No deployed workloads to check.'],
  ['Checked', 'No security findings.'],
])('distinguishes %s security coverage from a clean check', async (securityState, message) => {
  const { user } = renderAttention({ securityState });
  await user.click(await screen.findByRole('radio', { name: 'Security 0' }));
  expect(await screen.findByText(message)).toBeVisible();
  expect(screen.queryByRole('link', { name: 'Configure security' })).toBeNull();
  expect(screen.queryByRole('button', { name: /Review open alerts/ })).toBeNull();
});

it('shows Security and Backups setup reminders in All as informational rows', async () => {
  renderAttention({
    total: 2,
    backups: 1,
    securityTotal: 1,
    securityState: 'Incomplete',
    rows: [
      { kind: 'Stack', id: 'api', name: 'API', reasons: [{ code: 'No backup policies', occurrences: 1 }] },
      { kind: 'Platform', id: 'host', name: 'Host', reasons: [{ code: 'No host check recorded', occurrences: 1 }] },
    ],
  });
  expect(await screen.findByText('No backup policies')).toHaveClass('bg-status-info-subtle');
  expect(screen.getByText('No host check recorded')).toHaveClass('bg-status-info-subtle');
  expect(screen.getAllByRole('radio')).toHaveLength(5);
  for (const name of ['All 2', 'Problems 0', 'Security 1', 'Updates 0', 'Backups 1']) {
    expect(screen.getByRole('radio', { name })).toBeVisible();
  }
  expect(screen.getByRole('button', { name: 'View all 2 resources' })).toBeVisible();
});

it.each([
  ['Backups', 'Stack', 'No backup policies', 'Create a backup policy', 'info'],
  ['Security', 'Platform', 'No host check recorded', 'Connect PackageKit', 'info'],
  ['Security', 'Platform', 'Host checks unavailable', 'no usable package update report', 'info'],
  ['Backups', 'Deployment', 'Unprotected storage', 'At least one storage mount'],
  ['Backups', 'BackupPolicy', 'Backup overdue', 'Scheduled for'],
  ['Security', 'Platform', 'Host checks stale', 'at least six hours old', 'info'],
  ['Security', 'Deployment', 'Security check pending', 'first completed workload security check', 'info'],
])('prioritizes the %s reason on a %s with %s', async (tab, kind, code, detail, tone = 'warning') => {
  const { user } = renderAttention({
    total: 1,
    [tab === 'Security' ? 'securityTotal' : 'backups']: 1,
    rows: [
      {
        id: 'owner',
        name: 'Production',
        kind,
        state: 'Online',
        reasons: [
          { code: 'Warning alert', occurrences: 1 },
          { code, observedAt: '2026-12-01T10:00:00Z', occurrences: 1 },
        ],
      },
    ],
  });
  await user.click(await screen.findByRole('radio', { name: `${tab} 1` }));
  expect(await screen.findByText(code)).toHaveClass('bg-status-' + tone + '-subtle');
  await user.click(await screen.findByRole('button', { name: new RegExp('Production.*' + code) }));
  const sheet = await screen.findByRole('dialog', { name: 'Production' });
  expect(sheet).toHaveTextContent(detail);
  if (kind === 'Platform')
    expect(within(sheet).getByRole('link', { name: 'Review host checks' })).toHaveAttribute(
      'href',
      '/platforms/edit/owner#security',
    );
  expect(within(sheet).queryByRole('link', { name: 'Open backup run' })).toBeNull();
});

it('does not imply a clean security check for an empty Backups filter', async () => {
  const { user } = renderAttention({});
  await user.click(await screen.findByRole('radio', { name: 'Backups 0' }));
  expect(await screen.findByText('No matching backup issues.')).toBeVisible();
  expect(screen.queryByRole('button', { name: /Review open alerts/ })).toBeNull();
});

it('counts monitoring gaps in Security without claiming a clean check', async () => {
  const { user } = renderAttention({
    securityState: 'Incomplete',
    securityTotal: 2,
    rows: [
      { kind: 'Platform', id: 'host', name: 'Host', reasons: [{ code: 'No host check recorded', occurrences: 1 }] },
      { kind: 'Stack', id: 'api', name: 'API', reasons: [{ code: 'Security check pending', occurrences: 1 }] },
    ],
  });
  await user.click(await screen.findByRole('radio', { name: 'Security 2' }));
  expect(await screen.findByRole('heading', { name: 'Monitoring gaps' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'View all 2 resources' })).toBeVisible();
  expect(screen.queryByText('No security findings.')).toBeNull();
});

it('links directly to a configurable disabled platform', async () => {
  const { user } = renderAttention({
    securityState: 'Disabled',
    canConfigureSecurity: true,
    securityPlatformId: 'host',
  });
  await user.click(await screen.findByRole('radio', { name: 'Security 0' }));
  expect(await screen.findByRole('link', { name: 'Configure security' })).toHaveAttribute(
    'href',
    '/platforms/edit/host#security',
  );
});

it.each([
  ['Stack', 'Failed', 'Host port already allocated.', 'review the last operation in Activities'],
  ['Deployment', 'Degraded', 'Container name in use.', 'check the linked container'],
  ['SwarmService', 'Degraded', '2 of 3 tasks are running.', 'check the service tasks'],
  ['Platform', 'Offline', 'Connection refused.', 'check its connection'],
] as const)('shows the recorded %s diagnostic in the problem drawer', async (kind, state, evidence, nextStep) => {
  const { user } = renderAttention({
    total: 1,
    problems: 1,
    rows: [
      {
        id: 'resource-1',
        name: 'counter-2',
        kind,
        state,
        reasons: [{ code: state, occurrences: 1, evidence, observedAt: '2026-12-01T10:00:00Z' }],
      },
    ],
  });
  await user.click(await screen.findByRole('button', { name: /counter-2/ }));
  const drawer = within(await screen.findByRole('dialog', { name: 'counter-2' }));
  expect(drawer.getByText(evidence)).toBeVisible();
  expect(drawer.getByText(evidence).closest('section')).toHaveClass(
    state === 'Degraded' ? 'bg-status-warning-subtle' : 'bg-status-danger-subtle',
  );
  expect(drawer.getByText(nextStep, { exact: false })).toBeVisible();
  expect(drawer.getByText(/Observed/)).toBeVisible();
});

it('explains a failed backup from the attention page without another request', async () => {
  const onRead = vi.fn();
  const { user } = renderAttention(
    {
      total: 1,
      problems: 1,
      rows: [
        {
          kind: 'BackupPolicy',
          id: 'policy',
          name: 'Nightly',
          state: 'Unknown',
          reasons: [{ code: 'Backup Failed', target: 'run-1', occurrences: 1, evidence: 'Repository unavailable.' }],
        },
      ],
    },
    false,
    onRead,
  );
  await user.click(await screen.findByRole('button', { name: /Nightly/ }));
  const drawer = within(await screen.findByRole('dialog', { name: 'Nightly' }));
  expect(drawer.getByText('Repository unavailable.')).toBeVisible();
  expect(drawer.getByText('Repository unavailable.').closest('section')).toHaveClass('bg-status-danger-subtle');
  expect(drawer.getByRole('link', { name: 'Open backup run' })).toHaveAttribute(
    'href',
    '/backup-policies/edit/policy?runId=run-1#runs',
  );
  expect(onRead).toHaveBeenCalledTimes(1);
});

it('shows one settings path and a direct link for Deployment security findings without another fleet read', async () => {
  const onRead = vi.fn();
  const { user } = renderAttention(
    {
      total: 1,
      security: 1,
      rows: [
        {
          id: 'web',
          name: 'nginx-01',
          kind: 'Deployment',
          state: 'Running',
          reasons: [
            {
              code: 'Policy findings',
              occurrences: 1,
              observedAt: '2026-12-01T10:00:00Z',
              findings: [
                'No-new-privileges is off. Enable Prevent privilege escalation under Config → Security, then redeploy.',
                'This container shares its cgroup namespace with the host. Select Private under Config → Security, then redeploy.',
              ],
            },
          ],
        },
      ],
    },
    false,
    onRead,
  );
  await user.click(await screen.findByRole('button', { name: /nginx-01.*2 policy findings/ }));
  const sheet = within(await screen.findByRole('dialog', { name: 'nginx-01' }));
  expect(sheet.getByText('2 findings')).toBeVisible();
  expect(sheet.getByText('Prevent privilege escalation').parentElement).toHaveTextContent(
    'Enable Prevent privilege escalation.',
  );
  expect(sheet.getByText('Cgroup namespace').parentElement).toHaveTextContent('Set Cgroup namespace to Private.');
  expect(sheet.getByText('Config → Advanced → Security')).toBeVisible();
  expect(sheet.queryByText('Redeploy to apply these changes.')).not.toBeInTheDocument();
  expect(sheet.getByRole('link', { name: 'Open security settings' })).toHaveAttribute(
    'href',
    '/deployments/edit/web?section=security#config',
  );
  expect(sheet.getByRole('link', { name: 'Open deployment' })).toHaveAttribute('href', '/deployments/edit/web');
  expect(sheet.getByText('Checked')).toBeVisible();
  expect(onRead).toHaveBeenCalledOnce();
});

it('retains truncation and the redeploy instruction for an enforced Deployment protection', async () => {
  const { user } = renderAttention({
    total: 1,
    security: 1,
    rows: [
      {
        id: 'api',
        name: 'API',
        kind: 'Deployment',
        state: 'Running',
        reasons: [
          {
            code: 'Policy findings',
            occurrences: 1,
            truncated: true,
            findings: ['No-new-privileges is off. Select Redeploy to enable it.'],
          },
        ],
      },
    ],
  });
  await user.click(await screen.findByRole('button', { name: /API.*1\+ policy findings/ }));
  const sheet = within(await screen.findByRole('dialog', { name: 'API' }));
  expect(sheet.getByText('1+ findings')).toBeVisible();
  expect(sheet.getByText('Additional findings were omitted.')).toBeVisible();
  expect(sheet.getByText('Select Redeploy to enable it.')).toBeVisible();
  expect(sheet.queryByRole('link', { name: 'Open security settings' })).toBeNull();
});

it('shows the security reason for a failed stack and groups findings by service', async () => {
  const { user } = renderAttention({
    total: 2,
    problems: 1,
    security: 1,
    securityTotal: 2,
    rows: [
      {
        id: 'counter',
        name: 'Counter',
        kind: 'Stack',
        state: 'Failed',
        reasons: [
          { code: 'Failed', occurrences: 1 },
          {
            code: 'Policy findings',
            occurrences: 1,
            findings: ['Service redis: Missing limit. Set a limit.', 'Service redis: Private namespace required.'],
          },
        ],
      },
      {
        id: 'web',
        name: 'Web',
        kind: 'Deployment',
        state: 'Running',
        reasons: [{ code: 'Security check unverified', occurrences: 1, findings: ['Missing container.'] }],
      },
    ],
  });
  await user.click(await screen.findByRole('radio', { name: 'Security 2' }));
  expect(await screen.findByRole('heading', { name: 'Findings' })).toBeVisible();
  expect(screen.getByRole('heading', { name: 'Monitoring gaps' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'View all 2 resources' })).toBeVisible();
  const counter = await screen.findByRole('button', { name: /Counter.*2 policy findings/ });
  expect(screen.getByText('Security check unverified')).toBeVisible();
  await user.click(counter);
  const sheet = within(await screen.findByRole('dialog', { name: 'Counter' }));
  expect(sheet.getByText('No diagnostic message is available for this status.')).toBeVisible();
  expect(sheet.getByText(/review the last operation in Activities/)).toBeVisible();
  expect(sheet.getByText('Service').parentElement).toContainElement(sheet.getByText('redis'));
  expect(sheet.getByText('redis')).toBeVisible();
  expect(sheet.getByText('Set a limit.')).toBeVisible();
  expect(sheet.getByText('Private namespace required.')).toBeVisible();
  expect(sheet.queryByRole('link', { name: 'Open security settings' })).toBeNull();
  await user.keyboard('{Escape}');
  await user.click(await screen.findByRole('button', { name: /Web.*Security check unverified/ }));
  const unverified = within(await screen.findByRole('dialog', { name: 'Web' }));
  expect(unverified.getByText('Missing container.')).toBeVisible();
  expect(unverified.queryByText('1 finding')).toBeNull();
  expect(unverified.queryByRole('link', { name: 'Open security settings' })).toBeNull();
});

it('clears a finding on the saved Security tab when the dashboard receives a clean snapshot', async () => {
  const live = new FakeRealtimeConnection();
  vi.spyOn(transport, 'createRealtimeConnection').mockReturnValue(live);
  renderAttention(
    {
      rows: [
        {
          id: 'api',
          name: 'API',
          kind: 'Deployment',
          state: 'Running',
          reasons: [{ code: 'Policy findings', occurrences: 1, findings: ['Missing limit.'] }],
        },
      ],
      security: 1,
      total: 1,
    },
    true,
  );
  expect(await screen.findByText('1 policy finding')).toBeVisible();
  expect(screen.getByRole('radio', { name: 'Security 1' })).toBeChecked();
  await waitFor(() => expect(live.listenerCount(securitySnapshot)).toBe(1));
  act(() => live.emit(securitySnapshot, { ...emptyFleet, securityState: 'Checked' }));
  expect(await screen.findByText('No security findings.')).toBeVisible();
  expect(screen.getByRole('radio', { name: 'Security 0' })).toBeChecked();
  expect(screen.queryByText('1 policy finding')).toBeNull();
});

it.each([
  { initial: 26, page: 2, total: 25, target: 1 },
  { initial: 76, page: 4, total: 10, target: 1 },
  { initial: 76, page: 4, total: 26, target: 2 },
  { initial: 76, page: 4, total: 0, target: 0 },
])('recovers when $initial live results shrink to $total', async ({ initial, page, total, target }) => {
  const live = new FakeRealtimeConnection();
  vi.spyOn(transport, 'createRealtimeConnection').mockReturnValue(live);
  const onRead = vi.fn();
  const row = {
    id: 'api',
    name: 'API',
    kind: 'Deployment',
    state: 'Running',
    reasons: [{ code: 'Policy findings', occurrences: 1, findings: ['Missing limit.'] }],
  };
  const { user } = renderAttention({ rows: [row], security: 1, securityTotal: initial, total: initial }, true, onRead);
  await user.click(await screen.findByRole('button', { name: `View all ${initial} resources` }));
  const sheet = within(await screen.findByRole('dialog', { name: 'Needs attention' }));
  await user.click(await sheet.findByRole('link', { name: String(page) }));
  const snapshot = (offset: number) =>
    collectionEventKey(
      JSON.stringify({
        group: 'dashboard',
        projection: 'getDashboardFleet',
        tags: [],
        query: { limit: 25, offset, read: 'Attention', tab: 'Security' },
      }),
      'DashboardSnapshot',
    );
  const current = snapshot((page - 1) * 25);
  await waitFor(() => expect(live.listenerCount(current)).toBe(1));
  await sheet.findByText('API');
  onRead.mockClear();
  live.invoke.mockClear();
  const remaining = { ...emptyFleet, total, securityTotal: total, securityState: 'Incomplete' };
  act(() => live.emit(current, remaining));
  await sheet.findByText(`${total} matching resources`);
  expect(sheet.getByText('No resources remain on this page.')).toBeVisible();
  expect(sheet.queryByRole('link', { name: /next/i })).toBeNull();
  expect(onRead).not.toHaveBeenCalled();
  if (!target) {
    expect(sheet.queryByRole('link', { name: /previous/i })).toBeNull();
    return;
  }
  await user.click(sheet.getByRole('link', { name: /previous/i }));
  const last = snapshot((target - 1) * 25);
  await waitFor(() => expect(live.listenerCount(last)).toBe(1));
  expect(live.invoke.mock.calls.filter(([op]) => op === 'JoinGroup')).toHaveLength(1);
  if (target === 1) expect(onRead).not.toHaveBeenCalled();
  act(() => live.emit(last, { ...remaining, rows: [{ ...row, name: 'Worker' }] }));
  expect(await sheet.findByText('Worker')).toBeVisible();
  if (target === 1) expect(sheet.queryByRole('link', { name: /next/i })).toBeNull();
});

it('replaces the display deadline and waits for the server snapshot without fetching at expiry', async () => {
  const live = new FakeRealtimeConnection();
  vi.spyOn(transport, 'createRealtimeConnection').mockReturnValue(live);
  const onRead = vi.fn();
  const page = { securityState: 'Checked' };
  const { unmount } = renderAttention(page, true, onRead);
  await screen.findByText('No security findings.');
  await waitFor(() => expect(live.listenerCount(securitySnapshot)).toBe(1));
  onRead.mockClear();
  vi.useFakeTimers();
  try {
    const publish = async (ms: number) => {
      await act(async () => {
        live.emit(securitySnapshot, {
          ...emptyFleet,
          ...page,
          securityValidUntil: new Date(Date.now() + ms).toISOString(),
        });
        await vi.advanceTimersByTimeAsync(1);
      });
    };
    await publish(60_000);
    await publish(120_000);
    await act(() => vi.advanceTimersByTimeAsync(60_000));
    expect(screen.getByText('No security findings.')).toBeVisible();
    expect(onRead).not.toHaveBeenCalled();
    await act(() => vi.advanceTimersByTimeAsync(60_000));
    expect(screen.queryByText('No security findings.')).toBeNull();
    expect(screen.getByText('Some security checks are pending or out of date.')).toBeVisible();
    await act(() => vi.advanceTimersByTimeAsync(32 * 60_000));
    expect(onRead).not.toHaveBeenCalled();
    await publish(60_000);
    expect(screen.getByText('No security findings.')).toBeVisible();
  } finally {
    unmount();
    vi.useRealTimers();
  }
});

it('refreshes the configuration link when a delegated user loses the license entitlement', async () => {
  const live = new FakeRealtimeConnection();
  vi.spyOn(transport, 'createRealtimeConnection').mockReturnValue(live);
  const page = { securityState: 'Disabled', canConfigureSecurity: true };
  const onRead = vi.fn();
  renderAttention(page, true, onRead);
  await screen.findByRole('link', { name: 'Configure security' });
  await waitFor(() => expect(live.listenerCount('LicenseStateChanged')).toBeGreaterThan(0));
  onRead.mockClear();
  page.canConfigureSecurity = false;
  act(() => live.emit('LicenseStateChanged'));
  await waitFor(() => expect(screen.queryByRole('link', { name: 'Configure security' })).toBeNull());
  expect(onRead).toHaveBeenCalledTimes(1);
});

it('keeps the existing minute fallback while the dashboard subscription is disconnected', async () => {
  const live = new FakeRealtimeConnection();
  vi.spyOn(transport, 'createRealtimeConnection').mockReturnValue(live);
  const onRead = vi.fn();
  const page = { securityState: 'Checked' };
  const { unmount } = renderAttention(page, true, onRead);
  await screen.findByText('No security findings.');
  await waitFor(() => expect(live.listenerCount(securitySnapshot)).toBe(1));
  vi.useFakeTimers();
  try {
    await act(async () => live.reconnecting());
    onRead.mockClear();
    page.securityState = 'Incomplete';
    await act(() => vi.advanceTimersByTimeAsync(59_000));
    expect(onRead).not.toHaveBeenCalled();
    await act(() => vi.advanceTimersByTimeAsync(2_000));
    expect(onRead).toHaveBeenCalledTimes(1);
    expect(screen.getByText('Some security checks are pending or out of date.')).toBeVisible();
    await act(async () => live.reconnected());
    await act(() => vi.advanceTimersByTimeAsync(1_000));
    onRead.mockClear();
    await act(() => vi.advanceTimersByTimeAsync(120_000));
    expect(onRead).not.toHaveBeenCalled();
  } finally {
    unmount();
    vi.useRealTimers();
  }
});

it('shows a platform with both a host finding and a monitoring gap once, even with policy checks disabled', async () => {
  const { user } = renderAttention({
    securityState: 'Disabled',
    total: 1,
    security: 1,
    rows: [
      {
        kind: 'Platform',
        id: 'local',
        name: 'Host',
        state: 'Online',
        reasons: [
          { code: 'Host security updates', occurrences: 1, evidence: '3' },
          { code: 'Swarm node unavailable', occurrences: 1 },
        ],
      },
    ],
  });
  await user.click(await screen.findByRole('radio', { name: 'Security 1' }));
  expect(await screen.findByText('Monitoring gap')).toBeVisible();
  expect(screen.queryByRole('button', { name: /View all/ })).toBeNull();
  await user.click(await screen.findByRole('button', { name: /Host.*3 host security updates/ }));
  const drawer = within(await screen.findByRole('dialog', { name: 'Host' }));
  expect(drawer.getByRole('link', { name: 'Review host checks' })).toBeVisible();
  expect(drawer.getByRole('link', { name: 'Open host updates' })).toHaveAttribute(
    'href',
    '/platforms/edit/local#security',
  );
  expect(drawer.queryByRole('button', { name: 'Open alert' })).toBeNull();
});
