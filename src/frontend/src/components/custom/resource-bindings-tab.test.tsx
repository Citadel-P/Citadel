import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { ResourceBindingScope } from '@/api/generated/api.types';
import { useDeploymentGroup } from '@/features/deployments/form/hooks/useDeploymentGroup';
import { useStackGroup } from '@/features/stacks/form/hooks/useStackGroup';
import { useSwarmServiceGroup } from '@/features/swarm-services/hooks/useSwarmServiceGroup';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { BindingComponents } from '@/features/bindings';
import { SavedSecrets } from '@/features/bindings/saved-secrets';
import { EditExternalSecretDialog } from '@/features/bindings/secret-fields';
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
      const entry = { ...other, id: 'new', ...(input as object), ...(input as { source: object }).source };
      entries = [...entries, entry];
      return bindings();
    }),
    http.patch(url, async ({ request }) => {
      const input = (await request.json()) as { id: string; name: string; source: { value: string } };
      saved.push(input);
      entries = entries.map((entry) => (entry.id === input.id ? { ...entry, ...input, ...input.source } : entry));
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
    await user.click(screen.getByRole('menuitem', { name: 'Variable' }));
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
        expect.objectContaining({ id: 'other', name: 'OTHER', source: { kind: 'Variable', value: 'new' } }),
        expect.objectContaining({ id: 'other', name: 'RENAMED', source: { kind: 'Variable', value: 'new' } }),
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
  expect(saved).toEqual([expect.objectContaining({ name: 'DRAFT_KEY', source: { value: 'draft', kind: 'Variable' } })]);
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
  const fake = new FakeRealtimeConnection();
  const { user, rerender } = renderCitadel(<ResourceBindingsTab scope={ResourceBindingScope.Stack} resourceId="r1" />, {
    groups: { connectionFactory: () => fake.asRealtimeConnection(), startConnection: () => fake.start() },
  });
  await user.click(screen.getByRole('button', { name: 'Add Binding' }));
  await user.click(screen.getByRole('menuitem', { name: 'Variable' }));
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
        credentialId: 'vault',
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
        credentialId: 'vault',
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

it.each(workloads)(
  'saves an encrypted secret in one request on $scope without caching its value',
  async ({ scope }) => {
    const posted = vi.fn();
    const url = '*/api/v1/resourceBindings/' + scope + '/r1';
    const empty = { entries: [], effectiveEntries: [] };
    server.use(
      http.get('*/api/v1/resourceBindings/secrets', () => HttpResponse.json({ secrets: [], capabilities: {} })),
      http.get(url, () => HttpResponse.json(empty)),
      http.post(url, async ({ request }) => {
        posted(await request.json());
        return HttpResponse.json(empty);
      }),
    );
    const { user, queryClient } = renderCitadel(<ResourceBindingsTab scope={scope} resourceId="r1" />, {
      groups: { realtimeTransport: 'Disabled' },
    });
    await user.click(screen.getByRole('button', { name: 'Add Binding' }));
    expect(screen.getAllByRole('menuitem')).toHaveLength(2);
    await user.click(screen.getByRole('menuitem', { name: 'Secret' }));
    await user.type(screen.getByPlaceholderText('DATABASE_URL'), 'DB_PASSWORD');
    const field = screen.getByLabelText('Secret value');
    expect(field).toHaveAttribute('type', 'password');
    await user.type(field, 'synthetic-private-value');
    await user.click(screen.getByRole('button', { name: 'Add secret' }));
    await waitFor(() => expect(posted).toHaveBeenCalledTimes(1));
    expect(posted).toHaveBeenCalledWith({
      name: 'DB_PASSWORD',
      source: { kind: 'Encrypted', value: 'synthetic-private-value' },
    });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(JSON.stringify(queryClient.getQueriesData({}))).not.toContain('synthetic-private-value');
    expect(
      JSON.stringify(
        queryClient
          .getMutationCache()
          .getAll()
          .map((m) => m.state.variables),
      ),
    ).not.toContain('synthetic-private-value');
  },
);

it('requires confirmation of both revisions before restoring a shadowed global', async () => {
  const entry = {
    id: 'local',
    name: 'REGION',
    kind: 'Variable',
    value: 'west',
    revision: 'local-version',
    inheritedRevision: 'global-version',
    inheritedKind: 'Secret',
    inheritedSecretId: 'shared',
    inheritedSecretRevision: 'current',
  };
  const restored = vi.fn();
  server.use(
    http.get('*/api/v1/resourceBindings/secrets', () =>
      HttpResponse.json({
        secrets: [
          {
            id: 'shared',
            revision: 'current',
            global: true,
            name: 'REGION',
            credentialId: 'vault',
            credentialName: 'production',
            externalPath: 'apps/web',
            externalKey: 'region',
            externalVersion: 3,
            providerType: 'VaultCompatibleKvV2',
          },
        ],
        capabilities: {},
      }),
    ),
    http.get('*/api/v1/resourceBindings/Stack/r1', () =>
      HttpResponse.json({ entries: [entry], effectiveEntries: [entry] }),
    ),
    http.delete('*/api/v1/resourceBindings/Stack/r1/local', async ({ request }) => {
      restored(await request.json());
      return HttpResponse.json({ entries: [], effectiveEntries: [] });
    }),
  );
  const { user } = renderCitadel(<ResourceBindingsTab scope={ResourceBindingScope.Stack} resourceId="r1" />, {
    groups: { realtimeTransport: 'Disabled' },
  });
  await user.click(await screen.findByRole('button', { name: 'Restore inherited value' }));
  expect(screen.getByText('Citadel variable')).toBeVisible();
  expect(await screen.findByText('REGION · production · Global · apps/web · region · v3')).toBeVisible();
  expect(restored).not.toHaveBeenCalled();
  await user.click(screen.getAllByRole('button', { name: 'Restore inherited value' }).at(-1)!);
  await waitFor(() =>
    expect(restored).toHaveBeenCalledWith({ expected: 'local-version', inherited: 'global-version' }),
  );
});

it('offers only usable connections and submits a KV reference without probing it', async () => {
  const submitted = vi.fn();
  const probe = vi.fn();
  const url = '*/api/v1/resourceBindings/Stack/r1';
  const empty = { entries: [], effectiveEntries: [] };
  server.use(
    http.get(url, () => HttpResponse.json(empty)),
    http.get('*/api/v1/resourceBindings/secrets', () =>
      HttpResponse.json({ secrets: [], capabilities: { canWrite: true } }),
    ),
    http.get('*/api/v1/credentials', () =>
      HttpResponse.json({
        credentials: [
          { id: 'kv1', name: 'production', method: 'VaultKvV2', canUse: true },
          { id: 'kv2', name: 'restricted', method: 'VaultKvV2', canUse: false },
          { id: 'git', name: 'repository', method: 'Token', canUse: true },
        ],
        capabilities: { canWrite: false },
      }),
    ),
    http.post('*/api/v1/resourceBindings/secrets/external/test', () => {
      probe();
      return HttpResponse.json({ success: true });
    }),
    http.post(url, async ({ request }) => {
      submitted(await request.json());
      return HttpResponse.json(empty);
    }),
  );
  const { user } = renderCitadel(<ResourceBindingsTab scope={ResourceBindingScope.Stack} resourceId="r1" />, {
    groups: { realtimeTransport: 'Disabled' },
  });
  await user.click(screen.getByRole('button', { name: 'Add Binding' }));
  await user.click(screen.getByRole('menuitem', { name: 'Secret' }));
  await user.type(screen.getByPlaceholderText('DATABASE_URL'), 'PASSWORD');
  await user.click(screen.getByLabelText('Source'));
  const production = await screen.findByText('Vault / OpenBao · production');
  expect(screen.queryByText(/restricted|repository|Connect secret provider/)).toBeNull();
  await user.click(production);
  await user.type(screen.getByPlaceholderText('apps/api/prod'), 'db/main');
  await user.type(screen.getByPlaceholderText('api_key'), 'password');
  expect(screen.getByRole('button', { name: 'Test access' })).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Add secret' }));
  await waitFor(() =>
    expect(submitted).toHaveBeenCalledWith({
      name: 'PASSWORD',
      source: {
        kind: 'VaultKvV2',
        credentialId: 'kv1',
        externalPath: 'db/main',
        externalKey: 'password',
        externalVersion: null,
      },
    }),
  );
  expect(probe).not.toHaveBeenCalled();
});

it('only offers deletion for an unassigned secret in the manager', async () => {
  server.use(
    http.get('*/api/v1/credentials', () => HttpResponse.json({ credentials: [] })),
    http.get('*/api/v1/resourceBindings/secrets', ({ request }) => {
      const include = new URL(request.url).searchParams.get('includeUnassigned');
      return HttpResponse.json({
        secrets:
          include === 'true'
            ? [{ id: 'unused', name: 'OLD_KEY', global: false, credentialId: 'kv', credentialName: 'production' }]
            : [],
        capabilities: { canWrite: true },
      });
    }),
  );
  renderCitadel(<SavedSecrets close={vi.fn()} onPick={vi.fn()} />, { groups: { realtimeTransport: 'Disabled' } });
  expect(await screen.findByText('OLD_KEY · production · Unassigned')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Use' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Edit' })).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Delete' })).toBeEnabled();
});

