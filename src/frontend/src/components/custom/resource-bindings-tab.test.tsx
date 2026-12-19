import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { ResourceBindingScope } from '@/api/generated/api.types';
import { useDeploymentGroup } from '@/features/deployments/form/hooks/useDeploymentGroup';
import { useStackGroup } from '@/features/stacks/form/hooks/useStackGroup';
import { useSwarmServiceGroup } from '@/features/swarm-services/hooks/useSwarmServiceGroup';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { EditExternalSecretDialog, ResourceBindingsTab } from './resource-bindings-tab';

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

function holdRequest() {
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { wait: vi.fn(() => pending), release };
}

async function renderBindings(
  { scope, path, event, useDetail }: (typeof workloads)[number],
  delays: Partial<Record<'bindings' | 'secrets' | 'post', () => Promise<void>>> = {},
) {
  const fake = new FakeRealtimeConnection();
  const other = { id: 'other', scope, resourceId: 'r1', name: 'OTHER', kind: 'Variable', value: 'original' };
  let entries = [other];
  const saved: unknown[] = [];
  const bindings = () => HttpResponse.json({ entries, effectiveEntries: entries });
  const url = '*/api/v1/resourceBindings/' + scope + '/r1';
  server.use(
    http.get('*/api/v1/' + path + '/r1', () => HttpResponse.json(resource)),
    http.get('*/api/v1/resourceBindings/secrets', async () => {
      if (saved.length) await delays.secrets?.();
      return HttpResponse.json({ secrets: [], capabilities: {} });
    }),
    http.get(url, async () => {
      if (saved.length) await delays.bindings?.();
      return bindings();
    }),
    http.post(url, async ({ request }) => {
      const input = await request.json();
      saved.push(input);
      await delays.post?.();
      const entry = { ...other, id: 'new', ...(input as object) };
      entries = [...entries, entry];
      return bindings();
    }),
    http.patch(url, async ({ request }) => {
      const input = (await request.json()) as { id: string; name: string; value: string };
      saved.push(input);
      entries = entries.map((entry) => (entry.id === input.id ? { ...entry, ...input } : entry));
      return bindings();
    }),
  );
  function Editor() {
    const detail = useDetail();
    return detail ? <ResourceBindingsTab scope={scope} resourceId="r1" /> : null;
  }
  const { user, queryClient } = renderCitadel(<Editor />, {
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
  async function addDraft(name: string) {
    await user.click(screen.getByRole('button', { name: 'Add Binding' }));
    await user.click(screen.getByText('Add variable'));
    await user.type(screen.getByPlaceholderText('DATABASE_URL'), name);
    await user.type(screen.getByPlaceholderText('Value'), 'draft');
  }
  async function edit(field: string, value: string) {
    await user.click(screen.getByRole('button', { name: 'Open menu' }));
    await user.click(screen.getByText('Edit'));
    await user.clear(screen.getByPlaceholderText(field));
    await user.type(screen.getByPlaceholderText(field), value);
  }
  const save = () => user.click(screen.getByRole('button', { name: 'Save' }));
  return { user, saved, refresh, addDraft, edit, save, queryClient };
}

it.each(workloads)('renames the saved $scope value while the bindings refresh is pending', async (workload) => {
  const bindings = holdRequest();
  const { edit, save, saved } = await renderBindings(workload, { bindings: bindings.wait });
  try {
    await edit('Value', 'new');
    await save();
    await waitFor(() => expect(bindings.wait).toHaveBeenCalled());
    await edit('DATABASE_URL', 'RENAMED');
    await save();
    await waitFor(() =>
      expect(saved).toEqual([
        expect.objectContaining({ id: 'other', name: 'OTHER', value: 'new' }),
        expect.objectContaining({ id: 'other', name: 'RENAMED', value: 'new' }),
      ]),
    );
  } finally {
    bindings.release();
  }
});

it.each(workloads)('keeps the next $scope draft when the previous secrets refresh finishes', async (workload) => {
  const secrets = holdRequest();
  const { addDraft, save, queryClient } = await renderBindings(workload, { secrets: secrets.wait });
  try {
    await addDraft('FIRST');
    await save();
    await screen.findByText('FIRST');
    await waitFor(() => expect(secrets.wait).toHaveBeenCalled());
    expect(screen.queryByRole('dialog')).toBeNull();
    await addDraft('SECOND');
  } finally {
    secrets.release();
  }
  await waitFor(() => expect(queryClient.isFetching()).toBe(0));
  expect(screen.getByPlaceholderText('DATABASE_URL')).toHaveValue('SECOND');
  expect(screen.getByPlaceholderText('Value')).toHaveValue('draft');
});

it.each(workloads)('keeps a new $scope draft when a dismissed POST finishes', async (workload) => {
  const post = holdRequest();
  const { user, addDraft, save, queryClient } = await renderBindings(workload, { post: post.wait });
  try {
    await addDraft('FIRST');
    await save();
    await waitFor(() => expect(post.wait).toHaveBeenCalled());
    await user.click(screen.getByRole('button', { name: 'Close' }));
    await addDraft('SECOND');
  } finally {
    post.release();
  }
  await screen.findByText('FIRST');
  await waitFor(() => expect(queryClient.isFetching()).toBe(0));
  expect(screen.getByPlaceholderText('DATABASE_URL')).toHaveValue('SECOND');
  expect(screen.getByPlaceholderText('Value')).toHaveValue('draft');
  expect(screen.getByRole('button', { name: 'Save' })).toBeEnabled();
});

it.each(workloads)('keeps a $scope draft when another binding changes', async (workload) => {
  const { addDraft, save, saved, refresh } = await renderBindings(workload);
  await addDraft('DRAFT_KEY');

  refresh();
  await screen.findByText('remote');
  expect(screen.getByPlaceholderText('DATABASE_URL')).toHaveValue('DRAFT_KEY');
  expect(screen.getByPlaceholderText('Value')).toHaveValue('draft');
  await save();
  await screen.findByText('DRAFT_KEY');
  expect(saved).toEqual([expect.objectContaining({ name: 'DRAFT_KEY', value: 'draft', kind: 'Variable' })]);
  expect(screen.getByText('remote')).toBeVisible();
});

it.each(['changed', 'deleted'])('blocks saving a draft when its binding was %s remotely', async (change) => {
  const { edit, refresh } = await renderBindings(workloads[0]);
  await edit('Value', 'draft');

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

it('tests a stored secret reference without saving and blocks repeat tests and saves while pending', async () => {
  const requestStarted = vi.fn();
  const onSave = vi.fn();
  const pending = holdRequest();
  server.use(
    http.post('*/api/v1/resourceBindings/secrets/external/test', async ({ request }) => {
      requestStarted(await request.json());
      await pending.wait();
      return HttpResponse.json({ success: true, message: 'Reference found' });
    }),
  );
  const { user } = renderCitadel(
    <EditExternalSecretDialog
      open
      providers={[]}
      input={{
        name: 'APP',
        providerId: 'vault',
        externalPath: ' /apps/test/ ',
        externalKey: 'api-key',
        externalVersion: null,
      }}
      isPending={false}
      onInputChange={vi.fn()}
      onOpenChange={vi.fn()}
      onSave={onSave}
    />,
  );
  const test = screen.getByRole('button', { name: 'Test' });
  const save = screen.getByRole('button', { name: 'Save' });
  try {
    await user.click(test);
    await waitFor(() =>
      expect(requestStarted).toHaveBeenCalledWith({
        providerId: 'vault',
        externalPath: 'apps/test',
        externalKey: 'api-key',
        externalVersion: null,
      }),
    );
    expect(test).toBeDisabled();
    expect(save).toBeDisabled();
  } finally {
    pending.release();
  }
  await waitFor(() => expect(save).toBeEnabled());
  expect(onSave).not.toHaveBeenCalled();
});
