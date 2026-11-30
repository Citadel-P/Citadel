import { screen, waitFor, within } from '@testing-library/react';
import { createStore, Provider } from 'jotai';
import { http, HttpResponse } from 'msw';
import { useLocation } from 'react-router';
import { ActivityComponents } from '@/features/activities';
import { AlertEventComponents } from '@/features/alerters/alert-events';
import { AppContext } from '@/lib/context/app-context';
import { RealtimeContext } from '@/lib/context/realtime-context';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { RegularResourceView } from './regular-resource';
import type { RegularResourceComponents } from './types';

const requests: URLSearchParams[] = [];
const lastRequest = () => Object.fromEntries(requests.at(-1) ?? []);

const respond = (totalCount: number) => {
  const list = ({ request }: { request: Request }) => {
    requests.push(new URL(request.url).searchParams);
    return HttpResponse.json({ pagedResult: { items: [], totalCount, page: 1, pageSize: 50 } });
  };
  server.use(
    http.get('*/api/v1/activities', list),
    http.get('*/api/v1/alertEvents', list),
    http.get('*/api/v1/lookup', () => HttpResponse.json({ results: [] })),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/profile', () => HttpResponse.json({ authorization: { isAdministrator: true } })),
  );
};

const app = {
  currentPlatform: undefined,
  platforms: [],
  applicationInfo: undefined,
  isLoading: false,
  unresolvedAlertCount: 0,
  liveAlertEvents: {},
  receivedAlertEventIds: [],
};

const realtime = { liveConnectionState: 'connected', retryConnection: async () => {} } as const;

function Location() {
  return <output aria-label="Location">{useLocation().search}</output>;
}

const screens = {
  alerts: { config: AlertEventComponents as RegularResourceComponents, type: 'Alert', name: 'alert events' },
  activities: { config: ActivityComponents as RegularResourceComponents, type: 'Activity', name: 'activities' },
};

function renderList(list: keyof typeof screens, search = '') {
  const { config, type } = screens[list];
  return renderCitadel(
    <Provider store={createStore()}>
      <AppContext.Provider value={app}>
        <RealtimeContext.Provider value={realtime}>
          <RegularResourceView Components={config} type={type} showTaskSheet={false} />
        </RealtimeContext.Provider>
        <Location />
      </AppContext.Provider>
    </Provider>,
    { route: `/${list}${search}` },
  );
}

beforeEach(() => {
  requests.length = 0;
  respond(0);
});

describe.each(['alerts', 'activities'] as const)('the %s list', (list) => {
  const { name } = screens[list];

  it('says nothing is recorded only when no filter applies', async () => {
    renderList(list);
    expect(await screen.findByText(`No ${name} yet`)).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Clear filters' })).not.toBeInTheDocument();
  });

  it.each(
    list === 'alerts'
      ? ['resourceType=Stack', 'alertType=StackDriftDetected', 'resourceId=stack-1', 'unresolvedOnly=true']
      : ['resourceType=Stack', 'eventType=StackCreated', 'resourceId=stack-1'],
  )('offers to clear %s, returning to the first page', async (filter) => {
    const { user } = renderList(list, `?${filter}&page=3&pageSize=25&keep=yes`);
    const title = await screen.findByText(`No ${name} match your search or filters`);

    const empty = title.closest<HTMLElement>('[data-slot="empty-state"]')!;
    await user.click(within(empty).getByRole('button', { name: 'Clear filters' }));

    expect(await screen.findByText(`No ${name} yet`)).toBeVisible();
    expect(screen.getByLabelText('Location')).toHaveTextContent('?pageSize=25&keep=yes');
    const [key] = filter.split('=');
    const parameter = key[0].toUpperCase() + key.slice(1);
    await waitFor(() => expect(lastRequest()).toMatchObject({ Page: '1', PageSize: '25' }));
    expect(lastRequest()[parameter] ?? 'false').toBe('false');
  });
});

it('treats the Unresolved only switch as a filter', async () => {
  const { user } = renderList('alerts');
  expect(await screen.findByText('No alert events yet')).toBeVisible();

  await user.click(screen.getByRole('switch', { name: 'Unresolved only' }));

  expect(await screen.findByText('No alert events match your search or filters')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Clear filters' }));
  expect(await screen.findByText('No alert events yet')).toBeVisible();
  expect(screen.getByRole('switch', { name: 'Unresolved only' })).not.toBeChecked();
});

it('returns to the first page when the page size changes', async () => {
  respond(90);
  const { user } = renderList('activities', '?page=4&pageSize=25');
  await waitFor(() => expect(lastRequest()).toMatchObject({ Page: '4', PageSize: '25' }));

  await user.click((await screen.findByText('25')).closest('button')!);
  await user.click(await screen.findByRole('option', { name: '100' }));

  await waitFor(() => expect(lastRequest()).toMatchObject({ Page: '1', PageSize: '100' }));
});
