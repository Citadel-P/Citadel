import { act, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { Route, Routes } from 'react-router';
import { ServiceAccountFormComponents } from '@/features/access/service-accounts/form';
import { TeamFormComponents } from '@/features/access/teams/form';
import { UserFormComponents } from '@/features/access/users/form';
import { AlertRuleFormComponents } from '@/features/alerters/alert-rules/form';
import { BackupPolicyFormComponents } from '@/features/backup-policies/form';
import { BackupRepositoryFormComponents } from '@/features/backup-repositories/form';
import { BuildPoolFormComponents } from '@/features/build-pools/form';
import { BuildFormComponents } from '@/features/builds/form';
import { GitRepoFormComponents } from '@/features/git-repos/form';
import { OidcProviderFormComponents } from '@/features/oidc-providers/form';
import { RegistryFormComponents } from '@/features/registries/form';
import { ScriptFormComponents } from '@/features/scripts/form';
import { useMutate, useRead } from '@/lib/hooks';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { ResourceFormView } from './resource-form-view';
import { ResourceInfoView } from './resource-info';

vi.mock('@/components/custom/task-sheet', () => ({ default: () => null }));

it.each([
  ['Registry', 'registries', 'registries', '/r1/_cfg', RegistryFormComponents, ''],
  ['AlertRule', 'alert-rules', 'alertRules', '/r1/_cfg', AlertRuleFormComponents, ''],
  ['Team', 'access/teams', 'teams', '/r1', TeamFormComponents, ''],
  ['User', 'access/users', 'users', '/r1', UserFormComponents, ''],
  ['ServiceAccount', 'access/service-accounts', 'serviceAccounts', '/r1', ServiceAccountFormComponents, ''],
  ['GitRepository', 'git-repos', 'gitRepositories', '/r1', GitRepoFormComponents, ''],
  ['OidcProvider', 'oidc-providers', 'oidcProviders', '/r1', OidcProviderFormComponents, '/r1'],
  ['BackupPolicy', 'backup-policies', 'backupPolicies', '/r1', BackupPolicyFormComponents, '/r1'],
  ['BackupRepository', 'backup-repositories', 'backupRepositories', '/r1', BackupRepositoryFormComponents, '/r1'],
  ['BuildAgentPool', 'build-pools', 'buildAgentPools', '/r1', BuildPoolFormComponents, '/r1'],
  ['Build', 'builds', 'buildProjects', '/r1', BuildFormComponents, '/r1'],
  ['Script', 'scripts', 'scripts', '/r1', ScriptFormComponents, '/r1'],
] as const)(
  'leaves the %s editor without a follow-up read during or after removal',
  async (type, path, api, detail, form, deletePath) => {
    const resource = { id: 'r1', name: 'test', capabilities: { canWrite: true, canExecute: true, canRead: true } };
    let finish!: () => void;
    const read = vi.fn(() => HttpResponse.json(resource));
    const endpoint = '*/api/v1/' + api;
    server.use(
      http.get(endpoint + detail, read),
      http.delete(
        endpoint + deletePath,
        () =>
          new Promise<Response>((resolve) => {
            finish = () => resolve(new HttpResponse(null, { status: 204 }));
          }),
      ),
    );
    const editor = form.EditForm!;
    const { user, queryClient } = renderCitadel(
      <Routes>
        <Route
          path={'/' + path + '/edit/:id'}
          element={
            <ResourceFormView
              type={type}
              mode="edit"
              Components={{
                AddForm: {},
                EditForm: {
                  ...editor,
                  Header: { Indicator: () => null, ActionButtons: editor.Header.ActionButtons },
                  Tabs: [],
                },
              }}
            />
          }
        />
        <Route path={'/' + path} element={<span>Catalog</span>} />
      </Routes>,
      { route: '/' + path + '/edit/r1', groups: { realtimeTransport: 'Disabled' } },
    );
    const title = type === 'ServiceAccount' ? 'Archive' : 'Delete';
    await user.click(await screen.findByRole('button', { name: title }));
    const dialog = within(await screen.findByRole('dialog'));
    await user.type(dialog.getByRole('textbox'), resource.name);
    await user.click(dialog.getByRole('button', { name: title }));
    await waitFor(() => expect(finish).toBeDefined());
    await screen.findByText('Deleting…');
    await act(() => queryClient.invalidateQueries());
    finish();
    await screen.findByText('Catalog');
    expect(read).toHaveBeenCalledOnce();
  },
);

it.each([
  ['Secret', 'secrets', 'getSwarmSecret', 'deleteSwarmSecrets'],
  ['Config', 'configs', 'getSwarmConfig', 'deleteSwarmConfigs'],
  ['Service', 'services', 'getSwarmService', 'deleteSwarmInventoryServices'],
] as const)('leaves the Swarm %s detail without waiting for a live snapshot', async (type, path, get, operation) => {
  const root = '*/api/v1/platforms/p1/swarm/' + path;
  const read = vi.fn(() => HttpResponse.json({ id: 's1', name: 'demo' }));
  server.use(
    http.get(root + '/s1', read),
    http.delete(root, () => new HttpResponse(null, { status: 204 })),
  );
  function Actions() {
    const remove = useMutate(operation);
    return <button onClick={() => remove.mutate({ platformId: 'p1', data: { ids: ['s1'] } })}>Remove</button>;
  }
  const { user } = renderCitadel(
    <Routes>
      <Route
        path="/platforms/:platformId/:type/:resourceId"
        element={
          <ResourceInfoView
            type={type}
            Components={{
              Header: { Icon: () => null, ActionButtons: Actions },
              useData(platformId, resourceId) {
                const { data, isLoading } = useRead(get, { platformId, resourceId });
                return { resource: data?.data, isLoading };
              },
            }}
          />
        }
      />
      <Route path={'/platforms/p1/' + path} element={<span>Inventory</span>} />
    </Routes>,
    { route: '/platforms/p1/' + path + '/s1' },
  );
  await user.click(await screen.findByRole('button', { name: 'Remove' }));
  await screen.findByText('Inventory');
  expect(read).toHaveBeenCalledOnce();
});
