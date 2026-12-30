import { toast } from 'sonner';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { act, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { ResourceFormView } from '@/pages/resource-form-view';
import { renderCitadel, renderCitadelRoutes } from '@/test/render-citadel';
import { server } from '@/test/server';
import { scopedDraftKey } from '@/lib/form-drafts';
import { CredentialMethod, RegistryKind, type AuthorizedCredentialView } from '@/api/generated/api.types';
import { CredentialForm } from './form';
import { CredentialFormComponents } from './index';
import { CredentialPicker, gitDestination } from '../picker';

const resource: AuthorizedCredentialView = {
  id: 'login-1',
  name: 'git-login',
  usage: 'Git',
  method: CredentialMethod.Token,
  destination: 'https://git.example.test',
  configured: true,
  createdAt: '2026-01-01T00:00:00Z',
  updatedAt: '2026-01-01T00:00:00Z',
  createdByActorId: 'owner',
  rowVersion: 7,
  materialRevision: 3,
  tags: [],
  visibleUses: 1,
  canUse: true,
  canReplace: true,
  capabilities: { canRead: true, canWrite: true, canExecute: true },
};

beforeEach(() => {
  server.use(
    http.get('*/api/v1/instance/tools/sops', () => HttpResponse.json({ ready: false, canManage: true })),
    http.get('*/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('*/api/v1/credentials/login-1/usage', () => HttpResponse.json([])),
    http.get('*/api/v1/credentials/login-1/_cfg', () => HttpResponse.json(resource)),
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })),
  );
});

function renderCredentialPage(connection?: FakeRealtimeConnection) {
  return renderCitadelRoutes(
    [
      {
        path: '/credentials/edit/:id',
        element: <ResourceFormView type="Credential" mode="edit" Components={CredentialFormComponents} />,
      },
    ],
    {
      route: '/credentials/edit/login-1',
      groups: connection
        ? { connectionFactory: () => connection, startConnection: (hub) => hub.start() }
        : { realtimeTransport: 'Disabled' },
    },
  );
}

it('refreshes linked resources when a consumer drops the last use without changing the credential version', async () => {
  const connection = new FakeRealtimeConnection();
  let attached = true;
  const config = vi.fn(() => HttpResponse.json(resource));
  const usage = vi.fn(() =>
    HttpResponse.json(
      attached ? [{ id: 'shop', name: 'Shop', resourceType: 'Stack', secretNames: ['DB_PASSWORD'] }] : [],
    ),
  );
  server.use(
    http.get('*/api/v1/credentials/login-1/usage', usage),
    http.get('*/api/v1/credentials/login-1/_cfg', config),
  );
  renderCredentialPage(connection);
  await waitFor(() => expect(connection.invoke).toHaveBeenCalledWith('JoinGroup', 'credentials'));
  expect(await screen.findByText('DB_PASSWORD')).toBeVisible();
  expect(screen.getByText('1 visible')).toBeVisible();
  attached = false;
  act(() => connection.emit('CredentialInfoUpdated', { ...resource, id: 'other', visibleUses: 0 }, 'update'));
  act(() => connection.emit('CredentialInfoUpdated', { ...resource, visibleUses: 0 }, 'update'));
  expect(await screen.findByText('No linked resources are visible to you.')).toBeVisible();
  expect(screen.getByText('0 visible')).toBeVisible();
  expect(config).toHaveBeenCalledOnce();
  expect(usage).toHaveBeenCalledTimes(2);
});

it('links each consumer once and copies only the selected Citadel secret name', async () => {
  const links = [
    ['Stack', 'Shop', '/stacks/edit/0#bindings'],
    ['Deployment', 'Website', '/deployments/edit/1#bindings'],
    ['SwarmService', 'Worker', '/swarm-services/edit/2#bindings'],
    ['Build', 'Build API', '/builds/edit/3#config'],
    ['BackupRepository', 'Snapshots', '/backup-repositories/edit/4#config'],
    ['Global', 'Global bindings', '/bindings'],
  ];
  server.use(
    http.get('*/api/v1/credentials/login-1/usage', () =>
      HttpResponse.json(
        links.map(([resourceType, name], index) => ({
          id: String(index),
          resourceType,
          name,
          secretNames: index === 0 ? ['API_TOKEN', 'DB_PASSWORD'] : ['API_TOKEN'],
          canWrite: false,
          supportsReadCheck: false,
        })),
      ),
    ),
  );
  const { user } = renderCitadel(
    <CredentialForm
      mode="edit"
      resource={{ ...resource, usage: 'SecretProvider', method: CredentialMethod.Doppler, visibleUses: links.length }}
    />,
  );
  const list = within(await screen.findByRole('list', { name: 'Linked resources' }));
  expect(list.getAllByRole('link')).toHaveLength(links.length);
  for (const [, name, href] of links) expect(list.getByRole('link', { name })).toHaveAttribute('href', href);
  expect(list.queryByRole('button', { name: 'Test read access' })).toBeNull();
  const secrets = within(list.getByRole('list', { name: 'Secrets used by Shop' }));
  expect(secrets.getByText('API_TOKEN')).toBeVisible();
  await user.click(secrets.getByRole('button', { name: 'Copy secret name DB_PASSWORD' }));
  expect(await navigator.clipboard.readText()).toBe('DB_PASSWORD');
});

it('opens Config with independent actions and no duplicate metadata fields or save bar', async () => {
  server.use(http.get('*/api/v1/credentials/login-1/_cfg', () => HttpResponse.json({ ...resource, visibleUses: 0 })));
  renderCredentialPage();
  const first = (await screen.findAllByRole('tab'))[0];
  expect(first).toHaveAccessibleName('Config');
  expect(first).toHaveAttribute('aria-selected', 'true');
  expect(screen.queryByText('Credential details')).toBeNull();
  expect(screen.queryByRole('textbox')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Save' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Preview Changes' })).toBeNull();
  expect(screen.getAllByRole('tab')).toHaveLength(2);
  expect(screen.getByRole('tab', { name: 'Activities' })).toBeVisible();
  const nav = within(screen.getByRole('navigation', { name: 'Form sections' }));
  expect(nav.getAllByRole('link')).toHaveLength(2);
  for (const name of ['Authentication', 'Linked resources']) {
    expect(nav.getByRole('link', { name })).toBeInTheDocument();
  }
  const summary = within(screen.getByLabelText('Credential details'));
  expect(summary.getByText('Git Repository')).toBeVisible();
  expect(summary.getByText('Access token')).toBeVisible();
  expect(summary.getByText(resource.destination)).toBeVisible();
  expect(summary.getAllByRole('term')).toHaveLength(3);
  expect(within(screen.getByRole('tabpanel')).queryByText(resource.destination)).toBeNull();
  expect(screen.getByText('Revision 3')).toBeVisible();
  expect(screen.getByText('Created')).toBeVisible();
  expect(screen.getByText('Updated')).toBeVisible();
  expect(screen.getByText('0 visible')).toBeVisible();
  expect(await screen.findByText('No linked resources are visible to you.')).toBeVisible();
  expect(screen.queryByRole('list', { name: 'Your permissions' })).toBeNull();
  expect(screen.getByRole('button', { name: 'Replace credential material' })).toBeVisible();
});

