import { screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { type DeploymentView, WebhookAuthScheme, WebhookProvider } from '@/api/generated/api.types';
import { createManagedSwarmService } from '@/test/factories/resources';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { UploadedEnvironmentBindingsTab } from './uploaded-environment';

const file = { path: 'demo.enc.env', revision: 'r1' };
const options = { groups: { realtimeTransport: 'Disabled' as const } };
const review = vi.fn();
const patch = vi.fn();

function deployment(bound = false) {
  return {
    id: 'web',
    platformId: 'p',
    rowVersion: 4,
    capabilities: { canWrite: true, canViewResourceBindings: true },
    spec: { sops: { ...file, ...(bound && { credentialId: 'age', materialRevision: 42 }) } },
  } as DeploymentView;
}

beforeEach(() => {
  review.mockClear();
  patch.mockClear();
  server.use(
    http.get('*/api/v1/resourceBindings/Deployment/web', () =>
      HttpResponse.json({ entries: [], effectiveEntries: [] }),
    ),
    http.get('*/api/v1/resourceBindings/secrets', () => HttpResponse.json({ capabilities: {}, secrets: [] })),
    http.get('*/api/v1/profile', () => HttpResponse.json({ id: 'person', authentication: { isSharedAccount: false } })),
    http.get('*/api/v1/instance/tools/sops', () => HttpResponse.json({ ready: true, revision: 'tool' })),
    http.get('*/api/v1/credentials', () =>
      HttpResponse.json({
        credentials: ['age', 'legacy', 'scoped'].map((id) => ({
          id,
          name: id + '-key',
          usage: 'Sops',
          method: 'SopsAge',
          destination: id === 'age' ? '' : id === 'legacy' ? 'web:p' : 'swarmService:p',
          canUse: true,
          materialRevision: 42,
          tags: [],
        })),
        capabilities: { canWrite: false },
      }),
    ),
    http.post('*/api/v1/deployments/web/sops', async ({ request }) => {
      review(await request.json());
      return HttpResponse.json({ names: ['APP_MODE', 'APP_MESSAGE'], materialRevision: 42 });
    }),
    http.patch('*/api/v1/deployments/web', async ({ request }) => {
      patch(await request.json());
      return HttpResponse.json(deployment(true));
    }),
  );
});

it('shows a busy picker immediately and loads credentials alongside the SOPS check', async () => {
  let finishTool!: () => void;
  let finishList!: () => void;
  const tool = new Promise<void>((resolve) => (finishTool = resolve));
  const list = new Promise<void>((resolve) => (finishList = resolve));
  const requested = vi.fn();
  server.use(
    http.get('*/api/v1/instance/tools/sops', async () => {
      await tool;
      return HttpResponse.json({ ready: true, revision: 'tool' });
    }),
    http.get('*/api/v1/credentials', async () => {
      requested();
      await list;
      return HttpResponse.json({ credentials: [], capabilities: { canWrite: true } });
    }),
  );
  const { user } = renderCitadel(<UploadedEnvironmentBindingsTab resource={deployment()} />, options);
  await user.click((await screen.findAllByRole('button', { name: 'Add Binding' }))[0]);
  await user.click(await screen.findByRole('menuitem', { name: 'Encrypted environment file (SOPS)' }));
  const picker = screen.getByRole('combobox', { name: 'Credential', busy: true });
  try {
    expect(picker).toBeDisabled();
    expect(picker).toHaveTextContent('Checking SOPS…');
    await waitFor(() => expect(requested).toHaveBeenCalledOnce());
    finishTool();
    await waitFor(() => expect(picker).toHaveTextContent('Loading credentials…'));
    expect(picker).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Add binding' })).toBeDisabled();
    finishList();
    await waitFor(() => expect(picker).toBeEnabled());
    expect(picker).toHaveTextContent('Choose an age credential');
    expect(picker).toHaveAttribute('aria-busy', 'false');
    await user.click(picker);
    expect(await screen.findByRole('option', { name: 'Import age key' })).toBeVisible();
    expect(review).not.toHaveBeenCalled();
  } finally {
    finishTool();
    finishList();
  }
});

it.each(['Deployment', 'SwarmService'])(
  'tests the saved %s file on selection and preserves the remaining settings',
  async (scope) => {
    const service = createManagedSwarmService({
      id: 'web',
      platformId: 'p',
      rowVersion: 4,
      capabilities: {
        canRead: true,
        canWrite: true,
        canViewResourceBindings: true,
        canExecute: false,
        canApply: false,
        canViewLogs: false,
        canInspect: false,
      },
      spec: {
        image: { $type: 'External', registryId: 'reg', imageTag: 'nginx' },
        replicas: 3,
        environment: ['PORT=8080'],
        webhook: {
          enabled: true,
          hasSecret: true,
          authScheme: WebhookAuthScheme.GitHubHmacSha256,
          provider: WebhookProvider.GitHub,
        },
        configFiles: [{ path: 'app.conf', target: '/app.conf', content: 'v1' }],
        sops: file,
      },
    });
    if (scope === 'SwarmService') {
      server.use(
        http.get('*/api/v1/resourceBindings/SwarmService/web', () =>
          HttpResponse.json({ entries: [], effectiveEntries: [] }),
        ),
        http.post('*/api/v1/swarmServices/web/sops', async ({ request }) => {
          review(await request.json());
          return HttpResponse.json({ names: ['APP_MODE', 'APP_MESSAGE'], materialRevision: 42 });
        }),
        http.patch('*/api/v1/swarmServices/web', async ({ request }) => {
          patch(await request.json());
          return HttpResponse.json(service);
        }),
      );
    }
    const resource = scope === 'SwarmService' ? service : deployment();
    const { user } = renderCitadel(<UploadedEnvironmentBindingsTab resource={resource} />, options);
    await user.click((await screen.findAllByRole('button', { name: 'Add Binding' }))[0]);
    await user.click(await screen.findByRole('menuitem', { name: 'Encrypted environment file (SOPS)' }));
    const submit = screen.getByRole('button', { name: 'Add binding' });
    expect(submit).toBeDisabled();
    await user.click(await screen.findByRole('combobox', { name: 'Credential' }));
    const key = await screen.findByRole('option', { name: /age-key/ });
    expect(screen.queryByText('legacy-key')).toBeNull();
    expect(screen.queryByText('scoped-key')).toBeNull();
    expect(review).not.toHaveBeenCalled();
    await user.click(key);
    await waitFor(() => expect(submit).toBeEnabled());
    expect(review).toHaveBeenCalledExactlyOnceWith({ rowVersion: 4, credentialId: 'age' });
    expect(screen.getByText('Verified · 2 keys')).toBeVisible();
    expect(patch).not.toHaveBeenCalled();
    await user.click(submit);
    await waitFor(() =>
      expect(patch).toHaveBeenCalledExactlyOnceWith({
        rowVersion: 4,
        spec: {
          ...resource.spec,
          configFiles: undefined,
          sops: { ...file, credentialId: 'age', materialRevision: 42 },
        },
      }),
    );
    expect(patch.mock.calls[0][0].spec).not.toHaveProperty('configFiles');
  },
);

it('disconnects without reading the SOPS tool or testing the file again', async () => {
  const unavailable = vi.fn(() => HttpResponse.error());
  server.use(http.get('*/api/v1/instance/tools/sops', unavailable));
  const { user } = renderCitadel(<UploadedEnvironmentBindingsTab resource={deployment(true)} />, options);
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Remove binding' }));
  const dialog = await screen.findByRole('dialog', { name: 'Remove SOPS binding?' });
  await user.click(within(dialog).getByRole('button', { name: 'Remove binding' }));
  await waitFor(() =>
    expect(patch).toHaveBeenCalledExactlyOnceWith({
      rowVersion: 4,
      spec: { sops: { ...file, credentialId: null, materialRevision: null } },
    }),
  );
  expect(unavailable).not.toHaveBeenCalled();
  expect(review).not.toHaveBeenCalled();
});

it('closes a pending review when the Deployment revision changes', async () => {
  const resource = deployment(true);
  const { user, rerender } = renderCitadel(<UploadedEnvironmentBindingsTab resource={resource} />, options);
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Test access' }));
  expect(await screen.findByText('Verified · 2 keys')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Save changes' })).toBeNull();
  rerender(<UploadedEnvironmentBindingsTab resource={{ ...resource, rowVersion: 5 }} />);
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(review).toHaveBeenCalledOnce();
  expect(patch).not.toHaveBeenCalled();
});

it('keeps SOPS unavailable to shared accounts even when they can write ordinary bindings', async () => {
  server.use(
    http.get('*/api/v1/profile', () => HttpResponse.json({ id: 'shared', authentication: { isSharedAccount: true } })),
  );
  const { user } = renderCitadel(<UploadedEnvironmentBindingsTab resource={deployment(true)} />, options);
  expect(await screen.findByText('Restricted file')).toBeVisible();
  await user.click((await screen.findAllByRole('button', { name: 'Add Binding' }))[0]);
  expect(await screen.findByRole('menuitem', { name: /Variable/ })).toBeVisible();
  expect(screen.queryByRole('menuitem', { name: /SOPS/ })).toBeNull();
  expect(screen.queryByText(file.path)).toBeNull();
  expect(review).not.toHaveBeenCalled();
});

it('requires a new successful test when a credential rotates', async () => {
  const resource = deployment(true);
  resource.spec.sops!.materialRevision = 41;
  const { user } = renderCitadel(<UploadedEnvironmentBindingsTab resource={resource} />, options);
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Test access' }));
  const save = await screen.findByRole('button', { name: 'Save changes' });
  await waitFor(() => expect(save).toBeEnabled());
  expect(review).toHaveBeenCalledExactlyOnceWith({ rowVersion: 4, credentialId: 'age' });
  expect(patch).not.toHaveBeenCalled();
  await user.click(save);
  await waitFor(() =>
    expect(patch).toHaveBeenCalledExactlyOnceWith({
      rowVersion: 4,
      spec: { sops: { ...file, credentialId: 'age', materialRevision: 42 } },
    }),
  );
});

it('offers the shared Tools setup instead of allowing an unverified key', async () => {
  server.use(http.get('*/api/v1/instance/tools/sops', () => HttpResponse.json({ ready: false, canManage: true })));
  const { user } = renderCitadel(<UploadedEnvironmentBindingsTab resource={deployment()} />, options);
  await user.click((await screen.findAllByRole('button', { name: 'Add Binding' }))[0]);
  await user.click(await screen.findByRole('menuitem', { name: 'Encrypted environment file (SOPS)' }));
  expect(await screen.findByRole('button', { name: 'Set up SOPS' })).toBeVisible();
  expect(screen.getByRole('button', { name: 'Add binding' })).toBeDisabled();
  expect(review).not.toHaveBeenCalled();
  expect(patch).not.toHaveBeenCalled();
});

it('rejects a stale test result and allows a fresh test before saving', async () => {
  server.use(
    http.post('*/api/v1/deployments/web/sops', () => HttpResponse.json({ names: ['STALE'], materialRevision: 41 }), {
      once: true,
    }),
  );
  const { user } = renderCitadel(<UploadedEnvironmentBindingsTab resource={deployment()} />, options);
  await user.click((await screen.findAllByRole('button', { name: 'Add Binding' }))[0]);
  await user.click(await screen.findByRole('menuitem', { name: 'Encrypted environment file (SOPS)' }));
  await user.click(await screen.findByRole('combobox', { name: 'Credential' }));
  await user.click(await screen.findByRole('option', { name: /age-key/ }));
  expect(await screen.findByText(/credential changed/i)).toBeVisible();
  expect(screen.queryByText(/Verified/)).toBeNull();
  const add = screen.getByRole('button', { name: 'Add binding' });
  expect(add).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Test access' }));
  expect(await screen.findByText('Verified · 2 keys')).toBeVisible();
  expect(add).toBeEnabled();
  expect(patch).not.toHaveBeenCalled();
});
