import { Routes, Route, useParams } from 'react-router';
import { screen } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { RegistryOwnerKind, RegistryStatus, type RegistryConfigResponse } from '@/api/generated/api.types';
import { RegistryForm } from './form';
import { RegistryFormComponents } from './index';
import { useRegistryConfig } from '../queries';

vi.mock('@/lib/monaco', () => ({
  MonacoDiff: (props: { original: unknown; modified: unknown }) => (
    <pre data-testid="diff">{JSON.stringify(props)}</pre>
  ),
}));

const resource: RegistryConfigResponse = {
  id: 'registry-1',
  name: 'private-registry',
  registryHost: 'docker.io',
  status: RegistryStatus.Active,
  description: '',
  tags: [],
  capabilities: { canRead: true, canWrite: true, canExecute: true },
  authenticated: true,
  rowVersion: 1,
  configuration: { $type: 'DockerHub', nameSpace: 'operator' },
};

beforeEach(() =>
  server.use(
    http.get('*/api/v1/credentials', () =>
      HttpResponse.json({
        credentials: [
          {
            id: 'docker-id',
            name: 'docker-login',
            usage: 'Registry',
            method: 'DockerHub',
            destination: 'docker.io',
            canUse: true,
          },
        ],
        capabilities: { canWrite: true },
      }),
    ),
  ),
);
function RegistryConfigPage() {
  const { id } = useParams();
  const { data } = useRegistryConfig(id);
  const Config = RegistryFormComponents.EditForm!.Tabs[0].Content;
  return data ? <Config resource={data.data} /> : null;
}

it('updates destination hints and examples when the provider or GitHub owner type changes', async () => {
  server.use(http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })));
  const { user } = renderCitadel(<RegistryForm mode="add" />, { groups: { realtimeTransport: 'Disabled' } });
  const namespace = () => screen.getByRole('textbox', { name: 'Namespace' });
  const provider = screen.getByRole('combobox', { name: 'Provider' });

  expect(namespace()).toHaveAccessibleDescription(/Docker Hub username or organization/);
  expect(namespace()).toHaveAttribute('placeholder', 'acme');
  await user.click(provider);
  await user.click(screen.getByRole('option', { name: /GitHub/ }));
  expect(namespace()).toHaveAccessibleDescription(/owns the packages on ghcr.io/);
  expect(namespace()).toHaveAttribute('placeholder', 'acme-org');
  const owner = screen.getByRole('radiogroup', { name: 'Owner type' });
  expect(owner).toHaveAccessibleDescription(/User for a personal account/);
  await user.click(screen.getByRole('radio', { name: 'User' }));
  expect(namespace()).toHaveAttribute('placeholder', 'alex-dev');
  expect(namespace()).toHaveValue('');

  await user.click(provider);
  await user.click(screen.getByRole('option', { name: /Custom/ }));
  expect(screen.getByRole('textbox', { name: 'Registry host' })).toHaveAccessibleDescription(
    /hostname and optional port/,
  );
  expect(namespace()).toHaveAccessibleDescription(/leave blank/);
  expect(namespace()).toHaveAttribute('placeholder', 'team/platform');
  expect(screen.queryByRole('radiogroup', { name: 'Owner type' })).toBeNull();
});

