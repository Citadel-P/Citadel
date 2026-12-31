import { act, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { ActivityResourceType } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { server } from '@/test/server';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { OperationsProvider } from '@/layout/operations/provider';
import { OperationsPanel } from '@/layout/operations/panel';
import { clearOperations } from '@/lib/operations';
import { HistoryTabs } from './index';

vi.mock('@/lib/monaco', () => ({ MonacoEditor: () => null, MonacoDiff: () => null }));
const target = '019ffb55-f35e-7178-91f2-281696860dc8';
const item = {
  id: 'stack-' + target + '-9',
  kind: 'Stack',
  resourceType: 'Stack',
  resourceId: target,
  name: 'counter',
  resourceName: 'counter',
  actorType: 'User',
  actorName: 'Morgan',
  platformName: 'local',
  startedAt: '2026-12-30T12:01:00Z',
  finishedAt: '2026-12-30T12:01:12Z',
  status: 'Failed',
};
const requests: URLSearchParams[] = [];
const activities: URLSearchParams[] = [];
const scope = { resourceType: ActivityResourceType.Stack, resourceId: target };
const token = 'header.' + btoa(JSON.stringify({ sub: 'demo' })) + '.signature';
let fake: FakeRealtimeConnection;
function show(route: string, scoped = false, resourceType = scope.resourceType) {
  return renderCitadel(
    <PlatformInventoryContext.Provider value={{ isLoading: false, platforms: [], platformsLive: false }}>
      <OperationsProvider>
        <OperationsPanel />
        <HistoryTabs scope={scoped ? { ...scope, resourceType } : undefined} />
      </OperationsProvider>
    </PlatformInventoryContext.Provider>,
    {
      auth: { accessToken: token },
      route,
      groups: {
        connectionFactory: () => (fake = new FakeRealtimeConnection()),
        startConnection: (connection) => connection.start(),
      },
    },
  );
}
beforeEach(() => {
  requests.length = 0;
  activities.length = 0;
  server.use(
    http.get('*/api/v1/activities', ({ request }) => {
      activities.push(new URL(request.url).searchParams);
      return HttpResponse.json({ pagedResult: { items: [], totalCount: 0, page: 1, pageSize: 25 } });
    }),
    http.get('*/api/v1/operations', ({ request }) => {
      requests.push(new URL(request.url).searchParams);
      return HttpResponse.json({ items: [item], totalCount: 1 });
    }),
    http.get('*/api/v1/operations/:id', () => HttpResponse.json({ ...item, targetId: target, platformId: target })),
    http.get('*/api/v1/operations/:id/logs', () =>
      HttpResponse.json({
        id: item.id,
        hasMore: false,
        expired: false,
        entries: [
          {
            message: 'Test diagnostic',
            createdAt: item.finishedAt,
            sequence: 1,
            severity: 'error',
            stage: 'apply',
            kind: 'terminal',
            truncated: false,
          },
        ],
      }),
    ),
    http.get('*/api/v1/profile', () => HttpResponse.json({ authorization: { isAdministrator: true } })),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/lookup*', () => HttpResponse.json([])),
  );
});
afterEach(() => {
  localStorage.removeItem('workload-history-view');
  clearOperations();
});

it('keeps an explicitly minimized History card across reload only until hidden', async () => {
  const route = '/stacks/edit/' + target + '#history';
  const first = show(route, true);
  await first.user.click(await screen.findByRole('button', { name: 'Deploy Stack' }));
  await first.user.click(await screen.findByRole('button', { name: 'Minimize operation' }));
  first.unmount();
  const second = show(route, true);
  expect(await screen.findByRole('button', { name: 'Restore Deploy Stack · counter' })).toBeVisible();
  await second.user.click(screen.getByRole('button', { name: 'Hide minimized operation' }));
  expect(screen.getByRole('button', { name: 'Operations, 0 active, 0 failed' })).toBeVisible();
  second.unmount();
  show(route, true);
  expect(screen.queryByLabelText('Minimized operations')).toBeNull();
});

it('scopes both views and keeps a reopened attempt out of the quick panel', async () => {
  const { user } = show('/stacks/edit/' + target + '#history', true);
  expect(await screen.findByText('Morgan')).toBeVisible();
  expect(screen.queryByRole('columnheader', { name: 'Target' })).toBeNull();
  await user.click(await screen.findByRole('button', { name: 'Deploy Stack' }));
  expect(requests[0].get('resourceId')).toBe(target);
  expect(requests[0].get('resourceType')).toBe('Stack');
  expect(activities).toHaveLength(0);
  await screen.findByText('Test diagnostic');
  const detail = within(screen.getByRole('dialog', { name: 'counter' }));
  expect(detail.getByText('Morgan')).toBeVisible();
  expect(detail.getByRole('link', { name: 'Open resource' })).toHaveAttribute('href', '/stacks/edit/' + target);
  expect(requests.some((query) => query.has('id'))).toBe(false);
  await user.keyboard('{Escape}');
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(screen.queryByRole('region', { name: 'Operations' })).toBeNull();
  expect(screen.getByRole('button', { name: 'Operations, 0 active, 0 failed' })).toBeVisible();
  await user.click(screen.getByRole('tab', { name: 'Activities' }));
  await waitFor(() => expect(activities[0]?.get('ResourceId')).toBe(target));
  expect(screen.getByRole('link', { name: 'View global history' }).getAttribute('href')).toContain(
    'resourceId=' + target,
  );
  expect(localStorage.getItem('workload-history-view')).toBe('"activities"');
});

it('links the target separately from the operation and shows the initiating actor', async () => {
  const deployment = {
    ...item,
    id: 'deployment-' + target + '-1',
    kind: 'Deployment',
    resourceType: 'Deployment',
    name: 'web',
    resourceName: 'web',
    actorType: 'System',
    actorName: 'System',
  };
  server.use(http.get('*/api/v1/operations', () => HttpResponse.json({ items: [item, deployment], totalCount: 2 })));
  show('/activities?view=operations');
  const stack = await screen.findByRole('link', { name: 'counter' });
  expect(stack).toHaveAttribute('href', '/stacks/edit/' + target);
  expect(stack.closest('td')?.querySelector('svg')).toBeInTheDocument();
  const web = screen.getByRole('link', { name: 'web' });
  expect(web).toHaveAttribute('href', '/deployments/edit/' + target);
  expect(web.closest('td')?.querySelector('svg')).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Deploy Stack' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'Apply Deployment' })).toBeVisible();
  expect(screen.getByRole('columnheader', { name: 'Target' })).toBeVisible();
  expect(screen.getByRole('columnheader', { name: 'User' })).toBeVisible();
  expect(screen.getByText('Morgan')).toBeVisible();
  expect(screen.getByText('System')).toBeVisible();
  expect(screen.queryByRole('columnheader', { name: 'Platform' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Copy operation link' })).toBeNull();
});

it('opens a Swarm action in the shared sheet without implying a rollout log or duration', async () => {
  const action = {
    ...item,
    id: target,
    activityId: target,
    kind: 'SwarmService',
    resourceType: 'SwarmService',
    finishedAt: null,
    status: 'Succeeded',
  };
  server.use(http.get('*/api/v1/operations', () => HttpResponse.json({ items: [action], totalCount: 1 })));
  const { user } = show('/activities?view=operations');
  await user.click(await screen.findByRole('button', { name: 'Swarm action' }));
  const detail = within(await screen.findByRole('dialog', { name: 'counter' }));
  expect(detail.getByText('Morgan')).toBeVisible();
  expect(detail.getByText(/without a rollout log/)).toBeVisible();
  expect(detail.getByRole('button', { name: 'View activity' })).toBeVisible();
  expect(detail.getByText('—')).toBeVisible();
});

it('keeps the image name distinct from the platform link and handles missing actors', async () => {
  const pull = {
    ...item,
    kind: 'Pull',
    resourceType: 'Platform',
    name: 'demo:latest',
    resourceName: 'local',
    actorType: null,
    actorName: null,
  };
  server.use(http.get('*/api/v1/operations', () => HttpResponse.json({ items: [pull], totalCount: 1 })));
  show('/activities?view=operations');
  expect(await screen.findByRole('link', { name: 'local' })).toHaveAttribute('href', '/platforms/edit/' + target);
  expect(screen.getByRole('button', { name: /Pull image/ })).toHaveTextContent('demo:latest');
  expect(screen.getByRole('cell', { name: '—' })).toBeVisible();
});

it('respects existing activity anchors and keeps the inactive list unmounted', async () => {
  show('/stacks/edit/' + target + '#activities', true);
  await waitFor(() => expect(activities[0]?.get('ResourceType')).toBe('Stack'));
  expect(requests).toHaveLength(0);
});

it('recovers the current filtered page after a realtime change', async () => {
  const { user } = show('/activities?view=operations&resourceType=Stack&page=2');
  await screen.findByRole('button', { name: /Deploy Stack/ });
  expect(requests[0].get('page')).toBe('2');
  expect(requests[0].get('resourceType')).toBe('Stack');
  const count = requests.length;
  act(() => fake.emit('OperationHistoryChanged', null));
  await waitFor(() => expect(requests.length).toBeGreaterThan(count));
  expect(requests.at(-1)?.get('resourceType')).toBe('Stack');
  expect(requests.at(-1)?.get('page')).toBe('2');
  await user.click(screen.getByRole('button', { name: 'Reset' }));
  await waitFor(() => expect(requests.at(-1)?.get('page')).toBe('1'));
  expect(requests.at(-1)?.has('resourceType')).toBe(false);
});
it('resolves a copied link through an authorized list read and opens its exact log', async () => {
  show('/activities?view=operations&operation=' + item.id);
  await screen.findByText('Test diagnostic');
  expect(requests[0].get('id')).toBe(item.id);
});

it('ignores removed filters and resets paging when a resource type is selected', async () => {
  const { user } = show(
    '/activities?view=operations&kind=Rollback&status=Failed&range=Custom&since=2026-12-01&until=2026-12-31&page=3',
  );
  await screen.findByRole('button', { name: /Deploy Stack/ });
  for (const key of ['kind', 'status', 'since', 'until']) expect(requests[0].has(key)).toBe(false);
  expect(screen.queryByRole('button', { name: 'Reset' })).toBeNull();
  const resource = screen.getByRole('combobox', { name: 'Resource type' });
  await user.click(resource);
  const stack = await screen.findByRole('option', { name: 'Stack' });
  for (const option of screen.getAllByRole('option')) expect(option.querySelector('div svg')).toBeInTheDocument();
  await user.click(stack);
  await waitFor(() => expect(requests.at(-1)?.get('resourceType')).toBe('Stack'));
  expect(requests.at(-1)?.get('page')).toBe('1');
  expect(resource).toHaveTextContent('Stack');
  expect(resource.querySelector('[data-slot=select-value] svg')).toBeInTheDocument();
});

it.each([
  ['scripts', ActivityResourceType.Script],
  ['stacks', ActivityResourceType.Stack],
] as const)('omits empty operation filters for %s history', async (path, type) => {
  show('/' + path + '/edit/' + target + '#history', true, type);
  await waitFor(() => expect(requests[0]?.get('resourceType')).toBe(type));
  const bar = within(screen.getByRole('group', { name: 'History toolbar' }));
  expect(bar.queryByRole('button', { name: /Filters/ })).toBeNull();
  expect(bar.queryByRole('combobox')).toBeNull();
  expect(bar.getByRole('link', { name: 'View global history' })).toBeVisible();
});

it('places only the selected view’s controls beside the History tabs', async () => {
  const { user } = show('/activities?view=operations');
  const bar = within(screen.getByRole('group', { name: 'History toolbar' }));
  expect(await bar.findByRole('combobox', { name: 'Resource type' })).toBeVisible();
  expect(bar.queryByRole('combobox', { name: 'Operation type' })).toBeNull();
  expect(bar.queryByRole('combobox', { name: 'Time range' })).toBeNull();
  expect(bar.queryByRole('combobox', { name: 'Status' })).toBeNull();
  await user.click(bar.getByRole('tab', { name: 'Activities' }));
  expect(await bar.findByRole('combobox', { name: 'Event type' })).toBeVisible();
  expect(bar.queryByRole('combobox', { name: 'Operation type' })).toBeNull();
  await user.click(bar.getByRole('tab', { name: 'Operations' }));
  expect(await bar.findByRole('combobox', { name: 'Resource type' })).toBeVisible();
  expect(bar.queryByRole('combobox', { name: 'Operation type' })).toBeNull();
  expect(bar.queryByRole('combobox', { name: 'Event type' })).toBeNull();
});