it('blocks restore until the inherited definition matches the reviewed revision', async () => {
  const entry = {
    id: 'local',
    name: 'TOKEN',
    kind: 'Variable',
    value: 'sample',
    revision: 'local',
    inheritedKind: 'Secret',
    inheritedSecretId: 'secret',
    inheritedRevision: 'new-binding',
    inheritedSecretRevision: 'new-source',
  };
  let stale = true;
  server.use(
    http.get('*/api/v1/resourceBindings/Stack/r1', () =>
      HttpResponse.json({ entries: [entry], effectiveEntries: [entry] }),
    ),
    http.get('*/api/v1/resourceBindings/secrets', () =>
      HttpResponse.json({
        capabilities: {},
        secrets: [
          {
            id: 'secret',
            revision: stale ? 'old-source' : 'new-source',
            name: 'TOKEN',
            global: true,
            credentialId: 'vault',
            credentialName: 'vault',
            providerType: 'VaultCompatibleKvV2',
            externalPath: stale ? 'apps/old' : 'apps/new',
            externalKey: 'key',
          },
        ],
      }),
    ),
  );
  const { user } = renderCitadel(<ResourceBindingsTab scope={ResourceBindingScope.Stack} resourceId="r1" />, {
    groups: { realtimeTransport: 'Disabled' },
  });
  await user.click(await screen.findByRole('button', { name: 'Restore inherited value' }));
  const refresh = await screen.findByRole('button', { name: 'Refresh sources' });
  const confirm = screen.getAllByRole('button', { name: 'Restore inherited value' }).at(-1)!;
  expect(confirm).toBeDisabled();
  expect(screen.queryByText(/apps\/old/)).not.toBeInTheDocument();
  stale = false;
  await user.click(refresh);
  expect(await screen.findByText(/apps\/new/)).toBeVisible();
  expect(confirm).toBeEnabled();
});

