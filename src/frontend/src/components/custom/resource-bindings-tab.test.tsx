import { act, screen, waitFor, within } from '@testing-library/react';
import { toast } from 'sonner';
import { http, HttpResponse } from 'msw';
import { ResourceBindingScope } from '@/api/generated/api.types';
import { useDeploymentGroup } from '@/features/deployments/form/hooks/useDeploymentGroup';
import { useStackGroup } from '@/features/stacks/form/hooks/useStackGroup';
import { useSwarmServiceGroup } from '@/features/swarm-services/hooks/useSwarmServiceGroup';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { BindingComponents } from '@/features/bindings';
import { RegularResourceView } from '@/pages/regular-resource';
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
      providers={[{ id: 'vault', name: 'Vault' }]}
      input={{
        method: 'VaultKvV2',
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
        method: 'VaultKvV2',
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
    const source = screen.getByLabelText('Source');
    const name = screen.getByLabelText('Binding name');
    const field = screen.getByLabelText('Secret value');
    expect(source).toAppearBefore(name);
    expect(name).toAppearBefore(field);
    await user.type(name, 'DB_PASSWORD');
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
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(screen.getByRole('menuitem', { name: 'Restore inherited value' }));
  expect(screen.getByText('Citadel variable')).toBeVisible();
  expect(await screen.findByText('REGION · production · Global · apps/web · region · v3')).toBeVisible();
  expect(restored).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Restore inherited value' }));
  await waitFor(() =>
    expect(restored).toHaveBeenCalledWith({ expected: 'local-version', inherited: 'global-version' }),
  );
});

it('suggests the saved secret name until the user edits or clears it', async () => {
  const secrets = ['FIRST', 'SECOND'].map((name) => ({ id: name, name, providerType: 'InternalEncrypted' }));
  server.use(
    http.get('*/api/v1/resourceBindings/Deployment/r1', () => HttpResponse.json({ entries: [], effectiveEntries: [] })),
    http.get('*/api/v1/resourceBindings/secrets', () => HttpResponse.json({ secrets, capabilities: {} })),
  );
  const { user } = renderCitadel(<ResourceBindingsTab scope={ResourceBindingScope.Deployment} resourceId="r1" />, {
    groups: { realtimeTransport: 'Disabled' },
  });
  await user.click(screen.getByRole('button', { name: 'Add Binding' }));
  await user.click(screen.getByRole('menuitem', { name: 'Secret' }));
  await user.click(screen.getByLabelText('Source'));
  await user.click(screen.getByRole('option', { name: 'Existing secret' }));
  const name = screen.getByLabelText('Binding name');
  const picker = screen.getByLabelText('Saved secret');
  expect(picker).toAppearBefore(name);
  const choose = async (option: RegExp) => {
    await user.click(picker);
    await user.click(await screen.findByRole('option', { name: option }));
  };
  await choose(/FIRST/);
  expect(name).toHaveValue('FIRST');
  await choose(/SECOND/);
  expect(name).toHaveValue('SECOND');
  await user.clear(name);
  await choose(/FIRST/);
  expect(name).toHaveValue('');
  expect(screen.getByRole('button', { name: 'Add secret' })).toBeDisabled();
  await user.type(name, 'MY_ALIAS');
  await choose(/SECOND/);
  expect(name).toHaveValue('MY_ALIAS');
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
          { id: 'inf', name: 'payments', method: 'Infisical', canUse: true, project: 'finance', environment: 'prod' },
          { id: 'dop', name: 'payments', method: 'Doppler', canUse: true, project: 'finance', config: 'dev' },
          { id: 'kv2', name: 'restricted', method: 'VaultKvV2', canUse: false },
          { id: 'git', name: 'repository', method: 'Token', canUse: true },
          { id: 'sops', name: 'stack-key', usage: 'Sops', method: 'SopsAge', canUse: true },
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
  const name = screen.getByLabelText('Binding name');
  await user.click(screen.getByLabelText('Source'));
  for (const name of ['Vault / OpenBao · production', 'Infisical · payments', 'Doppler · payments']) {
    const option = await screen.findByRole('option', { name });
    expect(option.querySelector('svg[aria-hidden].size-4, img[aria-hidden].size-4')).toBeVisible();
  }
  expect(screen.queryByText(/restricted|repository|stack-key|Connect secret provider/)).toBeNull();
  await user.click(await screen.findByText('Infisical · payments'));
  expect(screen.getByPlaceholderText('/')).toHaveValue('/');
  expect(screen.getByText('finance · prod')).toBeVisible();
  await user.type(screen.getByPlaceholderText('api_key'), 'DISCARD');
  expect(screen.getByPlaceholderText('api_key')).toAppearBefore(name);
  expect(name).toHaveValue('DISCARD');
  await user.click(screen.getByLabelText('Source'));
  await user.click(await screen.findByText('Doppler · payments'));
  expect(screen.getByText('finance · dev')).toBeVisible();
  expect(screen.getByLabelText('Source').querySelector('img')).toHaveAttribute('alt', '');
  expect(screen.queryByText('Folder')).toBeNull();
  expect(screen.queryByText('Version')).toBeNull();
  expect(screen.getByPlaceholderText('api_key')).toHaveValue('');
  expect(name).toHaveValue('');
  await user.type(screen.getByPlaceholderText('api_key'), 'MixedCase');
  expect(name).toHaveValue('MixedCase');
  await user.clear(name);
  await user.type(name, 'PASSWORD');
  expect(screen.getByRole('button', { name: 'Add secret' })).toBeEnabled();
  await user.click(screen.getByLabelText('Source'));
  await user.click(await screen.findByText('Vault / OpenBao · production'));
  await user.type(screen.getByPlaceholderText('apps/api/prod'), 'db/main');
  await user.type(screen.getByPlaceholderText('api_key'), 'password');
  expect(name).toHaveValue('PASSWORD');
  expect(screen.getByRole('button', { name: 'Test access' })).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Add secret' }));
  await waitFor(() =>
    expect(submitted).toHaveBeenCalledWith({
      name: 'PASSWORD',
      source: {
        kind: 'External',
        reference: {
          method: 'VaultKvV2',
          credentialId: 'kv1',
          externalPath: 'db/main',
          externalKey: 'password',
          externalVersion: null,
        },
      },
    }),
  );
  expect(probe).not.toHaveBeenCalled();
});

