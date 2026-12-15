import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { Route, Routes } from 'react-router';
import { ResourceFormView } from './resource-form-view';
import { PlatformStatus, type DeploymentView } from '@/api/generated/api.types';
import { DeploymentFormComponents } from '@/features/deployments/form';
import { SwarmServiceFormComponents } from '@/features/swarm-services/form';
import { StackFormComponents } from '@/features/stacks/form';
import { AppContext } from '@/lib/context/app-context';
import { useMutate } from '@/lib/hooks';
import { createStack } from '@/test/factories/resources';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';

vi.mock('@/components/custom/task-sheet', () => ({ default: () => null }));
beforeEach(() => {
  const url = window.location.href;
  return () => window.history.replaceState(null, '', url);
});

const deployment = {
  id: 'r1',
  name: 'Test',
  platformId: 'p1',
  dockerContainerId: 'abcdef123456',
  platformStatus: PlatformStatus.Online,
  capabilities: null,
} as DeploymentView;

it.each([
  {
    path: 'deployments',
    operation: 'deleteDeployments',
    expected: ['info', 'stats'],
    type: 'Deployment',
    form: DeploymentFormComponents.EditForm!,
    tab: 'Container',
    resource: deployment,
  },
  {
    path: 'stacks',
    operation: 'deleteStacks',
    expected: ['data', 'stats'],
    type: 'Stack',
    form: StackFormComponents.EditForm!,
    tab: 'Services',
    resource: createStack({ id: 'r1' }),
  },
  {
    path: 'swarmServices',
    operation: 'deleteSwarmServices',
    expected: ['logs'],
    type: 'SwarmService',
    form: SwarmServiceFormComponents.EditForm!,
    tab: 'Runtime',
    resource: {
      id: 'r1',
      name: 'service',
      platformId: 'p1',
      dockerServiceId: 'svc',
      spec: { schedulingMode: 'Replicated', replicas: 1 },
    },
  },
] as const)(
  'stops $path runtime reads during deletion and resumes after rejection',
  async ({ path, operation, expected, tab, type, form, resource }) => {
    window.history.replaceState(null, '', type === 'SwarmService' ? '?view=logs' : '?view=stats');
    const fake = new FakeRealtimeConnection();
    const requests: Request[] = [];
    const reads = () => requests.map((r) => new URL(r.url).pathname.split('/').pop()).sort();
    let rejectDelete!: () => void;
    server.use(
      http.get('*/api/v1/platforms/p1/swarm/tasks', () => HttpResponse.json({ items: [], capabilities: {} })),
      http.get('*/api/v1/platforms/p1/containers', () => HttpResponse.json({ containers: [] })),
      http.get('*/api/v1/' + path + '/r1', () => HttpResponse.json(resource)),
      http.get('*/api/v1/' + path + '/r1/:read', ({ request }) => {
        requests.push(request);
        if (requests.length > expected.length)
          return HttpResponse.json({ containers: [], stats: [], services: [], lines: [] });
        return new Promise<Response>((resolve) => {
          request.signal.addEventListener('abort', () => resolve(new HttpResponse(null, { status: 404 })));
        });
      }),
      http.delete(
        '*/api/v1/' + path,
        () =>
          new Promise<Response>((resolve) => {
            rejectDelete = () => resolve(new HttpResponse(null, { status: 409 }));
          }),
      ),
    );
    function Actions() {
      const remove = useMutate(operation);
      return <button onClick={() => remove.mutate({ data: ['r1'] })}>{remove.status}</button>;
    }
    const { user, queryClient } = renderCitadel(
      <AppContext.Provider
        value={{
          isLoading: false,
          currentPlatform: undefined,
          platforms: undefined,
          applicationInfo: undefined,
          unresolvedAlertCount: 0,
          liveAlertEvents: {},
          receivedAlertEventIds: [],
        }}>
        <Routes>
          <Route
            path="/:id"
            element={
              <ResourceFormView
                type={type}
                mode="edit"
                Components={{
                  AddForm: {},
                  EditForm: {
                    Header: { Indicator: () => null, ActionButtons: Actions },
                    useData: form.useData,
                    Tabs: form.Tabs.filter((t) => t.label === tab),
                  },
                }}
              />
            }
          />
        </Routes>
      </AppContext.Provider>,
      {
        route: '/r1',
        groups: { connectionFactory: () => fake.asRealtimeConnection(), startConnection: () => fake.start() },
      },
    );
    await waitFor(() => expect(reads()).toEqual(expected));
    if (type === 'Stack') await waitFor(() => expect(fake.listenerCount('ReceiveStackContainerStats')).toBe(1));
    await user.click(screen.getByRole('button', { name: 'idle' }));
    await waitFor(() => expect(requests.every(({ signal }) => signal.aborted)).toBe(true));
    expect(fake.listenerCount('ReceiveStackContainerStats')).toBe(0);
    await act(() => queryClient.invalidateQueries());
    expect(requests).toHaveLength(expected.length);
    await waitFor(() => expect(rejectDelete).toBeDefined());
    rejectDelete();
    await screen.findByText('error');
    await waitFor(() => expect(reads()).toEqual([...expected, ...expected].sort()));
    if (type === 'Stack') await waitFor(() => expect(fake.listenerCount('ReceiveStackContainerStats')).toBe(1));
  },
);