it.each([
  {
    method: CredentialMethod.Infisical,
    scope: { project: '87d43def-8c56-47ad-af59-ee76964467f4', environment: 'dev' },
    labels: ['Project ID', 'Environment'],
  },
  {
    method: CredentialMethod.Doppler,
    scope: { project: 'payments', config: 'prod' },
    labels: ['Project', 'Config'],
  },
  { method: CredentialMethod.VaultKvV2, scope: { mountPath: 'secret' }, labels: ['Mount path'] },
])(
  'shows the saved $method scope in the header and keeps login actions in Config',
  async ({ method, scope, labels }) => {
    const credential = { ...resource, usage: 'SecretProvider', method, destination: 'https://provider.test', ...scope };
    server.use(http.get('*/api/v1/credentials/login-1/_cfg', () => HttpResponse.json(credential)));
    const { user } = renderCredentialPage();
    const summary = within(await screen.findByLabelText('Credential details'));
    expect(summary.getByText('Secret Provider')).toBeVisible();
    expect(summary.getAllByRole('term').map((term) => term.textContent)).toEqual([
      'Resource type',
      'Method',
      'Destination',
      ...labels,
    ]);
    for (const value of Object.values(scope)) expect(summary.getByText(value)).toBeVisible();
    await user.click(screen.getByRole('button', { name: 'Collapse resource header' }));
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Replace credential material' })).toBeVisible();
  },
);

it('uses the saved version for rotation and clears the local secret without caching it', async () => {
  let payload: unknown;
  const onClose = vi.fn();
  server.use(
    http.post('*/api/v1/credentials/login-1/replace', async ({ request }) => {
      payload = await request.json();
      return HttpResponse.json({ ...resource, rowVersion: 8, materialRevision: 4 });
    }),
  );
  const { user, queryClient } = renderCitadel(<CredentialForm mode="replace" resource={resource} onClose={onClose} />);
  const field = screen.getByLabelText('Access token');
  expect(field).toHaveValue('');
  await user.type(field, 'replacement-sentinel');
  await user.click(screen.getByRole('button', { name: 'Replace credential material' }));
  await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
  expect(payload).toEqual({ rowVersion: 7, material: { secret: 'replacement-sentinel' } });
  expect(field).toHaveValue('');
  expect(queryClient.getMutationCache().getAll()).toHaveLength(0);
  expect(
    JSON.stringify(
      queryClient
        .getQueryCache()
        .getAll()
        .map((q) => q.state),
    ),
  ).not.toContain('replacement-sentinel');
});

it('removes material controls on access loss and requires target write for tests', async () => {
  server.use(
    http.get('*/api/v1/credentials/login-1/usage', () =>
      HttpResponse.json([
        { id: 'repo', name: 'project', resourceType: 'GitRepository', canWrite: false, supportsReadCheck: true },
      ]),
    ),
  );
  const { user, rerender } = renderCitadel(<CredentialForm mode="edit" resource={resource} />);
  await user.click(screen.getByRole('button', { name: 'Replace credential material' }));
  expect(screen.getByLabelText('Access token')).toBeInTheDocument();
  rerender(<CredentialForm mode="edit" resource={{ ...resource, canReplace: false }} />);
  expect(await screen.findByRole('link', { name: 'project' })).toHaveAttribute('href', '/git-repos/edit/repo');
  expect(screen.getByText('Git Repository')).toBeVisible();
  expect(screen.queryByLabelText('Access token')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Test read access' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Replace credential material' })).toBeNull();
});

it('lets a credential reader with Use test a writable target independently of metadata edits', async () => {
  let payload: unknown;
  server.use(
    http.get('*/api/v1/credentials/login-1/usage', () =>
      HttpResponse.json([
        { id: 'repo', name: 'project', resourceType: 'GitRepository', canWrite: true, supportsReadCheck: true },
      ]),
    ),
    http.post('*/api/v1/credentials/login-1/test', async ({ request }) => {
      payload = await request.json();
      return new HttpResponse(null, { status: 204 });
    }),
  );
  const reader = {
    ...resource,
    canReplace: false,
    capabilities: { ...resource.capabilities, canWrite: false, canExecute: false },
  };
  const { user, rerender } = renderCitadel(<CredentialForm mode="edit" resource={reader} disabled />);
  expect(screen.queryByRole('button', { name: 'Replace credential material' })).toBeNull();
  const check = await screen.findByRole('button', { name: 'Test read access' });
  expect(check).toHaveAccessibleDescription('project');
  await user.click(check);
  await waitFor(() => expect(payload).toEqual({ targetId: 'repo' }));
  rerender(<CredentialForm mode="edit" resource={{ ...reader, canUse: false }} disabled />);
  expect(screen.queryByRole('button', { name: 'Test read access' })).toBeNull();
  expect(screen.getByRole('link', { name: 'project' })).toBeVisible();
});

it('retries a failed linked resource read without losing unsaved changes', async () => {
  server.use(
    http.get('*/api/v1/credentials/login-1/usage', () => new HttpResponse(null, { status: 403 }), { once: true }),
  );
  const { user } = renderCredentialPage();
  await user.click(await screen.findByRole('button', { name: 'Edit name' }));
  await user.type(screen.getByPlaceholderText('Name'), '-local');
  await user.click(await screen.findByRole('button', { name: 'Retry' }));
  expect(await screen.findByText('No linked resources are visible to you.')).toBeVisible();
  expect(screen.getByPlaceholderText('Name')).toHaveValue('git-login-local');
});

it('lists disabled registries without offering an unavailable read check', async () => {
  server.use(
    http.get('*/api/v1/credentials/login-1/usage', () =>
      HttpResponse.json([
        { id: 'disabled', name: 'disabled', resourceType: 'Registry', canWrite: true, supportsReadCheck: false },
        { id: 'active', name: 'active', resourceType: 'Registry', canWrite: true, supportsReadCheck: true },
      ]),
    ),
  );
  renderCitadel(
    <CredentialForm mode="edit" resource={{ ...resource, usage: 'Registry', method: CredentialMethod.GitHub }} />,
  );
  expect(await screen.findByRole('link', { name: 'disabled' })).toHaveAttribute('href', '/registries/edit/disabled');
  expect(screen.getAllByText('Container Registry')).toHaveLength(2);
  expect(screen.getAllByRole('button', { name: 'Test read access' })).toHaveLength(1);
});