async function editWorkloadSecret({
  scope = ResourceBindingScope.Stack,
  method = 'VaultKvV2',
  global = false,
  restricted = false,
  revision = 'source-1',
  version = null,
}: {
  scope?: (typeof workloads)[number]['scope'];
  method?: string;
  global?: boolean;
  restricted?: boolean;
  revision?: string;
  version?: number | null;
}) {
  const url = '*/api/v1/resourceBindings/' + scope + '/r1';
  const entry = {
    id: 'key',
    name: 'DB_PASSWORD',
    kind: 'Secret',
    secretId: 'db',
    revision: 'binding-1',
    secretRevision: 'source-1',
  };
  const secret = {
    id: 'db',
    name: 'ORIGINAL',
    revision,
    global,
    providerType: method === 'VaultKvV2' ? 'VaultCompatibleKvV2' : method,
    ...(restricted || method === 'InternalEncrypted'
      ? {}
      : {
          credentialId: 'provider',
          credentialName: 'production',
          externalKey: 'PASSWORD',
          externalPath: method === 'Doppler' ? null : method === 'Infisical' ? '/apps' : 'citadel/database',
          externalVersion: version,
        }),
  };
  const patch = vi.fn();
  const test = vi.fn();
  const bindings = () => HttpResponse.json({ entries: [entry], effectiveEntries: [entry] });
  server.use(
    http.get(url, bindings),
    http.get('*/api/v1/resourceBindings/secrets', () =>
      HttpResponse.json({ secrets: [secret], capabilities: { canWrite: !restricted } }),
    ),
    http.get('*/api/v1/credentials', () =>
      HttpResponse.json({
        credentials: [{ id: 'provider', name: 'production', method, canUse: !restricted }],
        capabilities: {},
      }),
    ),
    http.post('*/api/v1/resourceBindings/secrets/external/test', async ({ request }) => {
      test(Object.fromEntries(new URL(request.url).searchParams), await request.json());
      return HttpResponse.json({ success: true, message: 'Reference found' });
    }),
    http.patch(url, async ({ request }) => {
      patch(await request.json());
      return bindings();
    }),
  );
  const { user } = renderCitadel(<ResourceBindingsTab scope={scope} resourceId="r1" />, {
    groups: { realtimeTransport: 'Disabled' },
  });
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(screen.getByRole('menuitem', { name: 'Edit' }));
  const dialog = within(await screen.findByRole('dialog', { name: 'Edit secret' }));
  const save = async () => {
    await user.click(dialog.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(patch).toHaveBeenCalledOnce());
    return patch.mock.calls[0][0];
  };
  return { user, dialog, save, test };
}

