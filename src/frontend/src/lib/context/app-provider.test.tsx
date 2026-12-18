import { act, screen, waitFor } from '@testing-library/react';
import { useMutation } from '@tanstack/react-query';
import { renderCitadel } from '@/test/render-citadel';
import type { ReactNode } from 'react';
import { Outlet, Route, Routes } from 'react-router';
import { beforeEach, vi } from 'vitest';
import { useAlertFeed, useApplicationInfo, usePlatformContext, usePlatformInventory } from './app-context';
import { AppProvider } from './app-provider';

const mocks = vi.hoisted(() => ({
  useRead: vi.fn(),
  usePlatformsGroup: vi.fn(),
  useAlertEventsGroup: vi.fn(),
}));

vi.mock('../hooks', () => ({ useRead: mocks.useRead }));
vi.mock('@/features/platforms/hooks/usePlatformsGroup', () => ({
  usePlatformsGroup: mocks.usePlatformsGroup,
}));
vi.mock('@/features/alerters/alert-events/hooks/useAlertEventsGroup', () => ({
  useAlertEventsGroup: mocks.useAlertEventsGroup,
}));
vi.mock('./realtime-provider', () => ({ RealtimeProvider: ({ children }: { children: ReactNode }) => children }));

describe('AppProvider', () => {
  beforeEach(() => {
    mocks.useRead.mockReset();
    mocks.useRead.mockReturnValue({ data: undefined, isLoading: false });
    mocks.usePlatformsGroup.mockReturnValue({ platformsMessage: undefined, isLoading: false });
    mocks.useAlertEventsGroup.mockReturnValue({});
  });

  it('loads the selected platform from its edit route', () => {
    renderCitadel(
      <Routes>
        <Route
          path="/"
          element={
            <AppProvider>
              <Outlet />
            </AppProvider>
          }>
          <Route path=":type/edit/:id" element={<CurrentPlatform />} />
        </Route>
      </Routes>,
      { route: '/platforms/edit/swarm-1' },
    );

    expect(mocks.useRead).toHaveBeenCalledWith('getPlatfom', { id: 'swarm-1' }, { subscribed: true });
  });

  it('keeps telemetry out of platform controls, alerts and application info', () => {
    const controls = vi.fn();
    const shell = vi.fn();
    function Controls() {
      const { currentPlatform } = usePlatformContext();
      controls(currentPlatform?.capabilities?.canWrite);
      return null;
    }
    function Shell() {
      shell(useApplicationInfo(), useAlertFeed().unresolvedAlertCount);
      return null;
    }
    function Stats() {
      const { platforms } = usePlatformInventory();
      return <output>{platforms?.[0].stats?.[0].cpuUsage}</output>;
    }
    const children = (
      <>
        <Controls />
        <Shell />
        <Stats />
      </>
    );
    const platform = { id: 'p1', capabilities: { canWrite: true } };
    function frame(cpuUsage: number, capabilities = platform.capabilities) {
      mocks.usePlatformsGroup.mockReturnValue({
        platformsMessage: [{ ...platform, capabilities, stats: [{ cpuUsage }] }],
        isLoading: false,
      });
      return (
        <Routes>
          <Route path="/platforms/:platformId" element={<AppProvider>{children}</AppProvider>} />
        </Routes>
      );
    }

    const { rerender } = renderCitadel(frame(10), { route: '/platforms/p1' });
    expect(controls).toHaveBeenLastCalledWith(true);
    rerender(frame(30));
    expect(screen.getByText('30')).toBeVisible();
    expect(controls).toHaveBeenCalledOnce();
    rerender(frame(40, { canWrite: false }));
    expect(controls).toHaveBeenLastCalledWith(false);
    expect(shell).toHaveBeenCalledOnce();
  });

  it('pauses the shell read only for the selected platform and resumes on rejection', async () => {
    let finish!: (ok: boolean) => void;
    function Actions() {
      const remove = useMutation({
        mutationKey: ['deletePlatforms'],
        mutationFn: (_args: { data: { ids: string[] } }) =>
          new Promise<void>((resolve, reject) => {
            finish = (ok) => (ok ? resolve() : reject(new Error('Busy')));
          }),
      });
      return (
        <>
          <button onClick={() => remove.mutate({ data: { ids: ['swarm-2'] } })}>Other</button>
          <button aria-label="Selected" onClick={() => remove.mutate({ data: { ids: ['swarm-1'] } })}>
            {remove.status}
          </button>
        </>
      );
    }
    const { user } = renderCitadel(
      <Routes>
        <Route
          path="/platforms/:platformId/:type"
          element={
            <AppProvider>
              <Actions />
            </AppProvider>
          }
        />
      </Routes>,
      { route: '/platforms/swarm-1/services' },
    );
    const subscribed = () => mocks.useRead.mock.calls.filter(([key]) => key === 'getPlatfom').at(-1)?.[2].subscribed;
    await user.click(screen.getByRole('button', { name: 'Other' }));
    await screen.findByText('pending');
    expect(subscribed()).toBe(true);
    await act(async () => finish(true));
    await screen.findByText('success');
    expect(subscribed()).toBe(true);
    await user.click(screen.getByRole('button', { name: 'Selected' }));
    await waitFor(() => expect(subscribed()).toBe(false));
    await act(async () => finish(false));
    await waitFor(() => expect(subscribed()).toBe(true));
    await user.click(screen.getByRole('button', { name: 'Selected' }));
    await waitFor(() => expect(subscribed()).toBe(false));
    await act(async () => finish(true));
    await screen.findByText('success');
    expect(subscribed()).toBe(false);
  });
});

const CurrentPlatform = () => {
  const { currentPlatform } = usePlatformContext();
  return <div>{currentPlatform?.name}</div>;
};