it.each([false, true])('saves an inline credential and respects Use (canUse=%s)', async (canUse) => {
  const change = vi.fn();
  let created = false;
  let reads = 0;
  server.use(
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })),
    http.get('*/api/v1/credentials', () => {
      reads++;
      return HttpResponse.json({
        credentials: created ? [{ ...resource, canUse }] : [],
        capabilities: resource.capabilities,
      });
    }),
    http.post('*/api/v1/credentials', () => {
      created = true;
      return HttpResponse.json(resource);
    }),
  );
  const { user } = renderCitadel(
    <CredentialPicker usage="Git" target="https://git.example.test/project" onChange={change} />,
    { groups: { realtimeTransport: 'Disabled' } },
  );
  await user.click(await screen.findByRole('button', { name: 'Create credential' }));
  await user.type(screen.getByLabelText('Name'), 'git-login');
  await user.type(screen.getByLabelText('Access token'), 'fixture-sentinel');
  await user.click(screen.getByRole('button', { name: 'Create credential' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(created).toBe(true);
  expect(reads).toBe(2);
  if (canUse) expect(change).toHaveBeenCalledWith({ kind: 'Credential', credentialId: resource.id });
  else expect(change).not.toHaveBeenCalled();
});

it.each([
  ['git@Git.EXAMPLE.test:team/project', 'ssh://git.example.test'],
  ['ssh://git@example.test:22/team/project', 'ssh://example.test'],
  ['https://Git.example.test:8443/a/b', 'https://git.example.test:8443'],
  ['team/project', ''],
])('identifies the credential destination for %s', (url, expected) => {
  expect(gitDestination(url)).toBe(expected);
});

it('saves only the edited header field and uses the new version for the next edit', async () => {
  let saved = resource;
  const patches: unknown[] = [];
  server.use(
    http.get('*/api/v1/credentials/login-1/_cfg', () => HttpResponse.json(saved)),
    http.patch('*/api/v1/credentials/login-1', async ({ request }) => {
      const patch = (await request.json()) as { name?: string; description?: string };
      patches.push(patch);
      saved = { ...saved, ...patch, rowVersion: saved.rowVersion + 1 };
      return HttpResponse.json(saved);
    }),
  );
  const { user } = renderCredentialPage();
  await user.click(await screen.findByRole('button', { name: 'Edit name' }));
  const name = screen.getByPlaceholderText('Name');
  await user.clear(name);
  await user.type(name, 'f{Enter}');
  expect(screen.getByText('Use 3 to 64 letters, digits, hyphens or underscores.')).toBeVisible();
  expect(patches).toHaveLength(0);
  await user.type(name, 'oo{Enter}');
  expect(await screen.findByRole('button', { name: 'foo' })).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Edit description' }));
  const description = screen.getByLabelText('Description');
  await user.click(description);
  await user.paste('x'.repeat(601));
  expect(screen.getByText('Use up to 600 characters.')).toBeVisible();
  await user.clear(description);
  await user.type(description, '**Build pipeline**');
  await user.click(screen.getByRole('button', { name: 'Save' }));
  await waitFor(() => expect(screen.queryByLabelText('Description')).toBeNull());
  expect(screen.getByText('Build pipeline').tagName).toBe('STRONG');
  expect(patches).toEqual([
    { name: 'foo', rowVersion: 7 },
    { description: '**Build pipeline**', rowVersion: 8 },
  ]);
});

it('preserves the draft on conflict and blocks a stale retry until the editor is reopened', async () => {
  let saved = resource;
  const patches: unknown[] = [];
  server.use(
    http.get('*/api/v1/credentials/login-1/_cfg', () => HttpResponse.json(saved)),
    http.patch('*/api/v1/credentials/login-1', async ({ request }) => {
      patches.push(await request.json());
      saved = { ...resource, name: 'changed-elsewhere', rowVersion: 8 };
      return new HttpResponse(null, { status: 409 });
    }),
  );
  const { user } = renderCredentialPage();
  await user.click(await screen.findByRole('button', { name: 'Edit name' }));
  const input = screen.getByPlaceholderText('Name');
  await user.type(input, '-local{Enter}');
  expect(await screen.findByText(/This resource changed/)).toBeVisible();
  expect(input).toHaveValue('git-login-local');
  await user.keyboard('{Enter}');
  expect(patches).toEqual([{ name: 'git-login-local', rowVersion: 7 }]);
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(screen.getByRole('button', { name: 'changed-elsewhere' })).toBeVisible();
});

it('keeps the header read-only without Write', async () => {
  server.use(
    http.get('*/api/v1/credentials/login-1/_cfg', () =>
      HttpResponse.json({
        ...resource,
        canReplace: false,
        capabilities: { ...resource.capabilities, canWrite: false, canExecute: false },
      }),
    ),
  );
  renderCredentialPage();
  expect(await screen.findByText(resource.name)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Edit name' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Edit description' })).toBeNull();
});

it('stops offering a selected login when Use is revoked during an edit', async () => {
  const connection = new FakeRealtimeConnection();
  const read = vi.fn(() => HttpResponse.json({ credentials: [resource], capabilities: {} }));
  server.use(http.get('*/api/v1/credentials', read));
  renderCitadel(
    <CredentialPicker
      usage="Git"
      target="https://git.example.test/project"
      value={{ kind: 'Credential', credentialId: resource.id }}
      onChange={vi.fn()}
    />,
    {
      groups: { connectionFactory: () => connection, startConnection: (hub) => hub.start() },
    },
  );
  await waitFor(() => expect(connection.invoke).toHaveBeenCalledWith('JoinGroup', 'credentials'));
  expect(await screen.findByText(resource.destination)).toBeVisible();
  act(() => connection.emit('CredentialInfoUpdated', { ...resource, canUse: false }, 'update'));
  expect(await screen.findByText(/This selection is unavailable/)).toBeVisible();
  expect(read).toHaveBeenCalledOnce();
});

it('cancels inline creation without changing a restricted association or retaining the secret', async () => {
  const change = vi.fn();
  server.use(
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })),
    http.get('*/api/v1/credentials', () => HttpResponse.json({ credentials: [], capabilities: resource.capabilities })),
  );
  const { user } = renderCitadel(
    <CredentialPicker
      usage="Git"
      target="https://git.example.test/project"
      existing={{ authenticated: true }}
      onChange={change}
    />,
    { groups: { realtimeTransport: 'Disabled' } },
  );
  await user.click(await screen.findByRole('button', { name: 'Create credential' }));
  await user.type(screen.getByLabelText('Access token'), 'cancel-sentinel');
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(screen.getByText('Existing credential')).toBeVisible();
  expect(change).not.toHaveBeenCalled();
  await user.click(screen.getByRole('button', { name: 'Create credential' }));
  expect(screen.getByLabelText('Access token')).toHaveValue('');
});

it.each([false, true])('keeps the description draft when closing Markdown help (inline=%s)', async (inline) => {
  server.use(
    http.get('*/api/v1/credentials', () => HttpResponse.json({ credentials: [], capabilities: resource.capabilities })),
  );
  const { user } = renderCitadel(
    inline ? (
      <CredentialPicker usage="Git" target="https://git.example.test/project" onChange={vi.fn()} />
    ) : (
      <CredentialForm mode="add" />
    ),
    { groups: { realtimeTransport: 'Disabled' } },
  );
  if (inline) {
    await user.click(await screen.findByRole('button', { name: 'Create credential' }));
    await user.click(screen.getByText('Description and tags'));
  }
  const description = screen.getByRole('textbox', { name: 'Description' });
  await user.type(description, '**Release** reader');
  await user.click(screen.getByRole('button', { name: 'Markdown formatting help' }));
  expect(screen.getByRole('dialog', { name: 'Markdown formatting' })).toBeVisible();
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('dialog', { name: 'Markdown formatting' })).toBeNull();
  expect(description).toBeVisible();
  expect(description).toHaveValue('**Release** reader');
});

it('disables both Create Credential buttons for invalid credentials on the resource page', async () => {
  const { user } = renderCitadel(
    <ResourceFormView type="Credential" mode="add" Components={CredentialFormComponents} />,
  );
  await user.type(screen.getByLabelText('Name'), 'f');
  expect(screen.getByText('Enter a valid credential name.')).toBeVisible();
  const buttons = screen.getAllByRole('button', { name: 'Create Credential' });
  expect(buttons).toHaveLength(2);
  for (const button of buttons) expect(button).toBeDisabled();
  expect(screen.queryByRole('button', { name: 'Review errors' })).toBeNull();
});

const draftAuth = { accessToken: `header.${btoa(JSON.stringify({ sub: 'credential-author' }))}.signature` };
const draftKey = scopedDraftKey('credential:new', draftAuth.accessToken, 'http://localhost')!;

it('restores Infisical settings after reload and requires a fresh login', async () => {
  const renderForm = () => renderCitadel(<CredentialForm mode="add" />, { auth: draftAuth });
  const { user, unmount } = renderForm();
  await user.type(screen.getByLabelText('Name'), 'payments');
  await user.type(screen.getByLabelText('Description'), 'API login');
  await user.click(screen.getByRole('combobox', { name: 'Resource type' }));
  await user.click(screen.getByRole('option', { name: /Secret Provider/ }));
  await user.click(screen.getByRole('combobox', { name: 'Method' }));
  await user.click(screen.getByRole('option', { name: 'Infisical' }));
  await user.type(screen.getByLabelText('Destination'), 'https://identity.test');
  await user.type(screen.getByLabelText('Project ID'), 'payments-id');
  await user.type(screen.getByLabelText('Environment slug'), 'dev');
  await user.type(screen.getByLabelText('Client ID'), 'client-sentinel');
  await user.type(screen.getByLabelText('Client secret'), 'secret-sentinel');
  expect(screen.getByRole('button', { name: 'Test connection' })).toBeEnabled();
  const stored = localStorage.getItem(draftKey)!;
  expect(stored).not.toContain('sentinel');
  expect(stored).not.toContain('loginReady');
  unmount();

  const restored = renderForm();
  expect(await screen.findByText(/Restored your settings/)).toBeVisible();
  expect(screen.getByLabelText('Name')).toHaveValue('payments');
  expect(screen.getByLabelText('Description')).toHaveValue('API login');
  expect(screen.getByLabelText('Destination')).toHaveValue('https://identity.test');
  expect(screen.getByLabelText('Project ID')).toHaveValue('payments-id');
  expect(screen.getByLabelText('Environment slug')).toHaveValue('dev');
  expect(screen.getByLabelText('Client ID')).toHaveValue('');
  expect(screen.getByLabelText('Client secret')).toHaveValue('');
  expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
  expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeDisabled();
  await restored.user.click(screen.getByRole('button', { name: 'Discard draft' }));
  expect(localStorage.getItem(draftKey)).toBeNull();
  expect(screen.getByLabelText('Name')).toHaveValue('');
  expect(screen.getByLabelText('Access token')).toHaveValue('');
});