it.each([
  { version: null, next: 1 },
  { version: 1, next: null },
])('opens the saved Vault reference and tests and saves version $next for this Stack', async ({ version, next }) => {
  const { user, dialog, save, test } = await editWorkloadSecret({ version });
  const input = await dialog.findByPlaceholderText('Latest');
  expect(dialog.getByLabelText('Source')).toHaveTextContent('Vault / OpenBao · production');
  expect(dialog.getByPlaceholderText('apps/api/prod')).toHaveValue('citadel/database');
  expect(dialog.getByPlaceholderText('api_key')).toHaveValue('PASSWORD');
  expect(input).toHaveValue(version);
  if (next) await user.type(input, String(next));
  else await user.clear(input);
  const reference = {
    method: 'VaultKvV2',
    credentialId: 'provider',
    externalPath: 'citadel/database',
    externalKey: 'PASSWORD',
    externalVersion: next,
  };
  await user.click(dialog.getByRole('button', { name: 'Test access' }));
  await waitFor(() => expect(test).toHaveBeenCalledWith({ scope: 'Stack', resourceId: 'r1' }, reference));
  await waitFor(() => expect(dialog.getByRole('button', { name: 'Save' })).toBeEnabled());
  expect(await save()).toEqual({
    id: 'key',
    expected: 'binding-1',
    name: 'DB_PASSWORD',
    source: { kind: 'External', reference },
  });
});

it.each([
  { scope: ResourceBindingScope.Stack, method: 'VaultKvV2' },
  { scope: ResourceBindingScope.Deployment, method: 'Infisical' },
  { scope: ResourceBindingScope.SwarmService, method: 'Doppler' },
] as const)('keeps the saved ID for a renamed $method binding after undoing edits', async (options) => {
  const { user, dialog, save } = await editWorkloadSecret(options);
  const field = await dialog.findByDisplayValue('PASSWORD');
  if (options.method === 'Infisical') expect(dialog.getByPlaceholderText('/')).toHaveValue('/apps');
  if (options.method === 'Doppler') expect(dialog.queryByText('Secret path')).toBeNull();
  await user.type(field, 'X{Backspace}');
  await user.type(dialog.getByDisplayValue('DB_PASSWORD'), '_NEW');
  expect(await save()).toMatchObject({ name: 'DB_PASSWORD_NEW', source: { kind: 'Existing', secretId: 'db' } });
});

it('requires an explicit choice to fork a shared reference for a workload', async () => {
  const { user, dialog, save } = await editWorkloadSecret({ global: true, method: 'Doppler' });
  const field = await dialog.findByDisplayValue('PASSWORD');
  expect(field).toBeDisabled();
  await user.click(dialog.getByRole('button', { name: 'Change for this binding' }));
  await user.type(field, '_NEW');
  expect((await save()).source).toEqual({
    kind: 'External',
    reference: { method: 'Doppler', credentialId: 'provider', externalKey: 'PASSWORD_NEW' },
  });
});

