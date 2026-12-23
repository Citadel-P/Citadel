import { act, renderHook, screen } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import type { PlatformView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { afterEach, expect, it, vi } from 'vitest';
import { HostUpdatesSection, hostUpdateStatus, useHostUpdates } from './host-updates';
import { useExpiryClock } from './use-expiry-clock';

vi.mock('@/features/platforms/hooks/useDockerDaemonGroup', () => ({ useDockerDaemonGroup: vi.fn() }));

afterEach(() => vi.useRealTimers());

it('expires fresh zero and keeps a failed or disconnected zero as last known', () => {
  vi.useFakeTimers();
  const start = Date.UTC(2026, 0, 1);
  vi.setSystemTime(start);
  const timestamp = new Date(start).toISOString();
  const observation = { total: 0, checking: false, unavailable: false, queriedAt: timestamp, refreshedAt: timestamp };
  const { result } = renderHook(() => {
    useExpiryClock([start + 21600000]);
    return hostUpdateStatus(observation);
  });
  expect(result.current).toBe('Up to date');
  expect(hostUpdateStatus(observation, false)).toBe('Last known');
  expect(hostUpdateStatus({ ...observation, unavailable: true })).toBe('Last known');
  expect(hostUpdateStatus()).toBe('Unavailable');
  act(() => vi.advanceTimersByTime(21600000));
  expect(result.current).toBe('Last known');
});

const endpoint = 'http://localhost/api/v1/platforms/:id/security/hostUpdates';
const platform = { id: 'local', status: 'Online', platformDescriptor: { $type: 'Docker' } } as PlatformView;

function HostUpdates({ canCheck = false, target = platform } = {}) {
  const updates = useHostUpdates(target);
  return <HostUpdatesSection platform={target} canCheck={canCheck} updates={updates} />;
}

it('distinguishes a failed package status request from a successful empty result', async () => {
  server.use(http.get(endpoint, () => HttpResponse.json({ detail: 'Host inventory unavailable.' }, { status: 503 })));
  renderCitadel(<HostUpdates />);
  expect(await screen.findByText('Host inventory unavailable.')).toBeVisible();
  expect(screen.queryByText('No package check recorded')).toBeNull();
});

it('links to host setup when Citadel has no package check', async () => {
  server.use(http.get(endpoint, () => HttpResponse.json(null)));
  renderCitadel(<HostUpdates />);
  expect(await screen.findByText('No package check recorded')).toBeVisible();
  expect(screen.getByText(/Install it on the Docker host/)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Check again' })).toBeNull();
  expect(screen.getByRole('link', { name: 'Host setup guide' })).toHaveAttribute(
    'href',
    'https://docs.citadelplane.com/operations/host-package-updates/',
  );
});

const failed = { unavailable: true, checking: false, total: 0, packages: [] };

it('distinguishes ordinary updates from security alerts and filters the displayed packages', async () => {
  const time = new Date().toISOString();
  const packages = Array.from({ length: 8 }, (_, i) => ({
    name: i ? `package-${i}` : 'linux-headers',
    architecture: 'amd64',
    version: '1.2',
    classification: i ? 'Bug fix' : 'New install',
  }));
  server.use(
    http.get(endpoint, () =>
      HttpResponse.json({
        checking: false,
        unavailable: false,
        total: packages.length,
        securityCount: 0,
        queriedAt: time,
        refreshedAt: time,
        packages,
      }),
    ),
  );
  const { user } = renderCitadel(<HostUpdates />);
  expect(await screen.findByText('0 security updates')).toBeVisible();
  expect(screen.getByText('8 updates available')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'How host update alerts work' }));
  expect(screen.getByRole('dialog', { name: 'Host update alerts' })).toHaveTextContent('12 hours');
  await user.keyboard('{Escape}');
  const search = screen.getByRole('searchbox', { name: 'Filter displayed packages' });
  await user.type(search, 'Security');
  expect(await screen.findByText('No matching packages in this list.')).toBeVisible();
  await user.clear(search);
  await user.type(search, 'LINUX');
  expect(await screen.findByText('linux-headers')).toBeVisible();
  expect(screen.queryByText('package-1')).toBeNull();
  expect(screen.getByText('8 updates available')).toBeVisible();
});

it('uses the full security count even when the displayed package list is capped', async () => {
  const time = new Date().toISOString();
  server.use(
    http.get(endpoint, () =>
      HttpResponse.json({
        checking: false,
        unavailable: false,
        total: 120,
        securityCount: 101,
        queriedAt: time,
        refreshedAt: time,
        packages: [{ name: 'openssl', version: '3.0', architecture: 'amd64', classification: 'Security' }],
      }),
    ),
  );
  renderCitadel(<HostUpdates />);
  expect(await screen.findByText('101 security updates')).toBeVisible();
  expect(screen.getByText('Showing 1 of 120 available updates.')).toBeVisible();
});

it('explains a failed first check without claiming PackageKit is missing', async () => {
  server.use(http.get(endpoint, () => HttpResponse.json(failed)));
  renderCitadel(<HostUpdates canCheck />);
  expect(await screen.findByText('PackageKit check failed')).toBeVisible();
  expect(screen.getByText(/installed and running on the Docker host/)).toBeVisible();
  expect(screen.getByRole('link', { name: 'Host setup guide' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'Check again' })).toBeEnabled();
  expect(screen.queryByText('Up to date')).toBeNull();
});

