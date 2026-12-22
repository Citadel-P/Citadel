import { Route, Routes } from 'react-router';
import { screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { GitRepositorySyncMode, type GitRepositoryConfigResponse } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { GitRepoForm } from './form';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({ value, readOnly }: { value: string; readOnly: boolean }) => (
    <textarea aria-label="Saved commands" value={value} readOnly={readOnly} />
  ),
  MonacoToArrayEditor: ({ value, onChange }: { value?: string[]; onChange: (value: string[]) => void }) => (
    <textarea
      aria-label="Commands"
      value={(value ?? []).join('\n')}
      onChange={(event) => onChange(event.target.value.split('\n').filter(Boolean))}
    />
  ),
  MonacoDiff: () => null,
}));

it('tracks the active repository section as focus moves and keeps the URL hint accessible', async () => {
  server.use(
    http.get('*/api/v1/credentials', () => HttpResponse.json({ credentials: [], capabilities: { canWrite: true } })),
  );
  const { user } = renderCitadel(<GitRepoForm mode="add" />, {
    groups: { realtimeTransport: 'Disabled' },
    route: '/git-repos/add',
  });
  const details = screen.getByRole('link', { name: 'Details' });
  const repository = screen.getByRole('link', { name: 'Git Repository' });
  const url = screen.getByRole('textbox', { name: 'Repository URL' });
  expect(url).toHaveAccessibleDescription('Enter the clone URL or a path relative to the credential’s Git host.');
  await user.click(url);
  expect(repository).toHaveAttribute('aria-current', 'location');
  await user.click(screen.getByRole('textbox', { name: 'Name' }));
  expect(details).toHaveAttribute('aria-current', 'location');
  expect(repository).not.toHaveAttribute('aria-current');
});

it('blocks pasted Git URL tokens and requires a credential when moving anonymous HTTPS to SSH', async () => {
  const resource = {
    id: 'repo-1',
    name: 'source',
    url: 'https://example.test/app.git',
    defaultBranch: 'main',
    authenticated: false,
    rowVersion: 1,
    syncMode: GitRepositorySyncMode.Manual,
  };
  server.use(
    http.get('*/api/v1/gitRepositories/repo-1/_cfg', () => HttpResponse.json(resource)),
    http.get('*/api/v1/credentials', () => HttpResponse.json({ credentials: [], capabilities: { canWrite: true } })),
  );
  const { user } = renderCitadel(
    <Routes>
      <Route path="/git-repos/edit/:id" element={<GitRepoForm mode="edit" />} />
    </Routes>,
    { groups: { realtimeTransport: 'Disabled' }, route: '/git-repos/edit/repo-1' },
  );
  const field = await screen.findByDisplayValue(resource.url);
  const save = screen.getAllByRole('button', { name: 'Save' })[0];
  await user.clear(field);
  await user.paste('https://token-sentinel@example.test/app.git');
  expect(screen.getByText(/Remove the embedded login/)).toBeVisible();
  expect(save).toBeDisabled();
  expect(JSON.stringify([localStorage, sessionStorage])).not.toContain('token-sentinel');
  await user.clear(field);
  await user.paste('git@example.test:team/app.git');
  expect(screen.getByText('Choose authentication')).toBeVisible();
  expect(screen.queryByText('Anonymous')).toBeNull();
  expect(save).toBeDisabled();
});

it.each([false, true])('honors write permission for hook controls (disabled=%s)', async (disabled) => {
  const resource: GitRepositoryConfigResponse = {
    id: 'repo-1',
    name: 'source',
    description: null,
    url: 'https://example.test/app.git',
    defaultBranch: 'main',
    credentialId: null,
    authenticated: true,
    rowVersion: 1,
    tags: [],
    webhook: null,
    syncMode: GitRepositorySyncMode.Manual,
    syncIntervalMinutes: null,
    onClone: { path: 'setup', commands: ['echo clone'] },
    onPull: { path: 'scripts', commands: ['echo pull'] },
  };
  let payload: any;
  server.use(
    http.get('http://localhost/api/v1/gitRepositories/repo-1/_cfg', () => HttpResponse.json(resource)),
    http.get('http://localhost/api/v1/credentials', () => HttpResponse.json({ credentials: [], capabilities: {} })),
    http.patch('http://localhost/api/v1/gitRepositories/repo-1', async ({ request }) => {
      payload = await request.json();
      return HttpResponse.json({});
    }),
  );
  const { user } = renderCitadel(
    <Routes>
      <Route path="/git-repos/edit/:id" element={<GitRepoForm mode="edit" disabled={disabled} />} />
    </Routes>,
    { groups: { realtimeTransport: 'Disabled' }, route: '/git-repos/edit/repo-1' },
  );
  await screen.findByDisplayValue('setup');
  if (disabled) {
    expect(screen.getByDisplayValue('setup')).toBeDisabled();
    expect(screen.getByDisplayValue('scripts')).toBeDisabled();
    expect(screen.getByDisplayValue('echo clone')).toHaveAttribute('readonly');
    expect(screen.getByDisplayValue('echo pull')).toHaveAttribute('readonly');
    return;
  }
  expect(screen.getByDisplayValue('setup')).toBeEnabled();
  expect(screen.getByDisplayValue('scripts')).toBeEnabled();
  expect(screen.getByDisplayValue('echo clone')).not.toHaveAttribute('readonly');
  expect(screen.getByDisplayValue('echo pull')).not.toHaveAttribute('readonly');
  await user.clear(screen.getByRole('textbox', { name: 'Default Branch' }));
  await user.type(screen.getByRole('textbox', { name: 'Default Branch' }), 'release');
  const save = screen.getAllByRole('button', { name: 'Save' })[0];
  await waitFor(() => expect(save).toBeEnabled());
  await user.click(save);
  await waitFor(() => expect(payload?.defaultBranch).toBe('release'));
  expect(payload).toEqual({ defaultBranch: 'release', rowVersion: 1 });
  const cloneCommands = screen.getByDisplayValue('echo clone');
  await user.clear(cloneCommands);
  await user.type(cloneCommands, 'echo updated');
  const pullPath = screen.getByDisplayValue('scripts');
  await user.clear(pullPath);
  await user.type(pullPath, 'tools');
  await waitFor(() => expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeEnabled());
  await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
  await waitFor(() => expect(payload?.onClone).toEqual({ path: 'setup', commands: ['echo updated'] }));
  expect(payload.onPull).toEqual({ path: 'tools', commands: ['echo pull'] });
});