it('excludes embedded logins and requires HTTP confirmation again after reload', async () => {
  const renderForm = () => renderCitadel(<CredentialForm mode="add" />, { auth: draftAuth });
  const { user, unmount } = renderForm();
  const destination = screen.getByLabelText('Destination');
  await user.type(destination, 'https://private-sentinel@host.test');
  expect(localStorage.getItem(draftKey)).toBeNull();
  await user.clear(destination);
  await user.type(destination, 'http://git.test');
  await user.click(screen.getByRole('checkbox', { name: /HTTP sends credentials/ }));
  expect(JSON.parse(localStorage.getItem(draftKey)!).update).toEqual({ destination: 'http://git.test' });
  unmount();

  const restored = renderForm();
  expect(await screen.findByRole('checkbox', { name: /HTTP sends credentials/ })).not.toBeChecked();
  await restored.user.type(screen.getByLabelText('Access token'), 'new-secret');
  await restored.user.click(screen.getByRole('button', { name: 'Discard draft' }));
  expect(screen.getByLabelText('Access token')).toHaveValue('');
});

it('retries standalone creation privately after a failed request', async () => {
  const created = vi.fn();
  let attempts = 0;
  server.use(
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })),
    http.post('*/api/v1/credentials', () =>
      ++attempts === 1 ? new HttpResponse(null, { status: 409 }) : HttpResponse.json(resource),
    ),
  );
  const { user, queryClient } = renderCitadel(<CredentialForm mode="add" onCreated={created} />, { auth: draftAuth });
  expect(screen.getByRole('heading', { name: 'Credential details' })).toBeVisible();
  await user.type(screen.getByLabelText('Name'), 'git-login');
  await user.type(screen.getByLabelText('Destination'), resource.destination);
  await user.type(screen.getByLabelText('Access token'), 'retry-sentinel');
  const submit = screen.getAllByRole('button', { name: 'Save' })[0];
  await user.click(submit);
  await waitFor(() => expect(submit).toBeEnabled());
  expect(attempts).toBe(1);
  expect(created).not.toHaveBeenCalled();
  expect(localStorage.getItem(draftKey)).toContain('git-login');
  expect(localStorage.getItem(draftKey)).not.toContain('retry-sentinel');
  expect(screen.getByLabelText('Access token')).toHaveValue('retry-sentinel');
  await user.click(submit);
  await waitFor(() => expect(created).toHaveBeenCalledOnce());
  await waitFor(() => expect(localStorage.getItem(draftKey)).toBeNull());
  expect(screen.getByLabelText('Access token')).toHaveValue('');
  expect(queryClient.getMutationCache().getAll()).toHaveLength(0);
  expect(
    JSON.stringify(
      queryClient
        .getQueryCache()
        .getAll()
        .map((q) => q.state),
    ),
  ).not.toContain('retry-sentinel');
  expect(JSON.stringify([localStorage, sessionStorage])).not.toContain('retry-sentinel');
});

it.each(['Git', 'Registry'] as const)(
  'shows decorative icons in the %s method menu and selected value',
  async (usage) => {
    const { user } = renderCitadel(<CredentialForm mode="add" usage={usage} />);
    const trigger = screen.getByRole('combobox', { name: 'Method' });
    await user.click(trigger);
    const options = screen.getAllByRole('option');
    for (const option of options) {
      expect(option.querySelector('svg[aria-hidden="true"]')).toBeInTheDocument();
    }
    await user.click(options[1]);
    expect(trigger.querySelector('[data-slot="select-value"] svg[aria-hidden="true"]')).toBeInTheDocument();
  },
);

it('resets login material when changing method and keeps registry hosts tied to the provider', async () => {
  server.use(http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })));
  const { user } = renderCitadel(<CredentialForm mode="add" />);
  const choose = async (label: string, option: string) => {
    await user.click(screen.getByRole('combobox', { name: label }));
    await user.click(screen.getByRole('option', { name: option }));
  };
  await user.type(screen.getByLabelText('Access token'), 'test-token');
  await choose('Method', 'Username and password');
  expect(screen.getByLabelText('Password')).toHaveValue('');
  await choose('Method', 'SSH private key');
  const key = screen.getByLabelText('SSH private key');
  expect(key).toHaveValue('');
  expect(key).toHaveAttribute(
    'placeholder',
    '-----BEGIN OPENSSH PRIVATE KEY-----\n...\n-----END OPENSSH PRIVATE KEY-----',
  );
  expect(key).toHaveAccessibleDescription(/unencrypted private key/);
  await user.type(screen.getByLabelText('Login username'), 'git');
  await choose('Resource type', 'Container Registry');
  expect(screen.getByLabelText('Destination')).toHaveValue('docker.io');
  expect(screen.getByLabelText('Destination')).toHaveAttribute('readonly');
  expect(screen.getByLabelText('Login username')).toHaveValue('');
  expect(screen.getByLabelText('Login username')).toHaveAccessibleDescription(/Docker ID/);
  expect(screen.getByLabelText('Personal access token (PAT)')).toHaveValue('');
  expect(screen.getByLabelText('Personal access token (PAT)')).toHaveAccessibleDescription(
    /read access for pulls and write access for pushes/,
  );
  const guide = screen.getByRole('link', { name: /official Docker Hub guide/ });
  expect(guide).toHaveAttribute('href', 'https://docs.docker.com/security/for-developers/access-tokens/');
  expect(guide).toHaveAttribute('target', '_blank');
  await choose('Method', 'GitHub Container Registry');
  expect(screen.queryByRole('link', { name: /official Docker Hub guide/ })).toBeNull();
  expect(screen.getByLabelText('Destination')).toHaveValue('ghcr.io');
  const token = screen.getByLabelText('Personal access token (classic)');
  expect(token).toHaveAccessibleDescription(/read:packages.*write:packages/);
  expect(screen.getByRole('link', { name: /GitHub documentation/ })).toHaveAttribute(
    'href',
    'https://docs.github.com/en/packages/working-with-a-github-packages-registry/working-with-the-container-registry#authenticating-with-a-personal-access-token-classic',
  );
  await user.type(token, 'github-sentinel');
  await choose('Method', 'Custom registry');
  expect(screen.getByLabelText('Destination')).toHaveValue('');
  expect(screen.getByLabelText('Destination')).not.toHaveAttribute('readonly');
  expect(screen.getByLabelText('Password or access token')).toHaveValue('');
  expect(screen.queryByText(/read:packages/)).toBeNull();
  expect(screen.queryByRole('link', { name: /GitHub documentation/ })).toBeNull();
});