it('refreshes a conflicted saved reference and preserves the draft until canceled', async () => {
  let version = 'initial';
  server.use(
    http.get('*/api/v1/credentials', () => HttpResponse.json({ credentials: [] })),
    http.get('*/api/v1/resourceBindings/secrets', () =>
      HttpResponse.json({
        capabilities: { canWrite: true },
        secrets: [
          {
            id: 'secret',
            name: 'TOKEN',
            global: true,
            credentialId: 'kv',
            credentialName: 'Vault',
            providerType: 'VaultCompatibleKvV2',
            externalPath: version,
            externalKey: 'token',
            updatedAt: version,
            revision: version,
          },
        ],
      }),
    ),
    http.patch('*/api/v1/resourceBindings/secrets/external/secret', () => {
      version = 'changed';
      return HttpResponse.json({ status: 409 }, { status: 409 });
    }),
  );
  const confirmation = vi.spyOn(window, 'confirm').mockReturnValue(true);
  try {
    const { user } = renderCitadel(<SavedSecrets close={vi.fn()} onPick={vi.fn()} />, {
      groups: { realtimeTransport: 'Disabled' },
    });
    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    await user.type(screen.getByDisplayValue('initial'), '/draft');
    await user.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText(/This saved secret changed/)).toBeVisible();
    expect(screen.getByDisplayValue('initial/draft')).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
    await user.click(screen.getByRole('button', { name: 'Cancel' }));
    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    expect(await screen.findByDisplayValue('changed')).toBeEnabled();
  } finally {
    confirmation.mockRestore();
  }
});

it('refreshes global bindings and saved sources on the authorized group invalidation', async () => {
  const fake = new FakeRealtimeConnection();
  let label = 'first';
  const definitions = vi.fn(() => HttpResponse.json({ secrets: [], capabilities: {} }));
  server.use(
    http.get('*/api/v1/resourceBindings/global', () =>
      HttpResponse.json({
        entries: [{ id: 'key', name: label, kind: 'Variable' }],
        capabilities: {},
      }),
    ),
    http.get('*/api/v1/resourceBindings/secrets', definitions),
  );
  function GlobalBindings() {
    const { items } = BindingComponents.useData!('');
    return <span>{items[0]?.name}</span>;
  }
  renderCitadel(<GlobalBindings />, {
    groups: { connectionFactory: () => fake.asRealtimeConnection(), startConnection: () => fake.start() },
  });
  expect(await screen.findByText('first')).toBeVisible();
  await waitFor(() => expect(definitions).toHaveBeenCalled());
  const reads = definitions.mock.calls.length;
  label = 'second';
  act(() => fake.emit('GlobalBindingsChanged', null));
  expect(await screen.findByText('second')).toBeVisible();
  await waitFor(() => expect(definitions.mock.calls.length).toBeGreaterThan(reads));
});
