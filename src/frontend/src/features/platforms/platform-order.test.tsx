import { act, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { PlatformStatus, type PlatformStatView } from '@/api/generated/api.types';
import { PreferencesUserContext } from '@/lib/appearance/appearance-context';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { RegularResourceView } from '@/pages/regular-resource';
import { createPlatform } from '@/test/factories/resources';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { PlatformComponents } from './index';

function sample(cpuUsage: number | null, memoryUsage: number, created = 1): PlatformStatView {
  return {
    created,
    cpuUsage,
    memoryUsage,
    diskTotalBytes: null,
    diskUsage: null,
    diskUsedBytes: null,
    rxBytes: null,
    txBytes: null,
  };
}

const platforms = [
  createPlatform({ id: 'c', name: 'Charlie', stats: [sample(0, 80)] }),
  createPlatform({ id: 'a', name: 'Alpha', stats: [sample(10, 30)] }),
  createPlatform({ id: 'b', name: 'Bravo', stats: [sample(20, 10)] }),
];
const view = (user: string) => (
  <PreferencesUserContext.Provider value={user}>
    <RegularResourceView Components={PlatformComponents} type="Platform" showTaskSheet={false} />
  </PreferencesUserContext.Provider>
);

function renderList(items = platforms) {
  const fake = new FakeRealtimeConnection();
  const read = vi.fn(() => HttpResponse.json({ platforms: items, capabilities: { canWrite: false } }));
  server.use(
    http.get('*/api/v1/platforms', read),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })),
  );
  const rendered = renderCitadel(view('one'), {
    route: '/platforms',
    groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
  });
  return { ...rendered, fake, read };
}

const names = () => Array.from(document.querySelectorAll('a[href^="/platforms/edit/"]'), (link) => link.textContent);
const card = (name: string) => within(screen.getByRole('link', { name }).closest('section')!);

beforeEach(() => localStorage.clear());

it('disables ordering for a single platform and keeps Unpin available after a live deletion', async () => {
  const { user, fake, read } = renderList([platforms[0]]);
  await screen.findByText('Charlie');
  const sort = () => screen.getByRole('button', { name: 'Sort by Name' });
  expect(sort()).toBeDisabled();
  await user.click(card('Charlie').getByRole('button', { name: 'Open menu' }));
  expect(screen.getByRole('menuitem', { name: 'Pin to top' })).toHaveAttribute('aria-disabled', 'true');
  expect(screen.getByRole('menuitem', { name: 'Inspect' })).not.toHaveAttribute('aria-disabled', 'true');
  await user.keyboard('{Escape}');

  act(() => fake.emit('PlatformUpdated', platforms[1]));
  expect(sort()).toBeEnabled();
  await user.click(card('Charlie').getByRole('button', { name: 'Open menu' }));
  await user.click(screen.getByRole('menuitem', { name: 'Pin to top' }));
  await user.click(sort());
  expect(screen.getByRole('menuitemradio', { name: /CPU/ })).toBeVisible();
  act(() => fake.emit('PlatformsDeleted', platforms[1].id));
  expect(screen.queryByRole('menu')).not.toBeInTheDocument();
  expect(sort()).toBeDisabled();
  expect(card('Charlie').getByRole('img', { name: 'Pinned' })).toBeVisible();
  await user.click(card('Charlie').getByRole('button', { name: 'Open menu' }));
  await user.click(screen.getByRole('menuitem', { name: 'Unpin' }));
  expect(screen.queryByLabelText('Pinned')).not.toBeInTheDocument();
  expect(read).toHaveBeenCalledOnce();
});

it('allows pinning the only tag match when the account has other platforms', async () => {
  server.use(
    http.get('*/api/v1/tags/_filter', () => HttpResponse.json({ prod: 'prod' })),
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/platforms', () => HttpResponse.json({ platforms: [platforms[0]] })),
  );
  const fake = new FakeRealtimeConnection();
  const { user } = renderCitadel(
    <PlatformInventoryContext.Provider value={{ platforms, platformsLive: true, isLoading: false }}>
      {view('one')}
    </PlatformInventoryContext.Provider>,
    {
      route: '/platforms?tags=prod',
      groups: { connectionFactory: () => fake, startConnection: (connection) => connection.start() },
    },
  );
  await screen.findByText('Charlie');
  expect(names()).toEqual(['Charlie']);
  expect(screen.getByRole('button', { name: 'Sort by Name' })).toBeEnabled();
  await user.click(card('Charlie').getByRole('button', { name: 'Open menu' }));
  await user.click(screen.getByRole('menuitem', { name: 'Pin to top' }));
  expect(card('Charlie').getByRole('img', { name: 'Pinned' })).toBeVisible();
});

