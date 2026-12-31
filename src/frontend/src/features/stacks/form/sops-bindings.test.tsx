import { screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import type { StackView, StackSopsReviewRequest } from '@/api/generated/api.types';
import { renderCitadel, renderCitadelRoutes } from '@/test/render-citadel';
import { server } from '@/test/server';
import { StackBindingsTab } from './sops-bindings';

const sops = {
  credentialId: 'old',
  files: [{ path: 'api.enc.env', useAs: 'api.env' }],
  approval: 'saved',
  materialRevision: 1,
};
const file = { path: 'api.enc.env', role: 'env_file', services: ['api'], encrypted: true, names: [], missing: false };
const commit = 'a'.repeat(40);
const stack = (source: string) =>
  ({
    id: 'test',
    rowVersion: 4,
    platformId: 'p',
    capabilities: { canWrite: true, canViewResourceBindings: true, canRevealPrivateEnvFiles: true },
    spec: {
      $type: source,
      sops,
      ...(source === 'Git' && { gitRepoId: 'repo', branch: 'main', composePaths: ['compose.yaml'] }),
      ...(source === 'WebEditor' && { composeFile: 'services: {}' }),
      ...(source === 'Host' && {
        host: { directory: '/srv/api', target: 'host-id', sopsFiles: sops.files },
        revision: 'previous',
      }),
    },
  }) as unknown as StackView;
const review = vi.fn();
const patch = vi.fn();
const readHost = vi.fn();
const options = { groups: { realtimeTransport: 'Disabled' as const } };

beforeEach(() => {
  review.mockClear();
  patch.mockClear();
  readHost.mockClear();
  server.use(
    http.get('*/api/v1/resourceBindings/Stack/test', () => HttpResponse.json({ entries: [], effectiveEntries: [] })),
    http.get('*/api/v1/resourceBindings/secrets', () => HttpResponse.json({ capabilities: {}, secrets: [] })),
    http.get('*/api/v1/profile', () =>
      HttpResponse.json({
        id: 'person',
        authentication: { isSharedAccount: false },
        authorization: { isAdministrator: true },
      }),
    ),
    http.get('*/api/v1/gitRepositories/repo/refs', () =>
      HttpResponse.json({ refs: [{ branch: 'main', resolvedCommitSha: commit }] }),
    ),
    http.get('*/api/v1/instance/tools/sops', () => HttpResponse.json({ ready: true, revision: 'tool' })),
    http.get('*/api/v1/credentials', () =>
      HttpResponse.json({
        credentials: ['old', 'new'].map((id) => ({
          id,
          name: id + '-key',
          usage: 'Sops',
          method: 'SopsAge',
          destination: '',
          canUse: true,
          materialRevision: 1,
          tags: [],
        })),
        capabilities: { canWrite: false },
      }),
    ),
    http.post('*/api/v1/platforms/p/host-stack-files', async ({ request }) => {
      readHost(await request.json());
      return HttpResponse.json({
        files: [{ ...file, present: true }],
        revision: 'disk',
        project: 'api',
        target: 'host-id',
      });
    }),
    http.post('*/api/v1/stacks/sops', async ({ request }) => {
      const input = (await request.json()) as StackSopsReviewRequest;
      await review(input);
      return HttpResponse.json({
        files: [file],
        revision: 'inputs',
        needsReview: !input.spec.sops?.approval,
        approval: input.test ? 'approved' : null,
      });
    }),
    http.patch('*/api/v1/stacks/test', async ({ request }) => {
      patch(await request.json());
      return HttpResponse.json({});
    }),
  );
});

it.each([
  ['Unavailable', 'Open Config to check'],
  ['Git', 'Compose Env Files'],
  ['WebEditor', 'Upload a SOPS-encrypted dotenv file'],
])('guides %s users to Config without reading files or testing a credential', async (source, hint) => {
  const resource = stack(source);
  if (source === 'Unavailable') resource.spec = null;
  else resource.spec!.sops = undefined;
  const { user, router } = renderCitadelRoutes(
    [{ path: '/stacks/edit/test', element: <StackBindingsTab resource={resource} /> }],
    { ...options, route: '/stacks/edit/test#bindings' },
  );
  const buttons = () => screen.getAllByRole('button', { name: 'Add Binding' });
  await waitFor(() => expect(buttons()).toHaveLength(2));
  for (const [index, button] of buttons().entries()) {
    await user.click(button);
    await user.click(await screen.findByRole('menuitem', { name: 'Encrypted environment file (SOPS)' }));
    const dialog = await screen.findByRole('dialog', { name: 'Add encrypted environment file' });
    expect(dialog).toHaveTextContent(hint);
    await user.click(
      index === 0
        ? within(dialog).getByRole('button', { name: 'Cancel' })
        : within(dialog).getByRole('link', { name: 'Go to Config' }),
    );
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(router.state.location.hash).toBe(index === 0 ? '#bindings' : '#config');
  }
  expect(review).not.toHaveBeenCalled();
  expect(readHost).not.toHaveBeenCalled();
  expect(patch).not.toHaveBeenCalled();
});

it('checks Host metadata on Add and guides users to Config for unused attachments', async () => {
  const resource = stack('Host');
  resource.spec!.sops = null;
  server.use(
    http.post('*/api/v1/platforms/p/host-stack-files', async ({ request }) => {
      readHost(await request.json());
      return HttpResponse.json({
        files: [
          { ...file, path: '.env', role: 'project', present: false, encrypted: false },
          { ...file, role: 'extra_env', present: true },
        ],
        revision: 'disk',
        project: 'api',
        target: 'host-id',
      });
    }),
  );
  const { user } = renderCitadel(<StackBindingsTab resource={resource} />, options);
  await user.click((await screen.findAllByRole('button', { name: 'Add Binding' }))[0]);
  expect(readHost).not.toHaveBeenCalled();
  await user.click(await screen.findByRole('menuitem', { name: 'Encrypted environment file (SOPS)' }));
  expect(await screen.findByRole('link', { name: 'Go to Config' })).toHaveAttribute('href', '/#config');
  expect(screen.getByRole('dialog')).toHaveTextContent('Project environment');
  expect(readHost).toHaveBeenCalledWith({ action: 'Read', stackId: 'test' });
  expect(review).not.toHaveBeenCalled();
  expect(patch).not.toHaveBeenCalled();
});

it('binds a newly encrypted Host .env directly from disk without a second Config save', async () => {
  const resource = stack('Host');
  resource.spec!.sops = null;
  const env = { ...file, path: '.env', role: 'project', present: true };
  server.use(
    http.post('*/api/v1/platforms/p/host-stack-files', () =>
      HttpResponse.json({
        files: [env, { ...env, role: 'env_file' }, { ...file, role: 'extra_env', present: true }],
        revision: 'disk',
        project: 'api',
        target: 'host-id',
      }),
    ),
    http.post('*/api/v1/stacks/sops', async ({ request }) => {
      const input = (await request.json()) as StackSopsReviewRequest;
      review(input);
      return HttpResponse.json({
        files: [{ ...env, role: 'both' }],
        revision: 'inputs',
        needsReview: true,
        approval: input.test ? 'approved' : null,
      });
    }),
  );
  const { user } = renderCitadel(<StackBindingsTab resource={resource} />, options);
  await user.click((await screen.findAllByRole('button', { name: 'Add Binding' }))[0]);
  await user.click(await screen.findByRole('menuitem', { name: 'Encrypted environment file (SOPS)' }));
  expect(await screen.findByText('.env')).toBeVisible();
  expect(screen.queryByText('api.enc.env')).toBeNull();
  await waitFor(() => expect(review).toHaveBeenCalledWith(expect.objectContaining({ test: false })));
  expect(review).toHaveBeenCalledTimes(1);
  expect(patch).not.toHaveBeenCalled();
  await user.click(await screen.findByRole('combobox', { name: 'Credential' }));
  await user.click(await screen.findByRole('option', { name: /new-key/ }));
  const submit = screen.getByRole('button', { name: 'Add binding' });
  await waitFor(() => expect(submit).toBeEnabled());
  expect(review).toHaveBeenLastCalledWith(expect.objectContaining({ test: true, revision: 'inputs' }));
  await user.click(submit);
  await waitFor(() =>
    expect(patch).toHaveBeenCalledWith({
      rowVersion: 4,
      spec: {
        $type: 'Host',
        revision: 'disk',
        sops: { files: [{ path: '.env' }], credentialId: 'new', approval: 'approved', materialRevision: 1 },
      },
    }),
  );
});

it('opens the existing SOPS binding for editing from Add Binding without automatically testing it', async () => {
  const { user } = renderCitadel(<StackBindingsTab resource={stack('WebEditor')} />, options);
  await user.click(await screen.findByRole('button', { name: 'Add Binding' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Encrypted environment file (SOPS)' }));
  const dialog = await screen.findByRole('dialog', { name: 'Edit encrypted file binding' });
  const test = await within(dialog).findByRole('button', { name: 'Test access' });
  await waitFor(() => expect(test).toBeEnabled());
  expect(review.mock.calls.filter(([input]) => input.test)).toHaveLength(0);
  await user.click(test);
  expect(await within(dialog).findByText(/Verified/)).toBeVisible();
  expect(patch).not.toHaveBeenCalled();
});

it('offers the existing tool setup when the saved encrypted files need SOPS installed', async () => {
  server.use(
    http.get('*/api/v1/instance/tools/sops', () =>
      HttpResponse.json({ ready: false, canManage: true, state: 'Not installed' }),
    ),
  );
  const resource = stack('WebEditor');
  resource.spec!.sops = { files: sops.files, credentialId: null };
  resource.needsSopsCredential = true;
  const { user } = renderCitadel(<StackBindingsTab resource={resource} />, options);
  await user.click((await screen.findAllByRole('button', { name: 'Add Binding' }))[0]);
  await user.click(await screen.findByRole('menuitem', { name: 'Encrypted environment file (SOPS)' }));
  expect(await screen.findByRole('button', { name: 'Set up SOPS' })).toBeEnabled();
  expect(screen.getByRole('button', { name: 'Add binding' })).toBeDisabled();
  expect(patch).not.toHaveBeenCalled();
});

it.each(['WebEditor', 'Git', 'Host'])(
  'adds one verified %s file binding from the standard Add Binding menu',
  async (source) => {
    const resource = stack(source);
    resource.spec!.sops = { files: sops.files, credentialId: null };
    resource.needsSopsCredential = true;
    const { user } = renderCitadel(<StackBindingsTab resource={resource} />, options);
    await user.click((await screen.findAllByRole('button', { name: 'Add Binding' }))[0]);
    await user.click(await screen.findByRole('menuitem', { name: 'Encrypted environment file (SOPS)' }));
    expect(await screen.findByRole('dialog', { name: 'Add encrypted environment file' })).toBeVisible();
    expect(await screen.findByText('api.enc.env → api.env')).toBeVisible();
    const submit = screen.getByRole('button', { name: 'Add binding' });
    expect(submit).toBeDisabled();
    expect(review.mock.calls.every(([input]) => !input.test)).toBe(true);
    await user.click(await screen.findByRole('combobox', { name: 'Credential' }));
    await user.click(await screen.findByRole('option', { name: /new-key/ }));
    await waitFor(() => expect(submit).toBeEnabled());
    expect(review.mock.calls.filter(([input]) => input.test)).toHaveLength(1);
    await user.click(submit);
    await waitFor(() =>
      expect(patch).toHaveBeenCalledWith({
        rowVersion: 4,
        spec: {
          $type: source,
          sops: { ...sops, credentialId: 'new', approval: 'approved' },
          ...(source === 'Host' && { revision: 'disk' }),
        },
      }),
    );
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  },
);

it.each(['WebEditor', 'Host', 'Git'])(
  'reviews and changes a saved %s credential without changing other settings',
  async (source) => {
    const { user } = renderCitadel(<StackBindingsTab resource={stack(source)} />, options);
    expect(await screen.findByText('old-key')).toBeVisible();
    expect(screen.getByText('Encrypted file')).toBeVisible();
    expect(screen.getByText('Encrypted')).toBeVisible();
    expect(screen.getByText('api.enc.env')).toBeVisible();
    expect(screen.queryByText('No local bindings yet')).toBeNull();
    expect(review).not.toHaveBeenCalled();
    expect(readHost).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Open menu' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Test access' }));
    expect(await screen.findByText(/Verified/)).toBeVisible();
    expect(screen.getByText('api')).toBeVisible();
    expect(screen.getByText('api.enc.env → api.env')).toBeVisible();
    expect(review.mock.calls.filter(([input]) => input.test)).toHaveLength(1);
    if (source === 'Host') expect(readHost).toHaveBeenCalledWith({ action: 'Read', stackId: 'test' });
    if (source === 'Git') expect(review.mock.calls[0][0].spec.commitSha).toBe(commit);
    expect(patch).not.toHaveBeenCalled();
    await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Done' }));
    await user.click(await screen.findByRole('button', { name: 'Open menu' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Edit' }));
    await user.click(await screen.findByRole('combobox', { name: 'Credential' }));
    expect(screen.queryByText('Import age key')).toBeNull();
    // Hold the review response until the pending state has been observed.
    let finishReview!: () => void;
    const pending = new Promise<void>((resolve) => {
      finishReview = resolve;
    });
    review.mockReturnValueOnce(pending);
    await user.click(await screen.findByRole('option', { name: /new-key/ }));
    const save = screen.getByRole('button', { name: 'Save changes' });
    await waitFor(() => expect(review.mock.lastCall?.[0].spec.sops?.credentialId).toBe('new'));
    expect(save).toBeDisabled();
    finishReview();
    await waitFor(() => expect(save).toBeEnabled());
    expect(review.mock.lastCall![0]).toMatchObject({
      test: true,
      revision: 'inputs',
      spec: { sops: { credentialId: 'new' } },
    });
    await user.click(save);
    await waitFor(() =>
      expect(patch).toHaveBeenCalledWith({
        rowVersion: 4,
        spec: {
          $type: source,
          sops: { ...sops, credentialId: 'new', approval: 'approved' },
          ...(source === 'Host' && { revision: 'disk' }),
        },
      }),
    );
  },
);

it('keeps renewed approval local until Save changes even when the credential is unchanged', async () => {
  server.use(
    http.post('*/api/v1/stacks/sops', async ({ request }) => {
      const { test } = (await request.json()) as StackSopsReviewRequest;
      return HttpResponse.json({
        files: [file],
        revision: 'new',
        needsReview: true,
        approval: test ? 'renewed' : null,
      });
    }),
  );
  const { user } = renderCitadel(<StackBindingsTab resource={stack('WebEditor')} />, options);
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Test access' }));
  const save = await screen.findByRole('button', { name: 'Save changes' });
  expect(patch).not.toHaveBeenCalled();
  await user.click(save);
  await waitFor(() =>
    expect(patch).toHaveBeenCalledWith({
      rowVersion: 4,
      spec: { $type: 'WebEditor', sops: { ...sops, approval: 'renewed' } },
    }),
  );
});

it('uses a saved Git pin without reading the current branch for a binding test', async () => {
  const refs = vi.fn();
  server.use(
    http.get('*/api/v1/gitRepositories/repo/refs', () => {
      refs();
      return HttpResponse.json({ refs: [{ branch: 'main', resolvedCommitSha: commit }] });
    }),
  );
  const resource = stack('Git');
  const pin = 'b'.repeat(40);
  if (resource.spec?.$type !== 'Git') throw new Error('Expected Git fixture');
  resource.spec.commitSha = pin;
  const { user } = renderCitadel(<StackBindingsTab resource={resource} />, options);
  await user.click(await screen.findByRole('button', { name: 'Open menu' }));
  await user.click(await screen.findByRole('menuitem', { name: 'Test access' }));
  expect(await screen.findByText(/Verified/)).toBeVisible();
  expect(refs).not.toHaveBeenCalled();
  expect(review.mock.calls.map(([input]) => [input.test, input.spec.commitSha])).toEqual([
    [false, pin],
    [true, pin],
  ]);
});

it.each([
  { shared: false, grant: false, allowed: false },
  { shared: true, grant: true, allowed: false },
  { shared: false, grant: true, allowed: true },
])(
  'gates Host binding access for a non-admin (shared=$shared, Host management=$grant)',
  async ({ shared, grant, allowed }) => {
    server.use(
      http.get('*/api/v1/profile', () =>
        HttpResponse.json({
          id: 'person',
          authentication: { isSharedAccount: shared },
          authorization: { isAdministrator: false },
        }),
      ),
      http.get('*/api/v1/platforms/p', () => HttpResponse.json({ capabilities: { canManageHostStackFiles: grant } })),
    );
    const resource = stack('Host');
    resource.spec!.sops = { files: sops.files };
    resource.needsSopsCredential = true;
    const { user } = renderCitadel(<StackBindingsTab resource={resource} />, options);
    await user.click((await screen.findAllByRole('button', { name: 'Add Binding' }))[0]);
    expect(await screen.findByRole('menuitem', { name: 'Secret' })).toBeVisible();
    const item = { name: 'Encrypted environment file (SOPS)' };
    if (allowed) expect(await screen.findByRole('menuitem', item)).toBeVisible();
    else expect(screen.queryByRole('menuitem', item)).toBeNull();
    expect(review).not.toHaveBeenCalled();
    expect(readHost).not.toHaveBeenCalled();
  },
);

it.each(['Git', 'Host'])(
  'requires review in Config before including new %s inputs in an existing binding',
  async (source) => {
    const files = [file, { ...file, path: 'added.env' }];
    server.use(
      http.post('*/api/v1/platforms/p/host-stack-files', () =>
        HttpResponse.json({
          files: files.map((f) => ({ ...f, present: true })),
          revision: 'disk',
          project: 'api',
          target: 'host-id',
        }),
      ),
      http.post('*/api/v1/stacks/sops', async ({ request }) => {
        const input = (await request.json()) as StackSopsReviewRequest;
        review(input);
        return HttpResponse.json({ files, revision: 'new', needsReview: true });
      }),
    );
    const { user } = renderCitadel(<StackBindingsTab resource={stack(source)} />, options);
    await user.click(await screen.findByRole('button', { name: 'Open menu' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Edit' }));
    expect(await screen.findByRole('link', { name: 'Review new files in Config' })).toHaveAttribute('href', '/#config');
    await waitFor(() => expect(review).toHaveBeenCalled());
    expect(review.mock.calls.every(([input]) => !input.test)).toBe(true);
    expect(review.mock.lastCall![0].spec.sops).toEqual(sops);
    expect(screen.getByRole('button', { name: 'Save changes' })).toBeDisabled();
    expect(screen.queryByText('Test access')).toBeNull();
    expect(patch).not.toHaveBeenCalled();
  },
);

it('does not disclose mappings or load Host files without private file access', async () => {
  const resource = stack('Host');
  resource.capabilities!.canRevealPrivateEnvFiles = false;
  renderCitadel(<StackBindingsTab resource={resource} />, options);
  expect(await screen.findByText(/Restricted/)).toBeVisible();
  expect(screen.queryByText(/api.enc.env/)).toBeNull();
  expect(screen.queryByRole('button', { name: 'Open menu' })).toBeNull();
  expect(review).not.toHaveBeenCalled();
  expect(readHost).not.toHaveBeenCalled();
});

it('counts several encrypted files as one local binding and keeps them out of scalar bulk selection', async () => {
  const local = { id: 'key', name: 'REGION', kind: 'Variable', value: 'eu-west' };
  const inherited = { ...local, id: 'global', name: 'LANG', isInherited: true };
  server.use(
    http.get('*/api/v1/resourceBindings/Stack/test', () =>
      HttpResponse.json({ entries: [local], effectiveEntries: [local, inherited] }),
    ),
  );
  const resource = stack('WebEditor');
  resource.spec!.sops = { ...sops, files: [...sops.files, { path: 'worker.enc.env' }] };
  const { user } = renderCitadel(<StackBindingsTab resource={resource} />, options);
  expect(await screen.findByText('old-key')).toBeVisible();
  expect(screen.getByText('+1')).toBeVisible();
  expect(screen.getByRole('radio', { name: 'Local 2' })).toBeChecked();
  expect(screen.getAllByRole('checkbox', { name: 'Select binding' })).toHaveLength(1);
  await user.click(screen.getByRole('radio', { name: 'Inherited 1' }));
  expect(screen.queryByText('api.enc.env')).toBeNull();
  expect(screen.getByText('LANG')).toBeVisible();
  await user.click(screen.getByRole('radio', { name: 'All 3' }));
  expect(screen.getByText('api.enc.env')).toBeVisible();
  expect(screen.getAllByRole('checkbox', { name: 'Select binding' })).toHaveLength(1);
  expect(review).not.toHaveBeenCalled();
});

it.each(['WebEditor', 'Git', 'Host'])(
  'disconnects %s without accessing the source, testing the key or deleting encrypted files',
  async (source) => {
    const unavailable = vi.fn(() => HttpResponse.error());
    server.use(
      http.get('*/api/v1/gitRepositories/repo/refs', unavailable),
      http.post('*/api/v1/platforms/p/host-stack-files', unavailable),
      http.get('*/api/v1/instance/tools/sops', unavailable),
    );
    const resource = stack(source);
    const { user, rerender } = renderCitadel(<StackBindingsTab resource={resource} />, options);
    await user.click(await screen.findByRole('button', { name: 'Open menu' }));
    await user.click(await screen.findByRole('menuitem', { name: 'Remove binding' }));
    const dialog = await screen.findByRole('dialog', { name: 'Remove SOPS binding?' });
    expect(within(dialog).getByText(/Deployment will be blocked/)).toBeVisible();
    expect(patch).not.toHaveBeenCalled();
    await user.click(await within(dialog).findByRole('button', { name: 'Remove binding' }));
    const pending = { files: sops.files, credentialId: null, approval: null, materialRevision: null };
    await waitFor(() =>
      expect(patch).toHaveBeenCalledWith({
        rowVersion: 4,
        spec: { $type: source, sops: pending },
      }),
    );
    expect(review).not.toHaveBeenCalled();
    expect(unavailable).not.toHaveBeenCalled();
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    rerender(
      <StackBindingsTab
        resource={{ ...resource, rowVersion: 5, needsSopsCredential: true, spec: { ...resource.spec!, sops: pending } }}
      />,
    );
    expect(screen.getByRole('radio', { name: 'Local 0' })).toBeChecked();
    expect(screen.queryByText('api.enc.env')).toBeNull();
    await user.click(screen.getAllByRole('button', { name: 'Add Binding' })[0]);
    expect(await screen.findByRole('menuitem', { name: 'Encrypted environment file (SOPS)' })).not.toHaveAttribute(
      'aria-disabled',
      'true',
    );
  },
);