it('retains a saved encrypted value when the field is empty', async () => {
  const { dialog, save } = await editWorkloadSecret({ method: 'InternalEncrypted' });
  expect(await dialog.findByPlaceholderText(/Saved secret/)).toHaveValue('');
  expect((await save()).source).toEqual({ kind: 'Existing', secretId: 'db' });
});

it('submits a replacement when the user enters a new encrypted value', async () => {
  const { user, dialog, save } = await editWorkloadSecret({ method: 'InternalEncrypted' });
  await user.type(await dialog.findByPlaceholderText(/Saved secret/), 'new-value');
  expect((await save()).source).toEqual({ kind: 'Encrypted', value: 'new-value' });
});

it('discards unsaved provider changes when switching back to the saved secret', async () => {
  const { user, dialog, save } = await editWorkloadSecret({ version: 3 });
  await user.type(await dialog.findByDisplayValue('PASSWORD'), '_NEW');
  await user.click(dialog.getByLabelText('Source'));
  await user.click(await screen.findByRole('option', { name: 'Existing secret' }));
  expect(dialog.getByLabelText('Saved secret')).toHaveTextContent('citadel/database · PASSWORD · v3');
  expect(dialog.queryByRole('button', { name: 'Test access' })).toBeNull();
  expect((await save()).source).toEqual({ kind: 'Existing', secretId: 'db' });
});

it('keeps restricted references selectable without revealing provider fields', async () => {
  const { dialog, save } = await editWorkloadSecret({ restricted: true });
  expect(await dialog.findByLabelText('Saved secret')).toHaveTextContent('Restricted');
  expect(dialog.queryByText('Secret key')).toBeNull();
  expect((await save()).source).toEqual({ kind: 'Existing', secretId: 'db' });
});

it('blocks saving a definition from a different revision', async () => {
  const { dialog } = await editWorkloadSecret({ revision: 'source-2' });
  expect(await dialog.findByRole('alert')).toHaveTextContent('binding was changed');
  expect(dialog.getByRole('button', { name: 'Save' })).toBeDisabled();
});

it('shows unassigned secrets in the table for cleanup only', async () => {
  mockGlobalBindings(true, []);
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
  const { user } = renderBindingsPage('/bindings?status=Unassigned');
  expect(await screen.findByText('OLD_KEY')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Test access' })).toBeNull();
  expect(screen.getByRole('checkbox', { name: 'Select binding' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Open menu' }));
  expect(screen.getAllByRole('menuitem')).toHaveLength(1);
  const deleted = vi.fn();
  server.use(
    http.delete('*/api/v1/resourceBindings/secrets/unused', () => {
      deleted();
      return new HttpResponse(null, { status: 204 });
    }),
  );
  await user.click(screen.getByRole('menuitem', { name: 'Delete secret' }));
  const dialog = within(await screen.findByRole('dialog', { name: 'Confirm Delete secret' }));
  const submit = dialog.getByRole('button', { name: 'Delete secret' });
  expect(submit).toBeDisabled();
  expect(deleted).not.toHaveBeenCalled();
  await user.type(dialog.getByLabelText('Enter OLD_KEY to confirm'), 'OLD_KEY');
  await user.click(submit);
  await waitFor(() => expect(deleted).toHaveBeenCalledOnce());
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
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(screen.getByRole('menuitem', { name: 'Restore inherited value' }));
  const refresh = await screen.findByRole('button', { name: 'Refresh sources' });
  const confirm = screen.getByRole('button', { name: 'Restore inherited value' });
  expect(confirm).toBeDisabled();
  expect(screen.queryByText(/apps\/old/)).not.toBeInTheDocument();
  stale = false;
  await user.click(refresh);
  expect(await screen.findByText(/apps\/new/)).toBeVisible();
  expect(confirm).toBeEnabled();
});

it('refreshes a conflicted saved reference and preserves the draft until canceled', async () => {
  let version = 'initial';
  const patch = vi.fn();
  mockGlobalBindings(true, []);
  server.use(
    http.get('*/api/v1/credentials', () =>
      HttpResponse.json({
        credentials: [{ id: 'kv', name: 'Vault', method: 'VaultKvV2', usage: 'SecretProvider', canUse: true }],
      }),
    ),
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
            updatedAt: '2026-10-10T00:00:00Z',
            revision: version,
          },
        ],
      }),
    ),
    http.patch('*/api/v1/resourceBindings/secrets/external/secret', async ({ request }) => {
      patch(await request.json());
      version = 'changed';
      return HttpResponse.json({ status: 409 }, { status: 409 });
    }),
  );
  const { user } = renderBindingsPage();
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(screen.getByRole('menuitem', { name: 'Edit reference' }));
  await user.type(screen.getByDisplayValue('initial'), '/draft');
  await user.click(screen.getByRole('button', { name: 'Save' }));
  const confirmation = within(await screen.findByRole('dialog', { name: 'Confirm Update reference' }));
  expect(confirmation.getByRole('button', { name: 'Update reference' })).toBeDisabled();
  await user.type(confirmation.getByLabelText('Enter TOKEN to confirm'), 'TOKEN');
  await user.click(confirmation.getByRole('button', { name: 'Update reference' }));
  expect(await screen.findByText(/This saved secret changed/)).toBeVisible();
  expect(patch).toHaveBeenCalledWith(expect.objectContaining({ expected: 'initial', confirmImpact: true }));
  expect(screen.getByDisplayValue('initial/draft')).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(screen.getByRole('menuitem', { name: 'Edit reference' }));
  expect(await screen.findByDisplayValue('changed')).toBeEnabled();
});