it.each([
  ['DockerHub', RegistryStatus.Active],
  ['Custom', RegistryStatus.Active],
  ['GitHub', RegistryStatus.Disabled],
] as const)('creates a %s registry with the displayed status', async (provider, status) => {
  let payload: unknown;
  server.use(
    http.get('*/api/v1/tags', () => HttpResponse.json({ tags: [] })),
    http.post('*/api/v1/registries', async ({ request }) => {
      payload = await request.json();
      return HttpResponse.json(resource);
    }),
  );
  const { user } = renderCitadel(
    <Routes>
      <Route path="/registries/add" element={<RegistryForm mode="add" />} />
      <Route path="/registries/edit/:id" element={<span>Registry created</span>} />
    </Routes>,
    { groups: { realtimeTransport: 'Disabled' }, route: '/registries/add' },
  );

  await user.type(screen.getByPlaceholderText('my-registry'), 'test-registry');
  const selector = screen.getByRole('combobox', { name: 'Status' });
  if (status !== RegistryStatus.Active) {
    await user.click(selector);
    await user.click(screen.getByRole('option', { name: /Disabled/ }));
  }
  if (provider !== 'DockerHub') {
    await user.click(screen.getByRole('combobox', { name: 'Provider' }));
    await user.click(screen.getByRole('option', { name: provider === 'GitHub' ? /GitHub/ : /Custom/ }));
  }
  if (provider === 'Custom')
    await user.type(screen.getByPlaceholderText('registry.example.com:5000'), 'registry.example');
  else await user.type(screen.getByRole('textbox', { name: 'Namespace' }), 'example');
  await user.click(screen.getByLabelText('Credential'));
  if (provider === 'DockerHub') {
    expect(screen.queryByRole('option', { name: 'Use anonymous access' })).toBeNull();
    await user.click(await screen.findByText(/docker-login/));
  } else {
    await user.click(screen.getByRole('option', { name: 'Use anonymous access' }));
    expect(screen.getByLabelText('Credential')).toHaveTextContent('Anonymous');
  }
  expect(selector).toHaveTextContent(status);
  await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
  await screen.findByText('Registry created');
  expect(payload).toMatchObject({
    name: 'test-registry',
    status,
    configuration: { $type: provider },
    authentication:
      provider === 'DockerHub' ? { kind: 'Credential', credentialId: 'docker-id' } : { kind: 'Anonymous' },
  });
});

it.each<RegistryConfigResponse['configuration']>([
  { $type: 'DockerHub', nameSpace: 'operator' },
  { $type: 'GitHub', nameSpace: 'example', ownerKind: RegistryOwnerKind.User },
  { $type: 'Custom', nameSpace: 'operator' },
])('disables configuration controls for a read-only user (%j)', async (configuration) => {
  server.use(
    http.get('http://localhost/api/v1/registries/registry-1/_cfg', () =>
      HttpResponse.json({
        ...resource,
        configuration,
        capabilities: { canRead: true, canWrite: false, canExecute: false },
      }),
    ),
  );
  const { container } = renderCitadel(
    <Routes>
      <Route path="/registries/edit/:id" element={<RegistryConfigPage />} />
    </Routes>,
    { groups: { realtimeTransport: 'Disabled' }, route: '/registries/edit/registry-1' },
  );

  await screen.findByRole('combobox', { name: 'Status' });
  const controls = container.querySelectorAll(
    'fieldset input, fieldset [role="combobox"], fieldset [role="switch"], fieldset [role="radio"]',
  );
  expect(controls.length).toBeGreaterThan(2);
  for (const control of controls) expect(control).toBeDisabled();
  for (const save of screen.getAllByRole('button', { name: 'Save' })) expect(save).toBeDisabled();
  expect(screen.getByRole('combobox', { name: 'Jump to section' })).toBeEnabled();
});

it('requires explicit authentication when the destination changes', async () => {
  const { user } = renderCitadel(
    <Routes>
      <Route path="/registries/edit/:id" element={<RegistryForm mode="edit" resource={resource} />} />
    </Routes>,
    { groups: { realtimeTransport: 'Disabled' }, route: '/registries/edit/registry-1' },
  );
  expect(screen.queryByPlaceholderText(/leave unchanged/)).toBeNull();
  await user.type(screen.getByDisplayValue('operator'), '-updated');
  expect(screen.getByText('Choose authentication')).toBeVisible();
  expect(screen.queryByText('Existing credential')).toBeNull();
  expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeDisabled();
  await user.click(screen.getByLabelText('Credential'));
  await user.click(await screen.findByText(/docker-login/));
  expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeEnabled();
});

it('blocks a stale credential selection after a concurrent registry edit', async () => {
  const page = (rowVersion: number) => (
    <Routes>
      <Route
        path="/registries/edit/:id"
        element={<RegistryForm mode="edit" resource={{ ...resource, rowVersion }} />}
      />
    </Routes>
  );
  const { user, rerender } = renderCitadel(page(1), {
    groups: { realtimeTransport: 'Disabled' },
    route: '/registries/edit/registry-1',
  });
  await user.click(screen.getByLabelText('Credential'));
  await user.click(await screen.findByText(/docker-login/));
  expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeEnabled();
  rerender(page(2));
  expect(screen.getByText('Container Registry changed')).toBeInTheDocument();
  expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeDisabled();
});