it('shows GitHub package scopes in the inline registry and replacement dialogs', async () => {
  server.use(
    http.get('*/api/v1/credentials', () => HttpResponse.json({ credentials: [], capabilities: resource.capabilities })),
  );
  const { user, unmount } = renderCitadel(
    <CredentialPicker usage="Registry" provider={RegistryKind.GitHub} target="ghcr.io" onChange={vi.fn()} />,
    { groups: { realtimeTransport: 'Disabled' } },
  );
  await user.click(await screen.findByRole('button', { name: 'Create credential' }));
  const name = screen.getByRole('textbox', { name: 'Name' });
  expect(name).toBeRequired();
  expect(name).toHaveAccessibleDescription(/3 to 64 letters/);
  const token = () => screen.getByLabelText('Personal access token (classic)');
  const username = screen.getByLabelText('Login username');
  expect(username).toBeRequired();
  expect(username).toHaveAccessibleDescription(/account that created the token/);
  expect(token()).toHaveAccessibleDescription(/read:packages.*write:packages/);
  expect(token()).toHaveAttribute('type', 'password');
  expect(token()).toBeRequired();
  await user.type(name, 'github-login');
  await user.type(token(), 'github-sentinel');
  const submit = screen.getByRole('button', { name: 'Create credential' });
  expect(submit).toBeDisabled();
  await user.type(username, 'octocat');
  expect(submit).toBeEnabled();
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  unmount();
  server.use(
    http.get('*/api/v1/credentials/login-1/_cfg', () =>
      HttpResponse.json({ ...resource, method: CredentialMethod.GitHub, usage: 'Registry', destination: 'ghcr.io' }),
    ),
  );
  const page = renderCredentialPage();
  const summary = within(await screen.findByLabelText('Credential details'));
  expect(summary.getByText('Container Registry')).toBeVisible();
  expect(summary.getByText('GitHub Container Registry')).toBeVisible();
  expect(summary.getByText('ghcr.io')).toBeVisible();
  await page.user.click(screen.getByRole('button', { name: 'Replace credential material' }));
  expect(screen.getByLabelText('Login username')).toHaveAccessibleDescription(/account that created the token/);
  expect(token()).toHaveAccessibleDescription(/read:packages.*write:packages/);
  expect(token()).toHaveValue('');
});

it('requires explicit HTTP acknowledgement for the current destination', async () => {
  server.use(http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })));
  const { user } = renderCitadel(<CredentialForm mode="add" />);
  await user.type(screen.getByLabelText('Name'), 'git-login');
  await user.type(screen.getByLabelText('Destination'), 'http://git.example.test');
  await user.type(screen.getByLabelText('Access token'), 'test-token');
  const submit = screen.getAllByRole('button', { name: 'Save' })[0];
  expect(submit).toBeDisabled();
  await user.click(screen.getByRole('checkbox', { name: /HTTP sends credentials/ }));
  expect(submit).toBeEnabled();
  await user.type(screen.getByLabelText('Destination'), ':8080');
  expect(submit).toBeDisabled();
});

it('blocks replacement if the credential changes while the dialog is open', async () => {
  const { user, rerender } = renderCitadel(<CredentialForm mode="edit" resource={resource} />);
  await user.click(screen.getByRole('button', { name: 'Replace credential material' }));
  await user.type(screen.getByLabelText('Access token'), 'replacement');
  rerender(<CredentialForm mode="edit" resource={{ ...resource, rowVersion: 8 }} />);
  expect(screen.getByText('Credential changed')).toBeVisible();
  expect(screen.getByLabelText('Access token')).toBeDisabled();
  expect(screen.getByRole('button', { name: 'Replace credential material' })).toBeDisabled();
});

it('shows the saved login without reattaching it and accepts an explicit anonymous choice', async () => {
  const change = vi.fn();
  server.use(
    http.get('*/api/v1/credentials', () =>
      HttpResponse.json({ credentials: [resource], capabilities: { canWrite: false } }),
    ),
  );
  const props = {
    usage: 'Git' as const,
    target: resource.destination + '/team/project',
    existing: { authenticated: true, credentialId: resource.id },
    onChange: change,
  };
  const { user, rerender } = renderCitadel(<CredentialPicker {...props} />, {
    groups: { realtimeTransport: 'Disabled' },
  });
  const link = await screen.findByRole('link', { name: /View credential/ });
  expect(link).toHaveAttribute('href', '/credentials/edit/' + resource.id);
  expect(link).toHaveAttribute('target', '_blank');
  const picker = screen.getByRole('combobox', { name: 'Credential' });
  expect(picker).toHaveTextContent(resource.name);
  expect(screen.queryByRole('button', { name: 'Create credential' })).toBeNull();
  expect(change).not.toHaveBeenCalled();
  await user.click(picker);
  const anonymous = screen.getByRole('option', { name: 'Use anonymous access' });
  expect(anonymous.querySelector('svg')).toHaveClass('opacity-0');
  await user.click(anonymous);
  expect(change).toHaveBeenCalledExactlyOnceWith({ kind: 'Anonymous' });
  rerender(<CredentialPicker {...props} value={{ kind: 'Anonymous' }} />);
  expect(picker).toHaveTextContent('Anonymous');
  expect(screen.queryByRole('link', { name: /View credential/ })).toBeNull();
  await user.click(picker);
  expect(screen.getByRole('option', { name: 'Use anonymous access' }).querySelector('svg')).toHaveClass('opacity-100');
});

it('does not mark anonymous access as selected before a choice or for a hidden association', async () => {
  const change = vi.fn();
  server.use(http.get('*/api/v1/credentials', () => HttpResponse.json({ credentials: [], capabilities: {} })));
  const props = { usage: 'Git' as const, target: resource.destination + '/team/project', onChange: change };
  const { user, rerender } = renderCitadel(<CredentialPicker {...props} />, {
    groups: { realtimeTransport: 'Disabled' },
  });
  const picker = screen.getByLabelText('Credential');
  await user.click(picker);
  expect(screen.getByRole('option', { name: 'Use anonymous access' }).querySelector('svg')).toHaveClass('opacity-0');
  await user.keyboard('{Escape}');
  rerender(<CredentialPicker {...props} existing={{ authenticated: true }} />);
  expect(picker).toHaveTextContent('Existing credential');
  await user.click(picker);
  expect(screen.getByRole('option', { name: 'Use anonymous access' }).querySelector('svg')).toHaveClass('opacity-0');
  expect(change).not.toHaveBeenCalled();
});

it('keeps inline SSH creation scoped to the Git host and exposes optional metadata', async () => {
  server.use(
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })),
    http.get('*/api/v1/credentials', () => HttpResponse.json({ credentials: [], capabilities: resource.capabilities })),
  );
  const { user } = renderCitadel(
    <CredentialPicker usage="Git" target="git@host.test:team/project" onChange={vi.fn()} />,
    { groups: { realtimeTransport: 'Disabled' } },
  );
  await user.click(screen.getByLabelText('Credential'));
  expect(screen.queryByRole('option', { name: 'Use anonymous access' })).toBeNull();
  await user.keyboard('{Escape}');
  await user.click(await screen.findByRole('button', { name: 'Create credential' }));
  expect(screen.getByLabelText('SSH private key')).toBeVisible();
  expect(screen.queryByLabelText('Access token')).toBeNull();
  expect(screen.getByLabelText('Description')).not.toBeVisible();
  await user.click(screen.getByText('Description and tags'));
  expect(screen.getByLabelText('Description')).toBeVisible();
});

