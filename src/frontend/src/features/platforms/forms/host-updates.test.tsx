import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { hostUpdateStatus } from './host-updates';
import { useExpiryClock } from './use-expiry-clock';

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