it('does not suggest installation while the host is offline', async () => {
  server.use(http.get(endpoint, () => HttpResponse.json(null)));
  renderCitadel(<HostUpdates canCheck target={{ ...platform, status: 'Offline' } as PlatformView} />);
  expect(await screen.findByText('Host unreachable')).toBeVisible();
  expect(screen.queryByText(/PackageKit/)).toBeNull();
  expect(screen.getByRole('button', { name: 'Check again' })).toBeDisabled();
});

it('prevents duplicate checks while PackageKit is busy', async () => {
  server.use(http.get(endpoint, () => HttpResponse.json({ ...failed, checking: true })));
  renderCitadel(<HostUpdates canCheck />);
  expect(await screen.findByRole('button', { name: 'Checking…' })).toBeDisabled();
  expect(screen.queryByText('PackageKit check failed')).toBeNull();
});

it('retains the last package list and highlights security updates after a failed refresh', async () => {
  const time = new Date().toISOString();
  server.use(
    http.get(endpoint, () =>
      HttpResponse.json({
        ...failed,
        total: 2,
        queriedAt: time,
        refreshedAt: time,
        packages: [{ name: 'openssl', version: '3.0', architecture: 'amd64', classification: 'Security' }],
      }),
    ),
  );
  renderCitadel(<HostUpdates />);
  expect(await screen.findByText('Last known')).toBeVisible();
  expect(screen.getByText('Security count unavailable')).toBeVisible();
  expect(screen.getByText('Last successful check')).toBeVisible();
  expect(screen.getByText('openssl')).toBeVisible();
  expect(screen.getByText('Security')).toBeVisible();
  expect(screen.getByText('Showing 1 of 2 available updates.')).toBeVisible();
  expect(screen.getByRole('link', { name: 'Host setup guide' })).toBeVisible();
});

it('shows the reason when a manual check is rejected', async () => {
  server.use(
    http.get(endpoint, () => HttpResponse.json(null)),
    http.post(endpoint + '/check', () =>
      HttpResponse.json({ detail: 'Citadel has no active PackageKit connection.' }, { status: 409 }),
    ),
  );
  const { user } = renderCitadel(<HostUpdates canCheck />);
  await user.click(await screen.findByRole('button', { name: 'Check again' }));
  expect(await screen.findByText('Citadel has no active PackageKit connection.')).toBeVisible();
});

it('links a Swarm worker to per-node setup independently of the manager daemon', async () => {
  const nodes = ['ManagerConnector', 'Satellite'].map((dataSource) => ({
    dockerNodeId: dataSource,
    hostname: dataSource,
    dataSource,
    dockerReachable: true,
    compatible: true,
    projectionStale: false,
  }));
  server.use(
    http.get('http://localhost/api/v1/platforms/:id/node-agent-coverage', () => HttpResponse.json({ nodes })),
    http.get(endpoint, () => HttpResponse.json(null)),
  );
  const target = {
    ...platform,
    platformDescriptor: { $type: 'DockerSwarm', security: { securityOptions: ['name=rootless'] } },
  } as PlatformView;
  const { user } = renderCitadel(<HostUpdates target={target} />);
  await user.click(await screen.findByRole('button', { name: /ManagerConnector/ }));
  expect(await screen.findByRole('link', { name: 'Host setup guide' })).toHaveAttribute(
    'href',
    'https://docs.citadelplane.com/operations/host-package-updates-rootless/',
  );
  await user.click(screen.getByRole('button', { name: /Satellite/ }));
  expect(await screen.findByRole('link', { name: 'Host setup guide' })).toHaveAttribute(
    'href',
    'https://docs.citadelplane.com/resources/platforms/security/#host-updates',
  );
});

it.each([
  [true, false, 'Node inventory is out of date.'],
  [true, true, 'Node inventory is out of date.'],
  [false, true, 'The node Agent is incompatible.'],
] as const)('explains reachable worker coverage (compatible=%s, saved=%s)', async (compatible, saved, message) => {
  const queriedAt = new Date().toISOString();
  const hostUpdates = saved
    ? { queriedAt, refreshedAt: queriedAt, total: 0, checking: false, unavailable: false, packages: [] }
    : null;
  const node = { dockerNodeId: 'worker', dockerReachable: true, projectionStale: compatible, compatible, hostUpdates };
  server.use(
    http.get('http://localhost/api/v1/platforms/:id/node-agent-coverage', () => HttpResponse.json({ nodes: [node] })),
    http.get(endpoint, () => HttpResponse.json(hostUpdates)),
  );
  const target = { ...platform, platformDescriptor: { $type: 'DockerSwarm' } } as PlatformView;
  const { user } = renderCitadel(<HostUpdates target={target} />);
  expect(await screen.findByText('Update status incomplete · 0/1 nodes checked')).toBeVisible();
  await user.click(screen.getByRole('button', { name: /worker/ }));
  expect(await screen.findByText(message)).toBeVisible();
  expect(screen.queryByText(/unreachable|Reconnect the host|Up to date/i)).toBeNull();
  if (saved) expect(screen.getByText('Last successful check')).toBeVisible();
});