it('keeps optional credential details when collapsed and blocks an overlong description', async () => {
  const saved = vi.fn();
  server.use(
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [{ id: 'ops', name: 'Operations', color: '#2563eb' }] })),
    http.post('*/api/v1/credentials', async ({ request }) => {
      saved(await request.json());
      return HttpResponse.json(resource);
    }),
  );
  const { user } = renderCitadel(
    <CredentialForm mode="add" inline usage="SecretProvider" method={CredentialMethod.VaultKvV2} onCreated={vi.fn()} />,
  );
  await user.type(screen.getByLabelText('Name'), 'production-vault');
  await user.type(screen.getByLabelText('Destination'), 'https://vault.example.test');
  await user.type(screen.getByLabelText('Vault token'), 'fixture');
  const submit = screen.getByRole('button', { name: 'Create credential' });
  const summary = screen.getByText('Description and tags');
  expect(submit).toBeEnabled();
  await user.click(summary);
  const description = screen.getByLabelText('Description');
  await user.click(description);
  await user.paste('x'.repeat(601));
  expect(submit).toBeDisabled();
  expect(screen.getByRole('alert')).toHaveTextContent('Use up to 600 characters.');
  await user.clear(description);
  await user.type(description, 'For **production**');
  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  await user.click(await screen.findByRole('option', { name: 'Operations' }));
  await user.keyboard('{Escape}');
  await user.click(summary);
  expect(description).not.toBeVisible();
  await user.click(submit);
  await waitFor(() =>
    expect(saved).toHaveBeenCalledWith(expect.objectContaining({ description: 'For **production**', tagIds: ['ops'] })),
  );
});

it('defaults to Vault and probes a candidate without caching its token', async () => {
  const probe = vi.fn();
  server.use(
    http.post('*/api/v1/credentials/secret-provider/test', async ({ request }) => {
      probe(await request.json());
      return HttpResponse.json({ success: true, message: 'Token verified.' });
    }),
  );
  const { user, queryClient } = renderCitadel(<CredentialForm mode="add" />);
  await user.click(screen.getByRole('combobox', { name: 'Resource type' }));
  await user.click(screen.getByRole('option', { name: /Secret Provider/ }));
  expect(screen.getByRole('combobox', { name: 'Method' })).toHaveTextContent('Vault / OpenBao · KV v2');
  expect(screen.getByRole('textbox', { name: 'Mount path' })).toHaveValue('secret');
  await user.type(screen.getByPlaceholderText('https://vault.example.com'), 'https://vault.test');
  await user.type(screen.getByLabelText('Vault token'), 'private-sentinel');
  await user.click(screen.getByRole('button', { name: 'Test connection' }));
  await waitFor(() =>
    expect(probe).toHaveBeenCalledWith({
      kind: 'New',
      scope: { method: 'VaultKvV2', destination: 'https://vault.test', mountPath: 'secret' },
      material: { secret: 'private-sentinel' },
    }),
  );
  expect(
    JSON.stringify(
      queryClient
        .getMutationCache()
        .getAll()
        .map((m) => m.state.variables),
    ),
  ).not.toContain('private-sentinel');
});

it('requires acknowledgement before replacing a token on the same HTTP Vault endpoint', async () => {
  const vault: AuthorizedCredentialView = {
    ...resource,
    usage: 'SecretProvider',
    method: CredentialMethod.VaultKvV2,
    destination: 'http://vault.test',
    mountPath: 'secret',
  };
  const { user } = renderCitadel(<CredentialForm mode="replace" resource={vault} onClose={vi.fn()} />);
  await user.type(screen.getByLabelText('Vault token'), 'replacement');
  const save = screen.getByRole('button', { name: 'Replace credential material' });
  expect(save).toBeDisabled();
  await user.click(screen.getByRole('checkbox', { name: /HTTP sends credentials/ }));
  expect(save).toBeEnabled();
});

it('drops private fields and scope when switching the inline provider method', async () => {
  const { user } = renderCitadel(<CredentialForm mode="add" inline usage="SecretProvider" onCreated={vi.fn()} />);
  const choose = async (name: string) => {
    await user.click(screen.getByRole('combobox', { name: 'Method' }));
    expect(screen.queryByRole('option', { name: 'SOPS (age)' })).toBeNull();
    await user.click(screen.getByRole('option', { name }));
  };
  await choose('Infisical');
  await user.type(screen.getByLabelText('Project ID'), 'payments');
  await user.type(screen.getByLabelText('Environment slug'), 'prod');
  await user.type(screen.getByLabelText('Client ID'), 'fixture-identity');
  await user.type(screen.getByLabelText('Client secret'), 'fixture-secret');
  await choose('Doppler');
  expect(screen.getByLabelText('Project')).toHaveValue('');
  expect(screen.getByLabelText('Service Token')).toHaveValue('');
  expect(screen.queryByLabelText('Client ID')).toBeNull();
  expect(screen.getByLabelText('Destination')).toHaveValue('https://api.doppler.com');
  await choose('Infisical');
  expect(screen.getByLabelText('Client ID')).toHaveValue('');
  expect(screen.getByLabelText('Environment slug')).toHaveValue('');
});

it('shows an error when the provider rejects the login in a successful HTTP response', async () => {
  server.use(
    http.post('*/api/v1/credentials/secret-provider/test', () =>
      HttpResponse.json({ success: false, message: 'Authentication failed.' }),
    ),
  );
  const error = vi.spyOn(toast, 'error');
  try {
    const { user } = renderCitadel(
      <CredentialForm mode="add" usage="SecretProvider" method={CredentialMethod.Infisical} />,
    );
    await user.type(screen.getByPlaceholderText('https://app.infisical.com'), 'https://identity.test');
    await user.type(screen.getByLabelText('Project ID'), 'payments');
    await user.type(screen.getByLabelText('Environment slug'), 'prod');
    await user.type(screen.getByLabelText('Client ID'), 'fixture-identity');
    await user.type(screen.getByLabelText('Client secret'), 'invalid');
    await user.click(screen.getByRole('button', { name: 'Test connection' }));
    await waitFor(() => expect(error).toHaveBeenCalledWith('Authentication failed.'));
  } finally {
    error.mockRestore();
  }
});

it('never tests stored material while the Infisical replacement is partially filled', async () => {
  const credential: AuthorizedCredentialView = {
    ...resource,
    usage: 'SecretProvider',
    method: CredentialMethod.Infisical,
    destination: 'https://identity.test',
    project: 'payments',
    environment: 'prod',
  };
  const probe = vi.fn();
  server.use(
    http.post('*/api/v1/credentials/secret-provider/test', async ({ request }) => {
      probe(await request.json());
      return HttpResponse.json({ success: true, message: 'Verified.' });
    }),
  );
  const { user } = renderCitadel(<CredentialForm mode="replace" resource={credential} onClose={vi.fn()} />);
  const button = screen.getByRole('button', { name: 'Test connection' });
  const identity = screen.getByLabelText('Client ID');
  const secret = screen.getByLabelText('Client secret');
  expect(button).toBeEnabled();
  await user.type(identity, 'replacement');
  expect(button).toBeDisabled();
  await user.clear(identity);
  await user.type(secret, 'fixture');
  expect(button).toBeDisabled();
  await user.type(identity, 'replacement');
  await user.click(button);
  await waitFor(() =>
    expect(probe).toHaveBeenCalledWith({
      kind: 'Replacement',
      credentialId: credential.id,
      material: { username: 'replacement', secret: 'fixture' },
    }),
  );
  await waitFor(() => expect(button).toBeEnabled());
  await user.clear(identity);
  await user.clear(secret);
  await user.click(button);
  await waitFor(() => expect(probe).toHaveBeenLastCalledWith({ kind: 'Stored', credentialId: credential.id }));
});

it('discards late connection errors when credential access changes', async () => {
  const credential: AuthorizedCredentialView = {
    ...resource,
    usage: 'SecretProvider',
    method: CredentialMethod.Doppler,
    destination: 'https://api.doppler.com',
    project: 'payments',
    config: 'prod',
  };
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  const started = vi.fn();
  const error = vi.spyOn(toast, 'error');
  server.use(
    http.post('*/api/v1/credentials/secret-provider/test', async () => {
      started();
      await pending;
      return HttpResponse.json({ status: 403 }, { status: 403 });
    }),
  );
  const form = (canUse: boolean) => (
    <CredentialForm mode="replace" resource={{ ...credential, canUse }} onClose={vi.fn()} />
  );
  const { user, rerender } = renderCitadel(form(true));
  const test = screen.getByRole('button', { name: 'Test connection' });
  try {
    await user.click(test);
    await waitFor(() => expect(started).toHaveBeenCalledOnce());
    rerender(form(false));
    rerender(form(true));
    release();
    await waitFor(() => expect(test).toBeEnabled());
    expect(error).not.toHaveBeenCalled();
    await user.click(test);
    await waitFor(() => expect(error).toHaveBeenCalledOnce());
  } finally {
    release();
    error.mockRestore();
  }
});

