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

function HostUpdates() {
  const updates = useHostUpdates(platform);
  return <HostUpdatesSection platform={platform} canCheck={false} updates={updates} />;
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
  expect(screen.getByRole('link', { name: 'Host setup guide' })).toHaveAttribute(
    'href',
    'https://docs.citadelplane.com/operations/host-package-updates/',
  );
});