it('keeps pins ahead of live usage and remembers the sort and pins separately for each account', async () => {
  const { user, rerender, fake, read } = renderList();
  await screen.findByText('Alpha');
  expect(names()).toEqual(['Alpha', 'Bravo', 'Charlie']);
  const filters = within(screen.getByRole('region', { name: 'Platforms filters' }));
  expect(filters.getByRole('button', { name: 'Tag filter' })).toBeVisible();
  await user.click(filters.getByRole('button', { name: 'Sort by Name' }));
  await user.click(screen.getByRole('menuitemradio', { name: /CPU/ }));
  expect(names()).toEqual(['Bravo', 'Alpha', 'Charlie']);

  await user.click(card('Charlie').getByRole('button', { name: 'Open menu' }));
  await user.click(screen.getByRole('menuitem', { name: 'Pin to top' }));
  expect(card('Charlie').getByRole('img', { name: 'Pinned' })).toBeVisible();
  expect(names()).toEqual(['Charlie', 'Bravo', 'Alpha']);
  act(() => fake.emit('PlatformStatsUpdated', { ...platforms[1], platformId: 'a', stat: sample(90, 30, 2) }));
  expect(names()).toEqual(['Charlie', 'Alpha', 'Bravo']);
  rerender(view('two'));
  expect(names()).toEqual(['Alpha', 'Bravo', 'Charlie']);
  expect(screen.queryByLabelText('Pinned')).not.toBeInTheDocument();
  rerender(view('one'));
  expect(names()).toEqual(['Charlie', 'Alpha', 'Bravo']);
  expect(filters.getByRole('button', { name: 'Sort by CPU' })).toBeVisible();

  const search = screen.getByPlaceholderText('Search platforms…');
  await user.type(search, 'Bravo');
  await waitFor(() => expect(names()).toEqual(['Bravo']));
  expect(filters.getByRole('button', { name: 'Sort by CPU' })).toBeEnabled();
  await user.click(card('Bravo').getByRole('button', { name: 'Open menu' }));
  expect(screen.getByRole('menuitem', { name: 'Pin to top' })).not.toHaveAttribute('aria-disabled', 'true');
  await user.keyboard('{Escape}');
  await user.clear(search);
  await waitFor(() => expect(names()).toEqual(['Charlie', 'Alpha', 'Bravo']));
  await user.click(card('Charlie').getByRole('button', { name: 'Open menu' }));
  await user.click(screen.getByRole('menuitem', { name: 'Unpin' }));
  expect(names()).toEqual(['Alpha', 'Bravo', 'Charlie']);
  expect(read).toHaveBeenCalledOnce();
});

it('sorts missing and offline readings after zero and breaks ties by name', async () => {
  const { user } = renderList([
    ...platforms,
    createPlatform({ id: 'd', name: 'Down', status: PlatformStatus.Offline, stats: [sample(99, 99)] }),
    createPlatform({ id: 'e', name: 'Absent', stats: [sample(null, 30)] }),
  ]);
  await screen.findByText('Alpha');
  await user.click(screen.getByRole('button', { name: 'Sort by Name' }));
  await user.click(screen.getByRole('menuitemradio', { name: /CPU/ }));
  expect(names()).toEqual(['Bravo', 'Alpha', 'Charlie', 'Absent', 'Down']);
  expect(card('Absent').getByRole('progressbar', { name: 'CPU usage' })).not.toHaveAttribute('aria-valuenow');
  await user.click(screen.getByRole('button', { name: 'Sort by CPU' }));
  await user.click(screen.getByRole('menuitemradio', { name: /RAM/ }));
  expect(names()).toEqual(['Charlie', 'Absent', 'Alpha', 'Bravo', 'Down']);
  await user.click(screen.getByRole('button', { name: 'Sort by RAM' }));
  await user.click(screen.getByRole('menuitemradio', { name: /Name/ }));
  expect(names()).toEqual(['Absent', 'Alpha', 'Bravo', 'Charlie', 'Down']);
});