it('lists SOPS only under Secret Provider and disables just that method until Core is ready', async () => {
  const { user } = renderCitadel(<CredentialForm mode="add" />);
  await user.click(screen.getByRole('combobox', { name: 'Resource type' }));
  expect(screen.queryByRole('option', { name: /SOPS|Stack/ })).toBeNull();
  await user.click(screen.getByRole('option', { name: 'Secret Provider' }));
  await user.click(screen.getByRole('combobox', { name: 'Method' }));
  const option = screen.getByRole('option', { name: 'SOPS (age)' });
  expect(await within(option).findByText(/Administration → Instance → Tools/)).toBeVisible();
  expect(option).toHaveAttribute('aria-disabled', 'true');
  await user.click(screen.getByRole('option', { name: 'Infisical' }));
  expect(screen.getByLabelText('Client ID')).toBeVisible();
  expect(screen.queryByLabelText('age identities')).toBeNull();
  expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeDisabled();
});

it('groups saved age keys with Secret Provider and keeps connection tests on the Stack', async () => {
  server.use(
    http.get('*/api/v1/credentials/login-1/_cfg', () =>
      HttpResponse.json({ ...resource, method: CredentialMethod.SopsAge, usage: 'Sops', destination: 'git:repo' }),
    ),
  );
  renderCredentialPage();
  const summary = within(await screen.findByLabelText('Credential details'));
  expect(summary.getByText('Secret Provider')).toBeVisible();
  expect(summary.getByText('SOPS (age)')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Test connection' })).toBeNull();
});

function renderAgeCredential() {
  const saved = vi.fn();
  server.use(
    http.get('*/api/v1/instance/tools/sops', () => HttpResponse.json({ ready: true, canManage: false })),
    http.post('*/api/v1/credentials', async ({ request }) => {
      saved(await request.json());
      return HttpResponse.json(resource);
    }),
  );
  const view = renderCitadel(<CredentialForm mode="add" onCreated={vi.fn()} />, { auth: draftAuth });
  const choose = async (label: string, option: string) => {
    await view.user.click(await screen.findByRole('combobox', { name: label }));
    const item = await screen.findByRole('option', { name: option });
    await waitFor(() => expect(item).not.toHaveAttribute('aria-disabled', 'true'));
    await view.user.click(item);
  };
  return { ...view, choose, saved };
}

it('keeps the active draft and clears private inputs when switching between Vault and SOPS', async () => {
  const info = vi.spyOn(toast, 'info');
  try {
    const { user, choose } = renderAgeCredential();
    await user.type(screen.getByLabelText('Name'), 'photos-age');
    const version = JSON.parse(localStorage.getItem(draftKey)!).version;
    await choose('Resource type', 'Secret Provider');
    await user.type(screen.getByLabelText('Destination'), 'https://vault.test');
    await user.type(screen.getByLabelText('Vault token'), 'vault-sentinel');
    await choose('Method', 'SOPS (age)');
    expect(screen.queryByRole('button', { name: 'Test connection' })).toBeNull();
    expect(screen.queryByLabelText('Vault token')).toBeNull();
    expect(screen.getByLabelText('age identities')).toHaveValue('');
    await user.type(screen.getByLabelText('age identities'), 'private-sentinel');
    expect(info).not.toHaveBeenCalled();
    expect(JSON.parse(localStorage.getItem(draftKey)!)).toMatchObject({ version, update: { name: 'photos-age' } });
    await choose('Method', 'Vault / OpenBao · KV v2');
    expect(screen.queryByLabelText('age identities')).toBeNull();
    expect(screen.getByLabelText('Vault token')).toHaveValue('');
    expect(screen.getByLabelText('Destination')).toHaveValue('');
    expect(screen.getByRole('button', { name: 'Test connection' })).toBeDisabled();
    await choose('Resource type', 'Git Repository');
    expect(info).not.toHaveBeenCalled();
    expect(JSON.parse(localStorage.getItem(draftKey)!)).toMatchObject({ version, update: { name: 'photos-age' } });
    expect(screen.queryByText(/Restored your settings/)).toBeNull();
  } finally {
    info.mockRestore();
  }
});

it('restores a SOPS credential draft without restoring its destination or key', async () => {
  const { user, choose, unmount } = renderAgeCredential();
  await user.type(screen.getByLabelText('Name'), 'photos-age');
  await choose('Resource type', 'Secret Provider');
  await choose('Method', 'SOPS (age)');
  await user.type(screen.getByLabelText('age identities'), 'private-sentinel');
  unmount();

  renderAgeCredential();
  expect(await screen.findByText(/Restored your settings/)).toBeVisible();
  expect(screen.getByLabelText('Name')).toHaveValue('photos-age');
  expect(screen.getByRole('combobox', { name: 'Resource type' })).toHaveTextContent('Secret Provider');
  expect(screen.getByRole('combobox', { name: 'Method' })).toHaveTextContent('SOPS (age)');
  expect(await screen.findByLabelText('age identities')).toHaveValue('');
  expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeDisabled();
});

it('requires a new identity after the SOPS field is removed and restored', async () => {
  const { user, choose, queryClient } = renderAgeCredential();
  await user.type(screen.getByLabelText('Name'), 'photos-age');
  await choose('Resource type', 'Secret Provider');
  await choose('Method', 'SOPS (age)');
  await user.type(screen.getByLabelText('age identities'), 'private-sentinel');
  const save = () => screen.getAllByRole('button', { name: 'Save' })[0];
  expect(save()).toBeEnabled();
  const availability = (ready: boolean) =>
    act(() => {
      queryClient.setQueriesData({ queryKey: ['getSopsAvailability'] }, { data: { ready } });
    });
  availability(false);
  await waitFor(() => expect(screen.queryByLabelText('age identities')).toBeNull());
  availability(true);
  expect(await screen.findByLabelText('age identities')).toHaveValue('');
  expect(save()).toBeDisabled();
});

it('cannot save a previous identity during a replacement upload or after a failed read', async () => {
  const { user, choose, container } = renderAgeCredential();
  await user.type(screen.getByLabelText('Name'), 'photos-age');
  await choose('Resource type', 'Secret Provider');
  await choose('Method', 'SOPS (age)');
  const field = screen.getByLabelText('age identities');
  await user.type(field, 'old-identity');
  const save = screen.getAllByRole('button', { name: 'Save' })[0];
  const upload = container.querySelector<HTMLInputElement>('input[type=file]')!;
  let finish!: (value: ArrayBuffer) => void;
  const pending = new Promise<ArrayBuffer>((resolve) => {
    finish = resolve;
  });
  const next = new File(['new-identity'], 'keys.txt');
  vi.spyOn(next, 'arrayBuffer').mockReturnValue(pending);
  await user.upload(upload, next);
  expect(save).toBeDisabled();
  await act(async () => finish(new TextEncoder().encode('new-identity').buffer));
  expect(field).toHaveValue('new-identity');
  expect(save).toBeEnabled();
  await user.upload(upload, new File([new Uint8Array([0xff])], 'invalid.txt'));
  expect(field).toHaveValue('');
  expect(save).toBeDisabled();
});

it('creates an age credential before any resource exists and keeps identities out of browser drafts', async () => {
  const { user, choose, saved } = renderAgeCredential();
  await user.type(screen.getByLabelText('Name'), 'photos-age');
  await choose('Resource type', 'Secret Provider');
  await choose('Method', 'SOPS (age)');
  expect(screen.queryByRole('combobox', { name: /Stack source|Git Repository|Platform/ })).toBeNull();
  expect(screen.queryByLabelText('Destination')).toBeNull();
  expect(screen.queryByText('Destination and access')).toBeNull();
  await user.type(screen.getByLabelText('age identities'), 'private-sentinel');
  const draft = localStorage.getItem(draftKey)!;
  expect(draft).toContain('photos-age');
  expect(draft).not.toContain('private-sentinel');
  await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
  await waitFor(() =>
    expect(saved).toHaveBeenCalledWith(
      expect.objectContaining({
        name: 'photos-age',
        method: 'SopsAge',
        destination: '',
        material: { secret: 'private-sentinel' },
      }),
    ),
  );
});

it('lists reusable keys alongside exact source matches and clears the tested revision on revocation', async () => {
  const connection = new FakeRealtimeConnection();
  const target = 'host:platform:daemon:14:3020';
  const credential = {
    ...resource,
    name: 'project-key',
    usage: 'Sops',
    method: CredentialMethod.SopsAge,
    destination: target,
  };
  const revision = vi.fn();
  server.use(
    http.get('*/api/v1/credentials', () =>
      HttpResponse.json({
        credentials: [
          credential,
          { ...credential, id: 'shared', name: 'reusable-key', destination: '' },
          { ...credential, id: 'other', name: 'other-project-key', destination: target + '0' },
          { ...credential, id: 'hidden', name: 'unusable-key', canUse: false },
          resource,
        ],
        capabilities: {},
      }),
    ),
  );
  const { user } = renderCitadel(
    <CredentialPicker
      usage="Sops"
      target={target}
      value={{ kind: 'Credential', credentialId: credential.id }}
      onChange={vi.fn()}
      onRevisionChange={revision}
    />,
    { groups: { connectionFactory: () => connection, startConnection: (hub) => hub.start() } },
  );
  await waitFor(() => expect(connection.invoke).toHaveBeenCalledWith('JoinGroup', 'credentials'));
  await waitFor(() => expect(revision).toHaveBeenLastCalledWith(3));
  await user.click(screen.getByRole('combobox', { name: 'Credential' }));
  expect(await screen.findAllByRole('option')).toHaveLength(2);
  expect(screen.getByRole('option', { name: /project-key/ })).toBeVisible();
  expect(screen.getByRole('option', { name: /reusable-key/ })).toBeVisible();
  await user.keyboard('{Escape}');
  act(() => connection.emit('CredentialInfoUpdated', { ...credential, materialRevision: 4 }, 'update'));
  await waitFor(() => expect(revision).toHaveBeenLastCalledWith(4));
  act(() => connection.emit('CredentialInfoUpdated', { ...credential, canUse: false }, 'update'));
  await waitFor(() => expect(revision).toHaveBeenLastCalledWith(undefined));
});

it('keeps the inline age key input unmounted when SOPS is unavailable', async () => {
  renderCitadel(
    <CredentialForm
      mode="add"
      inline
      usage="Sops"
      method={CredentialMethod.SopsAge}
      destination=""
      onClose={vi.fn()}
      onCreated={vi.fn()}
    />,
  );
  expect(await screen.findByText('Check SOPS availability')).toBeVisible();
  expect(screen.queryByLabelText('age identities')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Create credential' })).toBeNull();
});

it('checks SOPS before inline import and sends the complete keys file only on explicit save', async () => {
  const target = 'git:repo';
  const credential = {
    ...resource,
    name: 'repo-age',
    usage: 'Sops',
    method: CredentialMethod.SopsAge,
    destination: '',
  };
  const check = vi.fn(() => HttpResponse.json({ ready: true, state: 'Installed', revision: '1' }));
  const change = vi.fn();
  const saved = vi.fn();
  server.use(
    http.get('*/api/v1/instance/tools/sops', check),
    http.get('*/api/v1/credentials', () =>
      HttpResponse.json({
        credentials: saved.mock.calls.length ? [credential] : [],
        capabilities: resource.capabilities,
      }),
    ),
    http.post('*/api/v1/credentials', async ({ request }) => {
      saved(await request.json());
      return HttpResponse.json(credential);
    }),
  );
  const { user } = renderCitadel(<CredentialPicker usage="Sops" target={target} onChange={change} />, {
    groups: { realtimeTransport: 'Disabled' },
  });
  await user.click(await screen.findByRole('combobox', { name: 'Credential' }));
  await user.click(await screen.findByRole('option', { name: 'Import age key' }));
  const dialog = await screen.findByRole('dialog', { name: 'Import age credential' });
  await within(dialog).findByLabelText('age identities');
  expect(check).toHaveBeenCalledOnce();
  expect(within(dialog).queryByLabelText('Login username')).toBeNull();
  await user.type(within(dialog).getByLabelText('Name'), credential.name);
  const keys = '# test identities\nage-sentinel-one\nage-sentinel-two\n';
  const upload = dialog.querySelector<HTMLInputElement>('input[type=file]')!;
  await user.upload(upload, new File([keys], 'keys.txt', { type: 'text/plain' }));
  await waitFor(() => expect(within(dialog).getByLabelText('age identities')).toHaveValue(keys));
  expect(saved).not.toHaveBeenCalled();
  expect(JSON.stringify(localStorage)).not.toContain('age-sentinel-one');
  await user.click(within(dialog).getByRole('button', { name: 'Create credential' }));
  await waitFor(() => expect(change).toHaveBeenCalledWith({ kind: 'Credential', credentialId: credential.id }));
  expect(saved).toHaveBeenCalledWith(
    expect.objectContaining({ method: 'SopsAge', destination: '', material: { secret: keys } }),
  );
});

it('discards a late age import if the Stack source changes while saving', async () => {
  const credential = {
    ...resource,
    name: 'repo-age',
    usage: 'Sops',
    method: CredentialMethod.SopsAge,
    destination: '',
  };
  const change = vi.fn();
  const started = vi.fn();
  let resolve!: () => void;
  const pending = new Promise<void>((done) => {
    resolve = done;
  });
  const saved = vi.spyOn(toast, 'success');
  server.use(
    http.get('*/api/v1/instance/tools/sops', () =>
      HttpResponse.json({ ready: true, state: 'Installed', revision: '1' }),
    ),
    http.get('*/api/v1/credentials', () =>
      HttpResponse.json({
        credentials: started.mock.calls.length ? [credential] : [],
        capabilities: resource.capabilities,
      }),
    ),
    http.post('*/api/v1/credentials', async () => {
      started();
      await pending;
      return HttpResponse.json(credential);
    }),
  );
  const picker = (target: string) => <CredentialPicker usage="Sops" target={target} onChange={change} />;
  const { user, rerender } = renderCitadel(picker('git:repo'), {
    groups: { realtimeTransport: 'Disabled' },
  });
  try {
    await user.click(await screen.findByRole('combobox', { name: 'Credential' }));
    await user.click(await screen.findByRole('option', { name: 'Import age key' }));
    const dialog = await screen.findByRole('dialog', { name: 'Import age credential' });
    await user.type(await within(dialog).findByLabelText('Name'), credential.name);
    await user.type(within(dialog).getByLabelText('age identities'), 'fixture-key');
    await user.click(within(dialog).getByRole('button', { name: 'Create credential' }));
    await waitFor(() => expect(started).toHaveBeenCalledOnce());
    rerender(picker('git:other-repo'));
    expect(screen.queryByRole('dialog')).toBeNull();
    resolve();
    await waitFor(() => expect(saved).toHaveBeenCalledWith('Credential saved'));
    expect(change).not.toHaveBeenCalled();
  } finally {
    resolve();
    saved.mockRestore();
  }
});