function mockGlobalBindings(canWrite: boolean, entries: unknown[], secrets: unknown[] = [], usage: unknown[] = []) {
  const capabilities = { canRead: true, canWrite, canExecute: false };
  server.use(
    http.get('*/api/v1/resourceBindings/global', () => HttpResponse.json({ entries, capabilities, usage })),
    http.get('*/api/v1/resourceBindings/secrets', () => HttpResponse.json({ secrets, capabilities })),
  );
}

function renderGlobalBindings(canWrite: boolean, entries: unknown[], route = '/bindings') {
  mockGlobalBindings(canWrite, entries);
  return renderBindingsPage(route);
}

function renderBindingsPage(route = '/bindings', fake = new FakeRealtimeConnection()) {
  return renderCitadel(<RegularResourceView type="Binding" Components={BindingComponents} showTaskSheet={false} />, {
    route,
    groups: { connectionFactory: () => fake.asRealtimeConnection(), startConnection: () => fake.start() },
  });
}

it.each([false, true])('offers creation in the empty global table only to writers (canWrite=%s)', async (canWrite) => {
  const { user } = renderGlobalBindings(canWrite, [], '/bindings?type=Secret');
  const table = within(await screen.findByRole('table', { busy: false }));
  await user.click(table.getByRole('button', { name: 'Clear filters' }));
  expect(await table.findByText('No bindings yet')).toBeVisible();
  expect(table.getByText(/Global variables and secrets/)).toBeVisible();
  if (!canWrite) {
    expect(table.queryByRole('button', { name: 'Add Binding' })).toBeNull();
    return;
  }
  await user.click(table.getByRole('button', { name: 'Add Binding' }));
  await user.click(screen.getByRole('menuitem', { name: 'Variable' }));
  expect(screen.getByRole('dialog', { name: 'Add variable' })).toBeVisible();
});

