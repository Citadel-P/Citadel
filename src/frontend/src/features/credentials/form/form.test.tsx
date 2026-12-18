import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { CredentialMethod, type AuthorizedCredentialView } from '@/api/generated/api.types';
import { CredentialForm } from './form';
import { Overview, Usage } from './details';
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
  const { rerender } = renderCitadel(<CredentialForm mode="replace" resource={resource} />);
  expect(screen.getByLabelText('Access token')).toBeInTheDocument();
  rerender(
    <>
      <Overview resource={{ ...resource, canReplace: false }} />
      <Usage resource={resource} />
    </>,
  );
  expect(await screen.findByRole('link', { name: 'project' })).toHaveAttribute('href', '/git-repos/edit/repo');
  expect(screen.queryByLabelText('Access token')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Test read access' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Replace credential material' })).toBeNull();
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
  renderCitadel(<Usage resource={{ ...resource, usage: 'Registry', method: CredentialMethod.GitHub }} />);
  expect(await screen.findByRole('link', { name: 'disabled' })).toBeVisible();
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

it('keeps unsaved metadata on its original version until reload', async () => {
  const { user, rerender } = renderCitadel(<CredentialForm mode="edit" resource={resource} />);
  await user.type(screen.getByDisplayValue(resource.name), '-local');
  rerender(<CredentialForm mode="edit" resource={{ ...resource, name: 'changed-elsewhere', rowVersion: 8 }} />);
  expect(screen.getByDisplayValue('git-login-local')).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Reload credential' }));
  expect(screen.getByDisplayValue('changed-elsewhere')).toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Save' })).toBeEnabled();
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

it('retries standalone creation privately after a failed request', async () => {
  const created = vi.fn();
  let attempts = 0;
  server.use(
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })),
    http.post('*/api/v1/credentials', () =>
      ++attempts === 1 ? new HttpResponse(null, { status: 409 }) : HttpResponse.json(resource),
    ),
  );
  const { user, queryClient } = renderCitadel(<CredentialForm mode="add" onCreated={created} />);
  expect(screen.getByRole('heading', { name: 'Credential details' })).toBeVisible();
  await user.type(screen.getByLabelText('Name'), 'git-login');
  await user.type(screen.getByLabelText('Destination'), resource.destination);
  await user.type(screen.getByLabelText('Access token'), 'retry-sentinel');
  const submit = screen.getByRole('button', { name: 'Create credential' });
  await user.click(submit);
  await waitFor(() => expect(submit).toBeEnabled());
  expect(attempts).toBe(1);
  expect(created).not.toHaveBeenCalled();
  expect(screen.getByLabelText('Access token')).toHaveValue('retry-sentinel');
  await user.click(submit);
  await waitFor(() => expect(created).toHaveBeenCalledOnce());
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
