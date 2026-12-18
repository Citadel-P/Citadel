import { act, screen, waitFor } from '@testing-library/react';
import { Routes, Route } from 'react-router';
import { http, HttpResponse } from 'msw';
import { server } from '@/test/server';
import { renderCitadel } from '@/test/render-citadel';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import ResourcePage from '@/pages/resource';

vi.mock('@/lib/context/app-context', () => ({ usePlatformContext: () => ({ currentPlatform: undefined }) }));
vi.mock('@/components/custom/task-sheet', () => ({ default: () => null }));
vi.mock('@/lib/use-profile-date-time', () => ({ useProfileDateTimeFormatter: () => (value: string) => value }));

beforeEach(() => {
  server.use(
    http.get('http://localhost/api/v1/license/entitlements', () => HttpResponse.json({ capabilities: [] })),
    http.get('http://localhost/api/v1/updates/agents', () =>
      HttpResponse.json({ targets: [], schedule: { targets: [], enabled: false, cron: '0 3 * * *', timeZone: 'UTC' } }),
    ),
  );
});

it('updates the saved frequency through the existing installation realtime notification', async () => {
  let hours = 6;
  const lastAttempt = new Date().toISOString();
  const fake = new FakeRealtimeConnection();
  server.use(
    http.get('http://localhost/api/v1/profile', () => HttpResponse.json({ authorization: { isAdministrator: true } })),
    http.get('http://localhost/api/v1/installation/settings', () =>
      HttpResponse.json({
        updateChecksEnabled: true,
        updateChecksAllowed: true,
        updateCheckIntervalHours: hours,
        mfaPolicy: 'Optional',
        minimumMfaPolicy: 'Optional',
      }),
    ),
    http.get('http://localhost/api/v1/updates', () =>
      HttpResponse.json({
        instanceId: '019a0000-0000-7000-8000-000000000001',
        installedVersion: '0.1.1',
        channel: 'stable',
        checksAllowed: true,
        checksEnabled: true,
        lastAttempt,
        lastSuccess: lastAttempt,
      }),
    ),
  );
  renderCitadel(
    <Routes>
      <Route path=":type/:tab" element={<ResourcePage />} />
    </Routes>,
    {
      route: '/updates/config',
      groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
    },
  );
  await screen.findByRole('heading', { name: 'Updates' }, { timeout: 5000 });
  expect(await screen.findByRole('combobox', { name: 'Frequency' })).toHaveTextContent('Every 6 hours');
  hours = 12;
  act(() => fake.emit('InstallationSettingsChanged'));
  await waitFor(() => expect(screen.getByRole('combobox', { name: 'Frequency' })).toHaveTextContent('Every 12 hours'));
  const expectedCheck = new Date(Date.parse(lastAttempt) + 12 * 3_600_000).toISOString();
  expect(screen.getByText('Next automatic check')).toBeVisible();
  const schedule = screen.getByTitle(expectedCheck);
  expect(schedule).toHaveAttribute('datetime', expectedCheck);
  expect(schedule).toHaveAttribute('title', expectedCheck);
});

it('refreshes the database version through the existing update notification', async () => {
  let databaseVersion = '19.0';
  const fake = new FakeRealtimeConnection();
  server.use(
    http.get('http://localhost/api/v1/profile', () => HttpResponse.json({ authorization: { isAdministrator: true } })),
    http.get('http://localhost/api/v1/installation/settings', () =>
      HttpResponse.json({
        updateChecksEnabled: true,
        updateChecksAllowed: true,
        updateCheckIntervalHours: 6,
        mfaPolicy: 'Optional',
        minimumMfaPolicy: 'Optional',
      }),
    ),
    http.get('http://localhost/api/v1/updates', () =>
      HttpResponse.json({
        instanceId: '019a0000-0000-7000-8000-000000000001',
        installedVersion: '0.1.1',
        databaseVersion,
        channel: 'stable',
        checksAllowed: true,
        checksEnabled: true,
      }),
    ),
  );
  renderCitadel(
    <Routes>
      <Route path=":type/:tab" element={<ResourcePage />} />
    </Routes>,
    {
      route: '/updates/config',
      groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
    },
  );
  expect(await screen.findByText('PostgreSQL 19.0')).toBeVisible();
  databaseVersion = '19.1';
  act(() => fake.emit('ApplicationInfoChanged'));
  expect(await screen.findByText('PostgreSQL 19.1')).toBeVisible();
  expect(screen.queryByText('PostgreSQL 19.0')).not.toBeInTheDocument();
});

it('receives scoped activity events without refreshing the history list', async () => {
  const instanceId = '019a0000-0000-7000-8000-000000000001';
  const historyRead = vi.fn();
  const fake = new FakeRealtimeConnection();
  server.use(
    http.get('http://localhost/api/v1/profile', () => HttpResponse.json({ authorization: { isAdministrator: true } })),
    http.get('http://localhost/api/v1/updates', () =>
      HttpResponse.json({
        instanceId,
        installedVersion: '0.1.1',
        channel: 'stable',
        checksAllowed: true,
        checksEnabled: true,
      }),
    ),
    http.get('http://localhost/api/v1/activities', () => {
      historyRead();
      return HttpResponse.json({ pagedResult: { items: [], totalCount: 0, page: 1, pageSize: 25 } });
    }),
  );
  renderCitadel(
    <Routes>
      <Route path=":type/:tab" element={<ResourcePage />} />
    </Routes>,
    {
      route: '/updates/activities',
      groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
    },
  );
  await screen.findByRole('heading', { name: 'Updates' }, { timeout: 5000 });
  await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', `activity:Updates:${instanceId}`));
  await waitFor(() => expect(historyRead).toHaveBeenCalledOnce());
  const activity = {
    id: '019a0000-0000-7000-8000-000000000002',
    resourceType: 'Updates',
    resourceId: instanceId,
    resourceName: 'Citadel',
    eventType: 'UpdateDiscovered',
    status: 'Success',
    createdAt: '2026-11-01T12:00:00Z',
    actorType: 'System',
    actorName: 'Citadel',
    info: { $type: 'UpdateDiscovered', version: '0.1.2', releaseUrl: 'https://example.com/release' },
  };
  act(() => {
    fake.emit('ActivityEventReceived', {
      ...activity,
      id: 'unrelated',
      resourceId: 'another-instance',
      eventType: 'InstanceUpdateFailed',
      info: { ...activity.info, version: '9.9.9' },
    });
    fake.emit('ActivityEventReceived', activity);
    fake.emit('ActivityEventReceived', activity);
  });
  expect(await screen.findByText('Update Discovered')).toBeVisible();
  expect(screen.getAllByText('Update Discovered')).toHaveLength(1);
  expect(screen.queryByText('Instance Update Failed')).not.toBeInTheDocument();
  expect(historyRead).toHaveBeenCalledOnce();
});