it('links the empty local table to inherited bindings without requiring write access', async () => {
  server.use(
    http.get('*/api/v1/resourceBindings/secrets', () => HttpResponse.json({ secrets: [], capabilities: {} })),
    http.get('*/api/v1/resourceBindings/Stack/r1', () =>
      HttpResponse.json({
        entries: [],
        effectiveEntries: [{ id: 'key', name: 'REGION', kind: 'Variable', value: 'eu-west', isInherited: true }],
      }),
    ),
  );
  const { user } = renderCitadel(<ResourceBindingsTab scope={ResourceBindingScope.Stack} resourceId="r1" disabled />, {
    groups: { realtimeTransport: 'Disabled' },
  });
  const table = within(await screen.findByRole('table'));
  expect(await table.findByText('No local bindings yet')).toBeVisible();
  expect(table.queryByRole('button', { name: 'Add Binding' })).toBeNull();
  await user.click(table.getByRole('button', { name: 'View inherited' }));
  expect(table.getByText('eu-west')).toBeVisible();
  expect(screen.queryByRole('checkbox')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Open menu' })).toBeNull();
  expect(screen.queryByRole('link', { name: 'Global Bindings' })).toBeNull();
});

it('keeps global navigation in the toolbar and offers only relevant actions on inherited secrets', async () => {
  const local = { id: 'key', name: 'REGION', kind: 'Variable', value: 'eu-west' };
  const secret = {
    id: 'password',
    name: 'DB_PASSWORD',
    kind: 'Secret',
    secretId: 'db',
    isInherited: true,
    revision: 'v1',
  };
  server.use(
    http.get('*/api/v1/resourceBindings/secrets', () =>
      HttpResponse.json({
        capabilities: { canRead: true },
        secrets: [{ id: 'db', name: 'DB_PASSWORD', providerType: 'InternalEncrypted' }],
      }),
    ),
    http.get('*/api/v1/resourceBindings/Deployment/r1', () =>
      HttpResponse.json({ entries: [local], effectiveEntries: [local, secret] }),
    ),
  );
  const { user } = renderCitadel(<ResourceBindingsTab scope={ResourceBindingScope.Deployment} resourceId="r1" />, {
    groups: { realtimeTransport: 'Disabled' },
  });
  expect(await screen.findByRole('radio', { name: 'Local 1' })).toBeChecked();
  await user.click(screen.getByRole('radio', { name: 'All 2' }));
  expect(screen.getAllByText('DB_PASSWORD')).toHaveLength(1);
  expect(screen.getByText('********')).toBeVisible();
  expect(screen.getAllByRole('checkbox', { name: 'Select binding' })).toHaveLength(1);
  expect(await screen.findByRole('link', { name: 'Global Bindings' })).toHaveAttribute('href', '/bindings');
  await user.click(screen.getByRole('radio', { name: 'Inherited 1' }));
  expect(screen.queryByRole('checkbox')).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Open menu' }));
  expect(screen.getAllByRole('menuitem')).toHaveLength(1);
  await user.click(screen.getByRole('menuitem', { name: 'Override' }));
  const dialog = await screen.findByRole('dialog', { name: 'Override secret' });
  expect(within(dialog).getByDisplayValue('DB_PASSWORD')).toHaveAttribute('readonly');
});

it('keeps the workload scope, pending state and result when reopening the external secret menu', async () => {
  const success = vi.spyOn(toast, 'success');
  const pending = holdRequest();
  const probe = vi.fn();
  const entry = { id: 'key', name: 'TOKEN', kind: 'Secret', secretId: 'db' };
  server.use(
    http.get('*/api/v1/resourceBindings/secrets', () =>
      HttpResponse.json({
        capabilities: { canWrite: true },
        secrets: [
          { id: 'db', credentialId: 'vault', credentialName: 'production', providerType: 'VaultCompatibleKvV2' },
        ],
      }),
    ),
    http.get('*/api/v1/resourceBindings/Stack/r1', () =>
      HttpResponse.json({ entries: [entry], effectiveEntries: [entry] }),
    ),
    http.post('*/api/v1/resourceBindings/secrets/external/test', async ({ request }) => {
      probe(Object.fromEntries(new URL(request.url).searchParams), await request.json());
      await pending.wait();
      return HttpResponse.json({ success: true, message: 'Reference found' });
    }),
  );
  const { user } = renderCitadel(<ResourceBindingsTab scope={ResourceBindingScope.Stack} resourceId="r1" />, {
    groups: { realtimeTransport: 'Disabled' },
  });
  await screen.findByText('production');
  try {
    await user.click(screen.getByRole('button', { name: 'Open menu' }));
    await user.click(screen.getByRole('menuitem', { name: 'Test access' }));
    await waitFor(() => expect(probe).toHaveBeenCalledWith({ scope: 'Stack', resourceId: 'r1' }, { secretId: 'db' }));
    await user.click(screen.getByRole('button', { name: 'Open menu' }));
    expect(screen.getByRole('menuitem', { name: 'Test access' })).toHaveAttribute('aria-disabled', 'true');
  } finally {
    pending.release();
  }
  await waitFor(() =>
    expect(screen.getByRole('menuitem', { name: 'Test access' })).not.toHaveAttribute('aria-disabled'),
  );
  expect(success).toHaveBeenCalledWith('Reference found');
  success.mockRestore();
});

it.each([false, true])('shows global binding controls only with write access (canWrite=%s)', async (canWrite) => {
  renderGlobalBindings(canWrite, [{ id: 'key', name: 'REGION', kind: 'Variable', value: 'eu-west' }]);
  expect(await screen.findByText('eu-west')).toBeVisible();
  expect(screen.queryByText('Manage saved secrets')).toBeNull();
  for (const name of ['Add Binding', 'Open menu']) {
    expect(screen.queryAllByRole('button', { name })).toHaveLength(canWrite ? 1 : 0);
  }
  expect(screen.queryAllByRole('checkbox', { name: 'Select binding' })).toHaveLength(canWrite ? 1 : 0);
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

const saved = { id: 'db', name: 'Database password', providerType: 'InternalEncrypted', global: true, revision: 'r1' };
const aliases = ['DB_TOKEN', 'BACKUP_TOKEN'].map((name) => ({
  name,
  id: name,
  kind: 'Secret',
  secretId: 'db',
  revision: 'binding',
}));

it('shows shared secret usage once per visible resource, without an extra saved row', async () => {
  mockGlobalBindings(
    false,
    aliases,
    [saved],
    aliases.map(({ id }) => ({
      bindingId: id,
      secretId: 'db',
      resourceId: 's1',
      name: 'frontend',
      resourceType: 'Stack',
    })),
  );
  const { user } = renderBindingsPage();
  const usage = await screen.findByRole('button', { name: 'View usage for DB_TOKEN' });
  expect(usage).toHaveTextContent('1 resource');
  await user.click(usage);
  const dialog = within(screen.getByRole('dialog', { name: 'Usage for DB_TOKEN' }));
  expect(dialog.getByRole('link', { name: 'frontend (Stack)' })).toHaveAttribute('href', '/stacks/edit/s1');
  expect(screen.getByText('Shared by DB_TOKEN, BACKUP_TOKEN')).toBeVisible();
  expect(screen.getAllByRole('row')).toHaveLength(3);
  expect(screen.queryByRole('button', { name: 'Open menu' })).toBeNull();
  await user.keyboard('{Escape}');
  expect(usage).toHaveFocus();
});

it('explains when no binding usage is visible to the user', async () => {
  const { user } = renderGlobalBindings(false, [{ id: 'key', name: 'REGION', kind: 'Variable' }]);
  const usage = await screen.findByRole('button', { name: 'View usage for REGION' });
  expect(usage).toHaveTextContent('None visible');
  await user.click(usage);
  const dialog = within(screen.getByRole('dialog', { name: 'Usage for REGION' }));
  expect(dialog.getByText('No linked resources are visible to you.')).toBeVisible();
  expect(dialog.queryByRole('link')).toBeNull();
});

it('replaces an encrypted source for all aliases without caching the new value', async () => {
  mockGlobalBindings(true, aliases, [saved]);
  const patch = vi.fn();
  server.use(
    http.patch('*/api/v1/resourceBindings/secrets/internal/db', async ({ request }) => {
      patch(await request.json());
      return new HttpResponse(null, { status: 204 });
    }),
  );
  const { user, queryClient } = renderBindingsPage();
  const row = await screen.findByRole('row', { name: /DB_TOKEN/ });
  await user.click(within(row).getByRole('button', { name: 'Open menu' }));
  await user.click(screen.getByRole('menuitem', { name: 'Replace value' }));
  expect(screen.getByText(/every consumer/)).toBeVisible();
  await user.type(screen.getByLabelText('New secret value'), 'replacement');
  expect(patch).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Replace for all' }));
  await waitFor(() =>
    expect(patch).toHaveBeenCalledWith({ value: 'replacement', confirmImpact: true, expected: 'r1' }),
  );
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(
    JSON.stringify(
      queryClient
        .getMutationCache()
        .getAll()
        .map((m) => m.state.variables),
    ),
  ).not.toContain('replacement');
});

it('selects a saved secret directly from the filtered table', async () => {
  mockGlobalBindings(true, [{ id: 'var', kind: 'Variable', name: 'REGION' }], [saved]);
  const { user } = renderBindingsPage('/bindings?status=Saved');
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  expect(screen.queryByText('REGION')).toBeNull();
  await user.click(screen.getByRole('menuitem', { name: 'Use in binding' }));
  const dialog = within(screen.getByRole('dialog', { name: 'Add secret' }));
  expect(dialog.getByText(/Database password/)).toBeVisible();
  expect(dialog.getByLabelText('Binding name')).toHaveValue('');
  expect(dialog.getByRole('button', { name: 'Add secret' })).toBeDisabled();
  expect(dialog.queryByText('Manage saved secrets')).toBeNull();
});

it.each(['global', 'secrets'])('waits for a complete inventory after a failed initial %s read', async (failed) => {
  mockGlobalBindings(true, aliases, [saved]);
  server.use(
    http.get('*/api/v1/resourceBindings/' + failed, () => HttpResponse.json({ status: 503 }, { status: 503 })),
  );
  const { user } = renderBindingsPage();
  const retry = await screen.findByRole('button', { name: 'Retry' });
  expect(screen.queryByRole('table')).toBeNull();
  expect(screen.queryByText(/Showing previously loaded/)).toBeNull();
  expect(screen.queryByRole('button', { name: 'Add Binding' })).toBeNull();
  mockGlobalBindings(true, aliases, [saved]);
  await user.click(retry);
  expect(await screen.findByText('DB_TOKEN')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Add Binding' })).toBeEnabled();
});

it('clears cached binding rows and counts when access is revoked', async () => {
  const fake = new FakeRealtimeConnection();
  mockGlobalBindings(true, aliases, [saved]);
  renderBindingsPage('/bindings', fake);
  await screen.findByText('DB_TOKEN');
  expect(screen.getByText(/^2 bindings$/i)).toBeVisible();
  server.use(http.get('*/api/v1/resourceBindings/secrets', () => HttpResponse.json({ status: 403 }, { status: 403 })));
  act(() => fake.emit('GlobalBindingsChanged', null));
  await screen.findByRole('button', { name: 'Retry' });
  expect(screen.queryByText(/^2 bindings$/i)).toBeNull();
  expect(screen.queryByText('DB_TOKEN')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Add Binding' })).toBeNull();
});

it('keeps the previous complete rows when a usage refresh fails and retries the whole inventory', async () => {
  const fake = new FakeRealtimeConnection();
  mockGlobalBindings(true, aliases, [saved]);
  const { user } = renderBindingsPage('/bindings', fake);
  await screen.findByText('DB_TOKEN');
  mockGlobalBindings(true, [], [{ ...saved, name: 'Unpaired' }]);
  server.use(http.get('*/api/v1/resourceBindings/global', () => HttpResponse.json({ status: 503 }, { status: 503 })));
  act(() => fake.emit('GlobalBindingsChanged', null));
  expect(await screen.findByText(/Showing previously loaded/)).toBeVisible();
  expect(screen.getByText('DB_TOKEN')).toBeVisible();
  expect(screen.queryByText('Unpaired')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Add Binding' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Open menu' })).toBeNull();
  mockGlobalBindings(true, [], [saved]);
  await user.click(screen.getByRole('button', { name: 'Retry' }));
  expect(await screen.findByText('Saved')).toBeVisible();
  expect(screen.queryByText('DB_TOKEN')).toBeNull();
});
