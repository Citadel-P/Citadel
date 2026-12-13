import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { ResourceBindingScope } from '@/api/generated/api.types';
import { useDeploymentGroup } from '@/features/deployments/form/hooks/useDeploymentGroup';
import { useStackGroup } from '@/features/stacks/form/hooks/useStackGroup';
import { useSwarmServiceGroup } from '@/features/swarm-services/hooks/useSwarmServiceGroup';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { ResourceBindingsTab } from './resource-bindings-tab';

const resource = { id: 'r1', rowVersion: 1, spec: { image: { $type: 'External' } } };
const workloads = [
  {
    scope: ResourceBindingScope.Stack,
    path: 'stacks',
    event: 'StackInfoUpdated',
    useDetail: () => useStackGroup('r1').stack,
  },
  {
    scope: ResourceBindingScope.Deployment,
    path: 'deployments',
    event: 'DeploymentInfoUpdated',
    useDetail: () => useDeploymentGroup('r1').deployment,
  },
  {
    scope: ResourceBindingScope.SwarmService,
    path: 'swarmServices',
    event: 'SwarmServiceInfoUpdated',
    useDetail: () => useSwarmServiceGroup('r1').service,
  },
] as const;

async function renderBindings({ scope, path, event, useDetail }: (typeof workloads)[number]) {
  const fake = new FakeRealtimeConnection();
  const other = { id: 'other', scope, resourceId: 'r1', name: 'OTHER', kind: 'Variable', value: 'original' };
  let entries = [other];
  const saved: unknown[] = [];
  const url = '*/api/v1/resourceBindings/' + scope + '/r1';
  server.use(
    http.get('*/api/v1/' + path + '/r1', () => HttpResponse.json(resource)),
    http.get('*/api/v1/resourceBindings/secrets', () => HttpResponse.json({ secrets: [], capabilities: {} })),
    http.get(url, () => HttpResponse.json({ entries, effectiveEntries: entries })),
    http.post(url, async ({ request }) => {
      const input = await request.json();
      saved.push(input);
      const entry = { ...other, id: 'new', ...(input as object) };
      entries = [...entries, entry];
      return HttpResponse.json(entry);
    }),
  );
  function Editor() {
    const detail = useDetail();
    return detail ? <ResourceBindingsTab scope={scope} resourceId="r1" /> : null;
  }
  const { user } = renderCitadel(<Editor />, {
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: () => fake.start(),
    },
  });
  await screen.findByText('original');
  await waitFor(() => expect(fake.invoke).toHaveBeenCalled());
  function refresh(deleted = false) {
    entries = deleted ? [] : [{ ...other, value: 'remote' }];
    act(() => fake.emit(event, resource, 'update', 'bindings'));
  }
  return { user, saved, refresh };
}

it.each(workloads)('keeps a $scope draft when another binding changes', async (workload) => {
  const { user, saved, refresh } = await renderBindings(workload);
  await user.click(screen.getByRole('button', { name: 'Add Binding' }));
  await user.click(screen.getByText('Add variable'));
  await user.type(screen.getByPlaceholderText('DATABASE_URL'), 'DRAFT_KEY');
  await user.type(screen.getByPlaceholderText('Value'), 'draft');

  refresh();
  await screen.findByText('remote');
  expect(screen.getByPlaceholderText('DATABASE_URL')).toHaveValue('DRAFT_KEY');
  expect(screen.getByPlaceholderText('Value')).toHaveValue('draft');
  await user.click(screen.getByRole('button', { name: 'Save' }));
  await screen.findByText('DRAFT_KEY');
  expect(saved).toEqual([expect.objectContaining({ name: 'DRAFT_KEY', value: 'draft', kind: 'Variable' })]);
  expect(screen.getByText('remote')).toBeVisible();
});

it.each(['changed', 'deleted'])('blocks saving a draft when its binding was %s remotely', async (change) => {
  const { user, refresh } = await renderBindings(workloads[0]);
  await user.click(screen.getByRole('button', { name: 'Open menu' }));
  await user.click(screen.getByText('Edit'));
  await user.clear(screen.getByPlaceholderText('Value'));
  await user.type(screen.getByPlaceholderText('Value'), 'draft');

  refresh(change === 'deleted');
  expect(await screen.findByRole('alert')).toHaveTextContent(change);
  expect(screen.getByPlaceholderText('Value')).toHaveValue('draft');
  expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
});

it.each([
  { scope: ResourceBindingScope.Deployment, resourceId: 'r1' },
  { scope: ResourceBindingScope.Stack, resourceId: 'r2' },
] as const)('closes the dialog when switching to $scope $resourceId with identical bindings', async (props) => {
  server.use(
    http.get('*/api/v1/resourceBindings/secrets', () => HttpResponse.json({ secrets: [], capabilities: {} })),
    http.get('*/api/v1/resourceBindings/:scope/:id', () => HttpResponse.json({ entries: [], effectiveEntries: [] })),
  );
  const { user, rerender } = renderCitadel(<ResourceBindingsTab scope={ResourceBindingScope.Stack} resourceId="r1" />);
  await user.click(screen.getByRole('button', { name: 'Add Binding' }));
  await user.click(screen.getByText('Add variable'));
  await user.type(screen.getByPlaceholderText('Value'), 'draft');
  rerender(<ResourceBindingsTab {...props} />);
  expect(screen.queryByRole('dialog')).toBeNull();
});
