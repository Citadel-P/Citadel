import { webcrypto } from 'node:crypto';
import { StackFiles } from '@/components/custom/workload-files';
import { StackForm } from './form';
import { renderCitadel } from '@/test/render-citadel';
import standaloneStarter from './standalone-starter.yaml?raw';
import swarmStarter from './swarm-starter.yaml?raw';
import { PlatformType } from '@/api/generated/api.types';
import { act, screen, fireEvent, waitFor, within } from '@testing-library/react';
import { Routes, Route } from 'react-router';
import { scopedDraftKey } from '@/lib/form-drafts';

const live = { version: 12, loading: false, saving: false };
const reader = {
  active: false,
  reveal: false,
  rootErrorStatus: 0,
  rootErrorType: '',
  emptyRoots: false,
  operator: false,
  metadataOnly: false,
};
const retryRoots = vi.hoisted(() => vi.fn());
const discoverRoots = vi.hoisted(() => vi.fn());
const savePrivate = vi.hoisted(() => vi.fn());

vi.mock('@/lib/hooks', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/hooks')>()),
  useMutate: () => ({ mutateAsync: vi.fn(), savePrivate, isPending: false }),
  useSaveResource: ({
    mode,
    onCreate,
    onUpdate,
  }: {
    mode: string;
    onCreate: () => Promise<void>;
    onUpdate: () => Promise<void>;
  }) => ({ save: mode === 'add' ? onCreate : onUpdate, isPending: live.saving }),
  useRead: (
    key: string,
    params: {
      stackId?: string;
      projectName?: string;
      platformId?: string;
      query?: { TargetResourceType?: string };
    } = {},
    options?: { enabled?: boolean },
  ) => {
    if (key === 'getHostStackRoots') {
      if (options?.enabled === false) return {};
      discoverRoots(params.platformId);
    }
    if (key.startsWith('getStack') && !params?.stackId) return { data: undefined };
    if (params.stackId === 'shared' && key === 'getStackFiles') {
      return live.loading
        ? { isFetching: true }
        : { data: { data: [{ path: 'b.conf', kind: 'Config', content: 'other editor', revision: 'b' }] } };
    }
    const values: Record<string, unknown> = {
      getStackConfig: {
        id: 'existing',
        name: 'counter',
        platformId: '019f0000-0000-7000-8000-000000000011',
        stackSource: 'WebEditor',
        rowVersion: live.version,
        spec: {
          $type: 'WebEditor',
          composeFile: 'services: {}',
          fileSetId: params.stackId === 'empty' || (params.stackId === 'shared' && live.version === 12) ? null : 'set',
        },
      },
      getStack: {
        capabilities: { canWriteFiles: true, canViewResourceBindings: true, canRevealPrivateEnvFiles: reader.reveal },
      },
      getStackFiles: [
        { kind: 'Environment', path: 'saved.env', project: false, revision: 'saved' },
        ...(reader.active
          ? ['a', 'b'].map((path) => ({
              kind: 'Config',
              path,
              revision: path,
              project: false,
              content: 'configuration ' + path,
            }))
          : []),
      ],
      listPlatforms: {
        platforms: [
          { id: '019f0000-0000-7000-8000-000000000010', name: 'Production Swarm', type: PlatformType.DockerSwarm },
          {
            id: '019f0000-0000-7000-8000-000000000011',
            name: 'Local Docker',
            type: PlatformType.Docker,
            connectorType: 'Local',
          },
          {
            id: '019f0000-0000-7000-8000-000000000012',
            name: 'Remote Docker',
            type: PlatformType.Docker,
            connectorType: 'Agent',
          },
        ],
      },
      getComposeProjectImportDraft: params.projectName
        ? {
            importKind: 'ComposeProject',
            source: { platformId: params.platformId, platformName: 'Local Docker', services: [] },
            draft: {
              name: params.projectName,
              platformId: params.platformId,
              spec: { projectName: params.projectName },
            },
            issues: [],
          }
        : undefined,
      getHostStackRoots: {
        canLoadFile: reader.emptyRoots && !reader.metadataOnly && !reader.operator,
        requiresSecureConnection: reader.metadataOnly,
        roots: reader.emptyRoots
          ? []
          : [
              {
                id: 'apps',
                requiresSecureConnection: reader.metadataOnly,
                canLink: !reader.metadataOnly,
                canImport: !reader.metadataOnly,
                canEdit: false,
                canDeploy: false,
                writable: false,
                canRender: true,
              },
            ],
      },
      listBuildProjects: {
        projects: reader.emptyRoots
          ? [{ id: 'project-id', name: 'Web build', imageRepository: 'example.test/org/web', branch: 'main' }]
          : [],
      },
      listBuildRuns: {
        runs: [
          {
            id: 'unrelated-run',
            buildProjectId: 'other-project',
            registryId: 'registry-id',
            status: 'Succeeded',
            imageReferences: ['example.test/org/web:v1'],
            imageDigest: 'sha256:' + 'b'.repeat(64),
          },
          {
            id: 'run-id',
            buildProjectId: 'project-id',
            registryId: 'registry-id',
            status: 'Succeeded',
            imageReferences: ['example.test/org/web:v1'],
            imageDigest: 'sha256:' + 'a'.repeat(64),
          },
        ],
      },
      lookup: params.query?.TargetResourceType === 'Registry' ? [{ id: 'registry-id', name: 'Private registry' }] : [],
    };
    const data = values[key];
    return {
      data: data ? { data } : undefined,
      isFetching: false,
      refetch: key === 'getHostStackRoots' ? retryRoots : undefined,
      isError: key === 'getHostStackRoots' && reader.rootErrorStatus !== 0,
      error:
        key === 'getHostStackRoots' && reader.rootErrorStatus
          ? {
              status: reader.rootErrorStatus,
              error: { type: reader.rootErrorType, detail: 'Check the Local Docker socket.' },
            }
          : null,
    };
  },
}));
vi.mock('@/features/license/use-license-entitlements', () => ({
  useLicenseEntitlements: () => ({ hasCapability: () => false }),
}));
vi.mock('@/features/tags/components', () => ({ ResourceTagSelector: () => null }));
vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({
    value,
    readOnly,
    onValueChange,
  }: {
    readOnly?: boolean;
    value: string;
    onValueChange: (value: string) => void;
  }) => (
    <textarea
      readOnly={readOnly}
      aria-label="Compose editor"
      value={value}
      onChange={(event) => onValueChange(event.target.value)}
    />
  ),
  MonacoToArrayEditor: () => null,
  MonacoDiff: ({ original, modified }: { original: unknown; modified: unknown }) => (
    <output data-testid="changes">{JSON.stringify({ original, modified })}</output>
  ),
}));
vi.mock('monaco-editor', () => ({ MarkerSeverity: { Error: 8, Warning: 4 } }));

beforeAll(() => {
  vi.stubGlobal('crypto', webcrypto);
});
const sessionToken = (key: string) =>
  `header.${btoa(JSON.stringify({ sub: 'stack-draft-user', draft_key: btoa(key.repeat(32)) }))}.signature`;
const token = sessionToken('a');
const compose = `services:
  wordpress:
    image: wordpress:php8.3-apache
    restart: unless-stopped
    working_dir: /var/www/html/wordpress
    ports:
      - 127.0.0.1:\${WORDPRESS_PORT:-18404}:80
    environment:
      WORDPRESS_DB_HOST: db:3306
      WORDPRESS_DB_NAME: wordpress
      WORDPRESS_DB_USER: wordpress
      WORDPRESS_DB_PASSWORD: \${WORDPRESS_DB_PASSWORD:?Set a database password in the Stack secret bindings}
      WORDPRESS_PUBLIC_URL: \${WORDPRESS_PUBLIC_URL:?Set the public HTTPS URL ending in /wordpress}
      WORDPRESS_CONFIG_EXTRA: |
        define('DISALLOW_FILE_EDIT', true);
        define('WP_HOME', getenv('WORDPRESS_PUBLIC_URL'));
        define('WP_SITEURL', getenv('WORDPRESS_PUBLIC_URL'));
        define('FORCE_SSL_ADMIN', true);
    volumes:
      - wordpress:/var/www/html/wordpress
    depends_on:
      db:
        condition: service_healthy
  db:
    image: mariadb:11.4
    restart: unless-stopped
    environment:
      MARIADB_DATABASE: wordpress
      MARIADB_USER: wordpress
      MARIADB_PASSWORD: \${WORDPRESS_DB_PASSWORD:?Set a database password in the Stack secret bindings}
      MARIADB_RANDOM_ROOT_PASSWORD: yes
    volumes:
      - database:/var/lib/mysql
    healthcheck:
      test: [CMD, healthcheck.sh, --connect, --innodb_initialized]
      interval: 10s
      timeout: 5s
      retries: 10
      start_period: 30s
volumes:
  wordpress:
    external: true
    name: copied-wordpress
  database:
    external: true
    name: copied-database
`;

it('restores pasted Compose with required secret references and password-generation flags after reload', async () => {
  const first = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  await first.user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await first.user.click(screen.getByRole('option', { name: /Web Editor/ }));
  const editor = screen.getByRole('textbox', { name: 'Compose editor' });
  await first.user.click(editor);
  await first.user.keyboard('{Control>}a{/Control}');
  await first.user.paste(compose);
  expect(editor).toHaveValue(compose);
  const key = scopedDraftKey('stack:new', token, 'http://localhost')!;
  expect(JSON.parse(localStorage.getItem(key)!).update.spec.composeFile).toBe(compose);
  first.unmount();
  renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  expect(await screen.findByRole('textbox', { name: 'Compose editor' })).toHaveValue(compose);
  expect(screen.getByText(/restored/i)).toBeInTheDocument();
});

it.each(['source first', 'platform first'])('selects the untouched Web Editor starter with %s', async (order) => {
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add' });
  const selectSwarm = async () => {
    await user.click(screen.getByRole('combobox', { name: 'Platform' }));
    await user.click(screen.getByRole('option', { name: /Production Swarm/ }));
  };
  if (order === 'platform first') await selectSwarm();
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Web Editor/ }));
  const editor = screen.getByRole('textbox', { name: 'Compose editor' });
  if (order === 'source first') {
    expect(editor).toHaveValue(standaloneStarter);
    await selectSwarm();
  }
  expect(editor).toHaveValue(swarmStarter);
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  expect(editor).toHaveValue(standaloneStarter);
});

it.each(['', compose, standaloneStarter])('preserves edited Compose on a platform change (case %#)', async (value) => {
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add' });
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Web Editor/ }));
  const editor = screen.getByRole('textbox', { name: 'Compose editor' });
  fireEvent.change(editor, { target: { value: '# user edit' } });
  fireEvent.change(editor, { target: { value } });
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Production Swarm/ }));
  expect(editor).toHaveValue(value);
});

async function openRestoredEnv(view: ReturnType<typeof renderCitadel>, name = 'saved.env') {
  const tab = within(view.container);
  // The private file tab is visible but disabled while its contents are decrypted.
  await tab.findByText(/Private edits are encrypted/);
  await view.user.click(tab.getByRole('button', { name }));
}

it('restores new private env files after a reload without persisting plaintext', async () => {
  const app = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  await app.user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await app.user.click(screen.getByRole('option', { name: /Web Editor/ }));
  const editor = () => screen.getByRole('textbox', { name: 'Compose editor' });
  const yaml = 'services:\n  web: { image: nginx, env_file: .env }';
  fireEvent.change(editor(), { target: { value: yaml } });
  fireEvent.click(screen.getByRole('button', { name: 'Add file' }));
  expect(screen.getByRole('switch', { name: 'Compose interpolation' })).toBeChecked();
  fireEvent.change(editor(), { target: { value: 'TOKEN=private-sentinel' } });
  fireEvent.click(screen.getByRole('button', { name: 'compose.yml' }));
  expect(editor()).toHaveValue(yaml);
  fireEvent.click(screen.getByRole('button', { name: /^\.env/ }));
  expect(editor()).toHaveValue('TOKEN=private-sentinel');
  expect(JSON.stringify(localStorage)).not.toContain('private-sentinel');
  await screen.findByText(/Private edits are encrypted/);
  expect(JSON.stringify(sessionStorage)).not.toContain('private-sentinel');
  expect(JSON.stringify(sessionStorage)).not.toContain(btoa('a'.repeat(32)));
  app.unmount();
  const next = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  await openRestoredEnv(next, '.env');
  expect(await screen.findByDisplayValue('TOKEN=private-sentinel')).toBeVisible();
  fireEvent.change(editor(), { target: { value: 'TOKEN=${TOKEN}' } });
  expect(screen.queryByText('File contents needed')).not.toBeInTheDocument();
  expect(sessionStorage.length).toBe(0);
  next.unmount();
  const last = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  await last.user.click(await screen.findByRole('button', { name: '.env' }));
  expect(editor()).toHaveValue('TOKEN=${TOKEN}');
});

const mountEdit = (id = 'existing', accessToken = token) =>
  renderCitadel(
    <Routes>
      <Route path="/stacks/edit/:id" element={<StackForm mode="edit" disabled={reader.active} />} />
    </Routes>,
    { route: '/stacks/edit/' + id, auth: { accessToken } },
  );

it.each(['empty', 'existing'])('clears only reverted file edits on a Stack with %s files', async (id) => {
  const { user } = mountEdit(id);
  const key = scopedDraftKey('stack:' + id, token, 'http://localhost')!;
  const button = (name: string) => screen.getByRole('button', { name });
  const addAndRemove = async () => {
    await user.click(button('Add file menu'));
    await user.click(screen.getByRole('menuitem', { name: /Environment file/ }));
    await user.click(button('Create file'));
    expect(screen.getAllByRole('button', { name: 'Preview Changes' })[0]).toBeEnabled();
    await user.click(button('File actions'));
    await user.click(screen.getByRole('menuitem', { name: 'Remove file' }));
  };
  await addAndRemove();
  expect(button('Preview Changes')).toBeDisabled();
  expect(localStorage.getItem(key)).toBeNull();

  fireEvent.change(screen.getByRole('textbox', { name: 'Compose editor' }), {
    target: { value: 'services: {} # edit' },
  });
  await addAndRemove();
  const draft = JSON.parse(localStorage.getItem(key)!).update;
  expect(draft.spec.composeFile).toBe('services: {} # edit');
  expect(draft).not.toHaveProperty('files');
  expect(draft).not.toHaveProperty('rowVersion');
});

it.each(['empty', 'existing'])('clears a restored file patch matching the %s file list', async (id) => {
  const key = scopedDraftKey('stack:' + id, token, 'http://localhost')!;
  const first = mountEdit(id);
  await first.user.click(screen.getByRole('button', { name: 'Add file menu' }));
  await first.user.click(screen.getByRole('menuitem', { name: /Configuration file/ }));
  fireEvent.change(screen.getByLabelText('Relative file path'), { target: { value: 'extra.json' } });
  await first.user.click(screen.getByRole('button', { name: 'Create file' }));
  const stored = JSON.parse(localStorage.getItem(key)!);
  first.unmount();
  stored.update.files.pop();
  localStorage.setItem(key, JSON.stringify(stored));
  mountEdit(id);
  expect(screen.getByRole('button', { name: 'Preview Changes' })).toBeDisabled();
  expect(screen.queryByText(/restored your settings/i)).toBeNull();
  expect(localStorage.getItem(key)).toBeNull();
});

it('keeps an explicit empty file list when removing the last saved Stack file', async () => {
  const { user } = mountEdit();
  await user.click(screen.getByRole('button', { name: 'saved.env' }));
  await user.click(screen.getByRole('button', { name: 'File actions' }));
  await user.click(screen.getByRole('menuitem', { name: 'Remove file' }));
  await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
  expect(savePrivate).toHaveBeenCalledWith(
    expect.objectContaining({
      data: expect.objectContaining({ rowVersion: 12, spec: expect.objectContaining({ files: [] }) }),
    }),
  );
});

it('previews and restores file-only Stack edits, then discards them with the form', async () => {
  const first = mountEdit();
  const button = (name: string) => screen.getByRole('button', { name });
  const editor = () => screen.getByRole('textbox', { name: 'Compose editor' });
  await first.user.click(button('Add file menu'));
  await first.user.click(screen.getByRole('menuitem', { name: /Configuration file/ }));
  fireEvent.change(screen.getByLabelText('Relative file path'), { target: { value: 'app.json' } });
  await first.user.click(button('Create file'));
  fireEvent.change(editor(), { target: { value: '{"port":8080}' } });
  await first.user.click(button('saved.env'));
  await first.user.click(button('Replace contents'));
  fireEvent.change(editor(), { target: { value: 'ARBITRARY=private-sentinel' } });
  await screen.findByText(/Private edits are encrypted/);
  await first.user.click(screen.getAllByRole('button', { name: 'Preview Changes' })[0]);
  const preview = JSON.parse(screen.getByTestId('changes').textContent!);
  expect(preview.original.files).toMatchObject([{ path: 'saved.env', revision: 'saved' }]);
  expect(preview.modified.files).toMatchObject([{ path: 'saved.env' }, { path: 'app.json', content: '{"port":8080}' }]);
  expect(JSON.stringify(preview)).not.toContain('private-sentinel');
  expect(JSON.stringify(preview)).not.toContain('draftId');
  expect(JSON.stringify(localStorage)).not.toContain('private-sentinel');
  first.unmount();
  const second = mountEdit();
  await second.user.click(await screen.findByRole('button', { name: 'app.json' }));
  expect(editor()).toHaveValue('{"port":8080}');
  await openRestoredEnv(second);
  expect(await screen.findByDisplayValue('ARBITRARY=private-sentinel')).toBeVisible();
  expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeEnabled();
  fireEvent.change(editor(), { target: { value: 'OTHER=private-sentinel' } });
  expect(screen.getAllByRole('button', { name: 'Save' })[0]).toBeEnabled();
  await second.user.click(button('Discard draft'));
  expect(sessionStorage.length).toBe(0);
  expect(screen.queryByRole('button', { name: 'app.json' })).not.toBeInTheDocument();
  expect(localStorage.getItem(scopedDraftKey('stack:existing', token, 'http://localhost')!)).toBeNull();
});

function mockTabs() {
  const tabA = window.sessionStorage;
  const values = new Map<string, string>();
  const tabB = {
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => values.set(key, value),
    removeItem: (key: string) => values.delete(key),
  } as unknown as Storage;
  const storage = vi.spyOn(window, 'sessionStorage', 'get').mockReturnValue(tabA);
  return { storage, tabA, tabB };
}

const replace = async (app: ReturnType<typeof mountEdit>, value: string) => {
  const tab = within(app.container);
  await app.user.click(tab.getByRole('button', { name: 'saved.env' }));
  await app.user.click(tab.getByRole('button', { name: 'Replace contents' }));
  fireEvent.change(tab.getByRole('textbox', { name: 'Compose editor' }), { target: { value } });
  await tab.findByText(/Private edits are encrypted/);
};

it.each(['reset', 'reset after losing tab storage', 'stale version'])(
  'preserves the other tab’s Compose edit after private draft %s',
  async (action) => {
    const { storage, tabA, tabB } = mockTabs();
    try {
      let first = mountEdit();
      if (action === 'stale version') {
        await replace(first, 'KEY=first-private');
        first.unmount();
        live.version = 13;
      }
      storage.mockReturnValue(tabB);
      const second = mountEdit();
      if (action !== 'stale version') {
        storage.mockReturnValue(tabA);
        await replace(first, 'KEY=first-private');
        if (action === 'reset after losing tab storage') {
          first.unmount();
          tabA.clear();
          first = mountEdit();
        }
        storage.mockReturnValue(tabB);
      }
      fireEvent.change(within(second.container).getByRole('textbox', { name: 'Compose editor' }), {
        target: { value: 'services: {} # second' },
      });
      second.unmount();

      storage.mockReturnValue(tabA);
      if (action !== 'stale version') {
        await first.user.click(within(first.container).getAllByRole('button', { name: 'Reset' })[0]);
        first.unmount();
      } else {
        mountEdit().unmount();
      }
      expect(tabA.length).toBe(0);
      storage.mockReturnValue(tabB);
      const restored = mountEdit();
      expect(within(restored.container).getByRole('textbox', { name: 'Compose editor' })).toHaveValue(
        'services: {} # second',
      );
    } finally {
      storage.mockRestore();
      live.version = 12;
    }
  },
);

it.each(['Compose', 'private file', 'reset'])(
  'keeps a confirmed private draft when another tab edits %s',
  async (change) => {
    const { storage, tabA, tabB } = mockTabs();
    try {
      const first = mountEdit();
      storage.mockReturnValue(tabB);
      const second = mountEdit();
      storage.mockReturnValue(tabA);
      await replace(first, 'KEY=first-private');
      await first.user.click(within(first.container).getByRole('button', { name: 'compose.yml' }));
      fireEvent.change(within(first.container).getByRole('textbox', { name: 'Compose editor' }), {
        target: { value: 'services: {} # first' },
      });
      storage.mockReturnValue(tabB);
      if (change === 'Compose') {
        fireEvent.change(within(second.container).getByRole('textbox', { name: 'Compose editor' }), {
          target: { value: 'services: {} # second' },
        });
      } else {
        await replace(second, 'KEY=second-private');
        if (change === 'reset')
          await second.user.click(within(second.container).getAllByRole('button', { name: 'Reset' })[0]);
      }
      expect(JSON.stringify(localStorage)).not.toContain('KEY=first-private');
      storage.mockReturnValue(tabA);
      first.unmount();
      const restored = mountEdit();
      const tab = within(restored.container);
      expect(await tab.findByDisplayValue('services: {} # first')).toBeVisible();
      await openRestoredEnv(restored);
      expect(await tab.findByDisplayValue('KEY=first-private')).toBeVisible();
    } finally {
      storage.mockRestore();
    }
  },
);

it.each(['other login', 'missing storage', 'modified draft'])(
  'blocks incomplete replacements after %s and offers the saved revision',
  async (scenario) => {
    const first = mountEdit();
    const button = (name: string) => screen.getByRole('button', { name });
    const editor = () => screen.getByRole('textbox', { name: 'Compose editor' });
    fireEvent.change(editor(), { target: { value: 'services: {} # keep me' } });
    await first.user.click(button('saved.env'));
    await first.user.click(button('Replace contents'));
    fireEvent.change(editor(), { target: { value: 'CUSTOM=private-sentinel' } });
    await screen.findByText(/Private edits are encrypted/);
    first.unmount();
    if (scenario === 'missing storage') sessionStorage.clear();
    if (scenario === 'modified draft') {
      const key = sessionStorage.key(0)!;
      const record = JSON.parse(sessionStorage.getItem(key)!);
      const draft = JSON.parse(record.form);
      draft.update.files[0].project = true;
      record.form = JSON.stringify(draft);
      sessionStorage.setItem(key, JSON.stringify(record));
    }
    const next = mountEdit('existing', scenario === 'other login' ? sessionToken('b') : token);
    await screen.findByText('File contents needed');
    for (const save of screen.getAllByRole('button', { name: 'Save' })) expect(save).toBeDisabled();
    await next.user.click(button('saved.env'));
    expect(editor()).toHaveValue('');
    await next.user.click(button('Restore saved version'));
    expect(screen.getByText(/permission to view this private file/)).toBeVisible();
    for (const save of screen.getAllByRole('button', { name: 'Save' })) expect(save).toBeEnabled();
    await next.user.click(button('compose.yml'));
    expect(editor()).toHaveValue('services: {} # keep me');
  },
);

it('warns before reload if private storage fails and never falls back to plaintext', async () => {
  const app = mountEdit();
  await app.user.click(screen.getByRole('button', { name: 'saved.env' }));
  await app.user.click(screen.getByRole('button', { name: 'Replace contents' }));
  const original = Storage.prototype.setItem;
  const write = vi.spyOn(Storage.prototype, 'setItem');
  try {
    write.mockImplementation(function (this: Storage, key, value) {
      if (this === sessionStorage) throw new DOMException('Quota exceeded');
      original.call(this, key, value);
    });
    fireEvent.change(screen.getByRole('textbox', { name: 'Compose editor' }), {
      target: { value: 'CUSTOM=private-sentinel' },
    });
    await screen.findByText(/only in memory/);
    expect(window.dispatchEvent(new Event('beforeunload', { cancelable: true }))).toBe(false);
    expect(JSON.stringify(localStorage)).not.toContain('private-sentinel');
  } finally {
    write.mockRestore();
  }
});

it('sends restored files only through the private save path', async () => {
  const first = mountEdit();
  await first.user.click(screen.getByRole('button', { name: 'saved.env' }));
  await first.user.click(screen.getByRole('button', { name: 'Replace contents' }));
  const editor = () => screen.getByRole('textbox', { name: 'Compose editor' });
  fireEvent.change(editor(), { target: { value: 'CUSTOM=private-sentinel' } });
  fireEvent.change(editor(), { target: { value: 'CUSTOM=fresh-value' } });
  await screen.findByText(/Private edits are encrypted/);
  first.unmount();
  const next = mountEdit();
  await openRestoredEnv(next);
  expect(await screen.findByDisplayValue('CUSTOM=fresh-value')).toBeVisible();
  expect(JSON.stringify(localStorage)).not.toContain('fresh-value');
  savePrivate.mockRejectedValueOnce(new Error('Save failed'));
  await next.user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
  expect(sessionStorage.length).toBe(1);
  next.unmount();
  const retry = mountEdit();
  await openRestoredEnv(retry);
  expect(await screen.findByDisplayValue('CUSTOM=fresh-value')).toBeVisible();
  await retry.user.click(screen.getByRole('button', { name: 'compose.yml' }));
  fireEvent.change(editor(), { target: { value: 'services: {} # edited after the private file' } });
  await retry.user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
  expect(savePrivate).toHaveBeenCalledTimes(2);
  expect(sessionStorage.length).toBe(0);
  const request = savePrivate.mock.calls[0][0];
  expect(request).toMatchObject({
    stackId: 'existing',
    data: { rowVersion: 12, spec: { fileSetId: 'set', files: [{ path: 'saved.env', content: 'CUSTOM=fresh-value' }] } },
  });
  expect(request.data).not.toHaveProperty('files');
  expect(JSON.stringify(request.data)).not.toContain('draftId');
  expect(localStorage.getItem(scopedDraftKey('stack:existing', token, 'http://localhost')!)).toBeNull();
});

it('waits for the initial attachment set before accepting Compose edits', () => {
  const view = () => (
    <Routes>
      <Route path="/stacks/edit/:id" element={<StackForm mode="edit" />} />
    </Routes>
  );
  const editor = () => screen.getByRole('textbox', { name: 'Compose editor' });
  live.version = 13;
  live.loading = true;
  try {
    const { rerender } = renderCitadel(view(), { route: '/stacks/edit/shared', auth: { accessToken: token } });
    expect(editor()).toHaveAttribute('readonly');
    expect(screen.getByText('Loading Stack files…')).toBeVisible();
    live.loading = false;
    rerender(view());
    expect(editor()).not.toHaveAttribute('readonly');
    expect(screen.getByRole('button', { name: 'b.conf' })).toBeVisible();
    fireEvent.change(editor(), { target: { value: 'services: {} # local' } });
    live.loading = true;
    rerender(view());
    expect(editor()).not.toHaveAttribute('readonly');
    fireEvent.change(editor(), { target: { value: 'services: {} # local edit' } });
    live.loading = false;
    rerender(view());
    expect(editor()).toHaveValue('services: {} # local edit');
    const key = scopedDraftKey('stack:shared', token, 'http://localhost')!;
    expect(JSON.parse(localStorage.getItem(key)!).update.spec.composeFile).toBe('services: {} # local edit');
  } finally {
    live.version = 12;
    live.loading = false;
  }
});

it('waits for Save to settle before reporting a conflicting Compose edit', () => {
  const view = () => (
    <Routes>
      <Route path="/stacks/edit/:id" element={<StackForm mode="edit" />} />
    </Routes>
  );
  const { rerender } = renderCitadel(view(), { route: '/stacks/edit/empty' });
  const compose = 'services: { web: { image: nginx, ports: ["8087:80"] } }';
  fireEvent.change(screen.getByRole('textbox', { name: 'Compose editor' }), { target: { value: compose } });
  try {
    live.saving = true;
    live.version = 13;
    rerender(view());
    expect(screen.queryByText('Stack changed')).not.toBeInTheDocument();
    live.saving = false;
    rerender(view());
    expect(screen.getByText('Stack changed')).toBeVisible();
    expect(screen.getByRole('textbox', { name: 'Compose editor' })).toHaveValue(compose);
  } finally {
    live.saving = false;
    live.version = 12;
  }
});

it('keeps unsaved Compose and file edits pinned during a second editor’s file refresh', async () => {
  const view = () => (
    <Routes>
      <Route path="/stacks/edit/:id" element={<StackForm mode="edit" />} />
    </Routes>
  );
  const { user, rerender } = renderCitadel(view(), { route: '/stacks/edit/shared', auth: { accessToken: token } });
  const button = (name: string) => screen.getByRole('button', { name });
  const editor = () => screen.getByRole('textbox', { name: 'Compose editor' });
  savePrivate.mockClear();
  fireEvent.change(editor(), { target: { value: 'services: {} # unsaved' } });
  await user.click(button('Add file menu'));
  await user.click(screen.getByRole('menuitem', { name: /Configuration file/ }));
  fireEvent.change(screen.getByLabelText('Relative file path'), { target: { value: 'a.conf' } });
  await user.click(button('Create file'));
  fireEvent.change(editor(), { target: { value: 'first' } });
  try {
    live.version = 13;
    live.loading = true;
    rerender(view());
    expect(screen.getByText('Stack changed')).toBeVisible();
    expect(editor()).toHaveValue('first');
    live.loading = false;
    rerender(view());
    fireEvent.change(editor(), { target: { value: 'first!' } });
    await user.click(button('compose.yml'));
    expect(editor()).toHaveValue('services: {} # unsaved');
    const draft = JSON.parse(localStorage.getItem(scopedDraftKey('stack:shared', token, 'http://localhost')!)!);
    expect(draft.update).toMatchObject({ rowVersion: 12, files: [{ path: 'a.conf', content: 'first!' }] });
    const save = screen.getAllByRole('button', { name: 'Save' })[0];
    expect(save).toBeDisabled();
    await user.click(save);
    expect(savePrivate).not.toHaveBeenCalled();
    await user.click(screen.getAllByRole('button', { name: 'Reset' })[0]);
    expect(button('b.conf')).toBeVisible();
    expect(screen.queryByText('Stack changed')).toBeNull();
  } finally {
    live.version = 12;
    live.loading = false;
  }
});
it('opens a private revision on tab selection and reauthorizes the download outside the query cache', async () => {
  const file = { path: '.env', kind: 'Environment', project: true, revision: 'rev-1' };
  const app = renderCitadel(
    <StackFiles
      stackId="stack"
      files={[file]}
      saved={[file]}
      canReveal
      canWrite={false}
      git={false}
      change={vi.fn()}
    />,
  );
  const read = vi.fn().mockResolvedValue({ data: [{ ...file, content: 'PASSWORD=private-sentinel' }] });
  app.apiClient.api.getStackFiles = read;
  const click = vi.spyOn(HTMLAnchorElement.prototype, 'click').mockImplementation(() => {});
  const revoke = vi.fn();
  const originalURL = globalThis.URL;
  vi.stubGlobal(
    'URL',
    class extends URL {
      static createObjectURL = () => 'blob:stack-file';
      static revokeObjectURL = revoke;
    },
  );
  try {
    expect(screen.getByRole('button', { name: '.env' })).toHaveAttribute('aria-pressed', 'false');
    expect(read).not.toHaveBeenCalled();
    await app.user.click(screen.getByRole('button', { name: '.env' }));
    expect(await screen.findByDisplayValue('PASSWORD=private-sentinel')).toBeInTheDocument();
    await app.user.click(screen.getByRole('button', { name: 'Download file' }));
    expect(read.mock.calls.map((call) => call[1])).toEqual([
      { revision: file.revision, download: false },
      { revision: file.revision, download: true },
    ]);
    expect(click).toHaveBeenCalledOnce();
    await vi.waitFor(() => expect(revoke).toHaveBeenCalledWith('blob:stack-file'), { timeout: 3000 });
    expect(JSON.stringify(app.queryClient.getQueriesData({}))).not.toContain('private-sentinel');
  } finally {
    vi.stubGlobal('URL', originalURL);
    click.mockRestore();
    app.unmount();
  }
});

it.each([false, true])('lets a reader browse configs with Reveal permission %s', async (reveal) => {
  reader.active = true;
  reader.reveal = reveal;
  try {
    const { user, apiClient } = mountEdit();
    const read = vi.fn().mockResolvedValue({ data: [{ revision: 'saved', content: 'TEST=value' }] });
    apiClient.api.getStackFiles = read;
    const editor = () => screen.getByRole('textbox', { name: 'Compose editor' });
    expect(editor()).toHaveAttribute('readonly');
    for (const name of ['a', 'b']) {
      const tab = screen.getByRole('button', { name });
      expect(tab).toBeEnabled();
      await user.click(tab);
      expect(editor()).toHaveValue('configuration ' + name);
      expect(editor()).toHaveAttribute('readonly');
      expect(screen.queryByRole('button', { name: 'Rename file' })).toBeNull();
    }
    const privateTab = screen.getByRole('button', { name: 'saved.env' });
    expect(privateTab).toBeVisible();
    await user.click(privateTab);
    if (reveal) {
      expect(privateTab).toBeEnabled();
      expect(await screen.findByDisplayValue('TEST=value')).toHaveAttribute('readonly');
      expect(read).toHaveBeenCalledOnce();
    } else {
      expect(privateTab).toBeDisabled();
      expect(privateTab).toHaveAccessibleDescription(/Reveal private env files/);
      expect(privateTab).toHaveAttribute('aria-pressed', 'false');
      expect(editor()).toHaveValue('configuration b');
      expect(read).not.toHaveBeenCalled();
    }
    expect(screen.queryByRole('button', { name: 'Replace contents' })).toBeNull();
  } finally {
    reader.active = false;
    reader.reveal = false;
  }
});

it.each([true, false])(
  'allows switching to Web Editor before Host review (single file access %s)',
  async (singleFile) => {
    reader.emptyRoots = singleFile;
    try {
      const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
      await user.click(screen.getByRole('combobox', { name: 'Platform' }));
      await user.click(screen.getByRole('option', { name: /Local Docker/ }));
      const picker = () => screen.getByRole('combobox', { name: 'Stack Source' });
      await user.click(picker());
      const option = screen.getByRole('option', { name: /Host files/ });
      expect(option).toHaveTextContent('Link the stack to Compose files on the Docker host.');
      await user.click(option);
      const input = screen.getByLabelText(singleFile ? 'Compose file on host' : 'Project directory');
      await user.type(input, 'private-photos');
      await user.click(picker());
      await user.click(screen.getByRole('option', { name: /Web Editor/ }));
      expect(screen.getByRole('textbox', { name: 'Compose editor' })).toHaveValue(standaloneStarter);
      expect(input).not.toBeInTheDocument();
      expect(JSON.stringify(localStorage)).not.toContain('private-photos');
    } finally {
      reader.emptyRoots = false;
    }
  },
);

it.each([false, true])(
  'restores only the typed Compose path without loading the file (import %s)',
  async (importing) => {
    reader.emptyRoots = true;
    savePrivate.mockReset();
    const path = '/opt/family photos/compose.yaml';
    const platform = '019f0000-0000-7000-8000-000000000011';
    const route = importing
      ? `/stacks/add?importPlatform=${platform}&importProject=photos&importKind=ComposeProject`
      : '/stacks/add';
    const key = scopedDraftKey(
      importing ? `stack:import:${platform}:photos:ComposeProject` : 'stack:new',
      token,
      'http://localhost',
    )!;
    const open = () => renderCitadel(<StackForm mode="add" />, { route, auth: { accessToken: token } });
    try {
      const first = open();
      if (!importing) {
        await first.user.click(screen.getByRole('combobox', { name: 'Platform' }));
        await first.user.click(screen.getByRole('option', { name: /Local Docker/ }));
      }
      await first.user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
      await first.user.click(screen.getByRole('option', { name: /Host files/ }));
      fireEvent.change(screen.getByLabelText('Profiles'), { target: { value: 'private-profile' } });
      await first.user.type(screen.getByLabelText('Compose file on host'), path);
      expect(JSON.parse(localStorage.getItem(key)!).update.hostPath).toBe(path);
      expect(localStorage.getItem(key)).not.toContain('private-profile');
      first.unmount();

      const second = open();
      expect(await screen.findByLabelText('Compose file on host')).toHaveValue(path);
      expect(screen.getByLabelText('Profiles')).toHaveValue('');
      expect(screen.getAllByRole('button', { name: importing ? 'Import Project' : 'Link Stack' })[0]).toBeDisabled();
      expect(savePrivate).not.toHaveBeenCalled();
      await second.user.click(screen.getByRole('button', { name: 'Discard draft' }));
      expect(localStorage.getItem(key)).toBeNull();
      expect(screen.queryByLabelText('Compose file on host')).toBeNull();
    } finally {
      reader.emptyRoots = false;
    }
  },
);

it('preserves the typed path through temporary discovery failures without reloading the project', async () => {
  reader.emptyRoots = true;
  savePrivate.mockReset();
  const key = scopedDraftKey('stack:new', token, 'http://localhost')!;
  try {
    const { user, rerender } = renderCitadel(<StackForm mode="add" />, {
      route: '/stacks/add',
      auth: { accessToken: token },
    });
    await user.click(screen.getByRole('combobox', { name: 'Platform' }));
    await user.click(screen.getByRole('option', { name: /Local Docker/ }));
    await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
    await user.click(screen.getByRole('option', { name: /Host files/ }));
    const path = '/opt/photos/compose.yaml';
    fireEvent.change(screen.getByLabelText('Compose file on host'), { target: { value: path } });
    for (const status of [409, 503]) {
      reader.rootErrorStatus = status;
      rerender(<StackForm mode="add" />);
      expect(screen.queryByLabelText('Compose file on host')).toBeNull();
      expect(JSON.parse(localStorage.getItem(key)!).update.hostPath).toBe(path);
      reader.rootErrorStatus = 0;
      rerender(<StackForm mode="add" />);
      expect(screen.getByLabelText('Compose file on host')).toHaveValue(path);
    }
    expect(savePrivate).not.toHaveBeenCalled();
  } finally {
    reader.emptyRoots = false;
    reader.rootErrorStatus = 0;
  }
});

it('forgets a saved path on permission loss without discarding the other Stack settings', async () => {
  reader.emptyRoots = true;
  const key = scopedDraftKey('stack:new', token, 'http://localhost')!;
  try {
    const { user, rerender } = renderCitadel(<StackForm mode="add" />, {
      route: '/stacks/add',
      auth: { accessToken: token },
    });
    await user.click(screen.getByRole('combobox', { name: 'Platform' }));
    await user.click(screen.getByRole('option', { name: /Local Docker/ }));
    await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
    await user.click(screen.getByRole('option', { name: /Host files/ }));
    fireEvent.change(screen.getByPlaceholderText('stack-name'), { target: { value: 'photos' } });
    fireEvent.change(screen.getByLabelText('Compose file on host'), { target: { value: '/opt/photos/compose.yaml' } });
    reader.rootErrorStatus = 403;
    rerender(<StackForm mode="add" />);
    expect(screen.queryByLabelText('Compose file on host')).toBeNull();
    const draft = JSON.parse(localStorage.getItem(key)!).update;
    expect(draft.name).toBe('photos');
    expect(draft).not.toHaveProperty('hostPath');
    reader.rootErrorStatus = 0;
    rerender(<StackForm mode="add" />);
    expect(screen.getByLabelText('Compose file on host')).toHaveValue('');
    fireEvent.change(screen.getByLabelText('Compose file on host'), { target: { value: '/opt/new/compose.yaml' } });
    await user.click(screen.getByRole('combobox', { name: 'Platform' }));
    await user.click(screen.getByRole('option', { name: /Remote Docker/ }));
    expect(screen.getByLabelText('Compose file on host')).toHaveValue('');
    expect(JSON.parse(localStorage.getItem(key)!).update).not.toHaveProperty('hostPath');
  } finally {
    reader.emptyRoots = false;
    reader.rootErrorStatus = 0;
  }
});

async function openHostFileForm() {
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Host files/ }));
  return { user, path: screen.getByLabelText('Compose file on host') };
}

it('clears only the saved path if file access is denied by the Host API before discovery refreshes', async () => {
  reader.emptyRoots = true;
  const key = scopedDraftKey('stack:new', token, 'http://localhost')!;
  savePrivate.mockReset().mockRejectedValueOnce({ status: 403 });
  try {
    const { user, path } = await openHostFileForm();
    fireEvent.change(screen.getByPlaceholderText('stack-name'), { target: { value: 'photos' } });
    fireEvent.change(path, { target: { value: '/opt/photos/compose.yaml' } });
    expect(JSON.parse(localStorage.getItem(key)!).update.hostPath).toBe('/opt/photos/compose.yaml');
    await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
    expect(savePrivate).toHaveBeenCalledOnce();
    await waitFor(() => expect(screen.getByLabelText('Compose file on host')).toHaveValue(''));
    const draft = JSON.parse(localStorage.getItem(key)!).update;
    expect(draft.name).toBe('photos');
    expect(draft).not.toHaveProperty('hostPath');
    fireEvent.change(path, { target: { value: '/opt/new/compose.yaml' } });
    expect(path).toHaveValue('/opt/new/compose.yaml');
  } finally {
    reader.emptyRoots = false;
  }
});

it('keeps the review for a name conflict but retires it when the project changes', async () => {
  reader.emptyRoots = true;
  const selection = {
    rootId: 'project-019f0000000070008000000000000011',
    projectName: 'photos',
    projectDirectory: 'photos',
    composePaths: ['compose.yaml'],
    envMode: 'Default',
    envFilePaths: [],
    profiles: [],
    destroyBeforeDeploy: false,
  };
  const files = [{ path: 'compose.yaml', role: 'compose', present: true, readOnly: true, content: 'services: {}' }];
  savePrivate
    .mockReset()
    .mockResolvedValueOnce({ data: { selection, services: ['web'], files, needsName: false, canRender: true } })
    .mockResolvedValueOnce({ data: { linkReviewId: 'old', candidates: [], incomplete: false, binds: [], files } })
    .mockRejectedValueOnce({ status: 409, error: { type: 'stack_name_conflict', detail: 'Name already in use.' } })
    .mockRejectedValueOnce({ status: 409, error: { detail: 'The project changed.' } });
  try {
    const { user, path } = await openHostFileForm();
    fireEvent.change(screen.getByPlaceholderText('stack-name'), { target: { value: 'photos' } });
    fireEvent.change(path, { target: { value: '/opt/photos/compose.yaml' } });
    await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
    await user.click(await screen.findByRole('button', { name: 'Review selection' }));
    await screen.findByText('Ready to link');
    await user.click(screen.getAllByRole('button', { name: 'Link Stack' })[0]);
    expect(savePrivate).toHaveBeenCalledTimes(3);
    expect(screen.getByText('Ready to link')).toBeVisible();
    expect(screen.getByLabelText('Compose editor')).toHaveValue('services: {}');
    fireEvent.change(screen.getByPlaceholderText('stack-name'), { target: { value: 'family' } });
    await user.click(screen.getAllByRole('button', { name: 'Link Stack' })[0]);
    await screen.findByText('Load the Compose file again to review the current inputs.');
    expect(savePrivate.mock.calls[3][0].data).toMatchObject({ name: 'family', hostReviewId: 'old' });
    expect(screen.queryByText('Ready to link')).toBeNull();
    expect(screen.queryByLabelText('Compose editor')).toBeNull();
    expect(screen.getAllByRole('button', { name: 'Link Stack' })[0]).toBeDisabled();
    expect(path).toHaveValue('/opt/photos/compose.yaml');
    expect(screen.getByRole('button', { name: 'Load Compose file' })).toBeEnabled();
  } finally {
    reader.emptyRoots = false;
  }
});

it('aborts a superseded file read and ignores a late response even if the path changes back', async () => {
  reader.emptyRoots = true;
  let finish!: () => void;
  const promise = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const files = [{ role: 'compose', path: 'compose.yaml', present: true, content: 'services: {} # stale' }];
  const selection = { rootId: 'old', projectName: 'photos' };
  savePrivate.mockReset().mockReturnValueOnce(promise.then(() => ({ data: { selection, services: [], files } })));
  try {
    const { user, path } = await openHostFileForm();
    fireEvent.change(path, { target: { value: '/opt/photos/compose.yaml' } });
    await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
    expect(savePrivate).toHaveBeenCalledOnce();
    const { signal } = savePrivate.mock.calls[0][0].params;
    expect(signal.aborted).toBe(false);
    fireEvent.change(path, { target: { value: '/opt/music/compose.yaml' } });
    expect(signal.aborted).toBe(true);
    fireEvent.change(path, { target: { value: '/opt/photos/compose.yaml' } });
    await act(async () => finish());
    expect(screen.queryByLabelText('Compose editor')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Review selection' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Load Compose file' })).toBeEnabled();
  } finally {
    reader.emptyRoots = false;
  }
});

it('keeps the preview and review open past five minutes and links only the reviewed selection', async () => {
  reader.emptyRoots = true;
  try {
    const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
    await user.click(screen.getByRole('combobox', { name: 'Platform' }));
    await user.click(screen.getByRole('option', { name: /Local Docker/ }));
    const picker = () => screen.getByRole('combobox', { name: 'Stack Source' });
    await user.click(picker());
    const option = screen.getByRole('option', { name: /Host files/ });
    expect(option).toHaveTextContent('Link the stack to Compose files on the Docker host.');
    await user.click(option);
    expect(screen.queryByLabelText('Parent directory on the Docker host')).toBeNull();
    const path = '/mnt/storage/compose/photos/compose.yaml';
    const file = screen.getByRole('textbox', { name: 'Compose file on host' });
    await user.type(file, path);
    await user.type(screen.getByPlaceholderText('stack-name'), 'family');
    const selection = {
      rootId: 'project-019f0000000070008000000000000011',
      projectName: 'photos',
      projectDirectory: 'photos',
      composePaths: ['compose.yaml'],
      envMode: 'Default',
      envFilePaths: [],
      profiles: [],
      destroyBeforeDeploy: false,
    };
    const yaml = 'services: { web: { image: private-preview-only } }';
    const files = [{ path: 'compose.yaml', role: 'compose', present: true, readOnly: true, content: yaml }];
    savePrivate.mockReset();
    savePrivate
      .mockResolvedValueOnce({ data: { selection, services: ['web'], files, canRender: false, needsName: false } })
      .mockResolvedValueOnce({
        data: { linkReviewId: 'review-1', candidates: [], incomplete: false, binds: [], files },
      })
      .mockResolvedValueOnce({ data: { id: 'linked' } });
    vi.useFakeTimers();
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Load Compose file' }));
    });
    act(() => {
      vi.advanceTimersByTime(6 * 60 * 1000);
    });
    expect(savePrivate).toHaveBeenCalledWith({
      platformId: '019f0000-0000-7000-8000-000000000011',
      params: { signal: expect.any(AbortSignal) },
      data: expect.objectContaining({ path, envMode: 'Default' }),
    });
    expect(screen.getByText('web')).toBeVisible();
    expect(screen.getByLabelText('Compose editor')).toHaveValue(yaml);
    expect(screen.getByLabelText('Compose editor')).toHaveAttribute('readonly');
    const link = screen.getAllByRole('button', { name: 'Link Stack' })[0];
    expect(link).toBeDisabled();
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Review selection' }));
    });
    act(() => {
      vi.advanceTimersByTime(6 * 60 * 1000);
    });
    vi.useRealTimers();
    expect(screen.getByText('Ready to link')).toBeVisible();
    expect(screen.queryByText(/within five minutes/i)).toBeNull();
    expect(link).toBeEnabled();
    const key = scopedDraftKey('stack:new', token, 'http://localhost')!;
    expect(JSON.parse(localStorage.getItem(key)!).update.hostPath).toBe(path);
    expect(localStorage.getItem(key)).not.toContain('review-1');
    expect(localStorage.getItem(key)).not.toContain(selection.rootId);
    expect(JSON.stringify(localStorage)).not.toContain('private-preview-only');
    expect(JSON.stringify(sessionStorage)).not.toContain('private-preview-only');
    await user.click(link);
    expect(JSON.stringify(savePrivate.mock.calls)).not.toContain('private-preview-only');
    expect(savePrivate).toHaveBeenLastCalledWith({
      data: expect.objectContaining({ hostReviewId: 'review-1', spec: expect.objectContaining(selection) }),
    });
    expect(JSON.stringify(savePrivate.mock.lastCall)).not.toContain('/mnt/storage');
    expect(localStorage.getItem(key)).toBeNull();
  } finally {
    vi.useRealTimers();
    reader.emptyRoots = false;
  }
});

it('shares Stack sections and shows the Host automation limits without restoring a draft', async () => {
  reader.emptyRoots = true;
  try {
    const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
    await user.click(screen.getByRole('combobox', { name: 'Platform' }));
    await user.click(screen.getByRole('option', { name: /Local Docker/ }));
    await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
    await user.click(screen.getByRole('option', { name: /Host files/ }));
    const menu = within(screen.getByRole('navigation', { name: 'Form sections' }));
    const sectionNames = (section: HTMLElement) =>
      within(section)
        .getAllByRole('link')
        .map((link) => link.textContent);
    expect(sectionNames(menu.getByText('General').parentElement!)).toEqual(
      expect.arrayContaining(['Host files', 'Container Registry', 'Build Images', 'Auto Update']),
    );
    expect(sectionNames(menu.getByText('Advanced').closest('details')!)).toEqual([
      'Compose Settings',
      'Drift Management',
      'Pre Deploy',
      'Post Deploy',
      'Destroy',
    ]);
    expect(screen.queryByText(/restored your settings/i)).toBeNull();
    expect(screen.getByRole('heading', { name: 'Advanced' })).toBeVisible();
    expect(screen.getByLabelText('Profiles').closest('details')).toBeNull();
    expect(screen.getByRole('combobox', { name: 'Auto Update' })).toBeDisabled();
    expect(screen.getByRole('combobox', { name: 'Mode' })).toBeDisabled();
    expect(screen.getByRole('combobox', { name: 'Mode' })).toHaveTextContent('Disabled');
    expect(screen.getByRole('switch', { name: 'Destroy' })).toBeDisabled();
  } finally {
    reader.emptyRoots = false;
  }
});

it('replaces a stale Host review with the selected registry and pinned build', async () => {
  reader.emptyRoots = true;
  const path = '/opt/private/compose.yaml';
  const selection = {
    rootId: 'project-019f0000000070008000000000000011',
    projectName: 'photos',
    projectDirectory: 'private',
    composePaths: ['compose.yaml'],
    envMode: 'Default',
    envFilePaths: [],
    profiles: [],
    destroyBeforeDeploy: false,
  };
  savePrivate.mockReset();
  savePrivate
    .mockResolvedValueOnce({ data: { selection, services: ['web'], files: [], needsName: false, canRender: true } })
    .mockResolvedValueOnce({ data: { linkReviewId: 'before', candidates: [], incomplete: false, binds: [] } })
    .mockResolvedValueOnce({ data: { linkReviewId: 'after', candidates: [], incomplete: false, binds: [] } })
    .mockResolvedValueOnce({ data: { id: 'saved' } });
  try {
    const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
    await user.click(screen.getByRole('combobox', { name: 'Platform' }));
    await user.click(screen.getByRole('option', { name: /Local Docker/ }));
    await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
    await user.click(screen.getByRole('option', { name: /Host files/ }));
    fireEvent.change(screen.getByPlaceholderText('stack-name'), { target: { value: 'photos' } });
    const registry = screen.getByRole('combobox', { name: 'Container Registry' });
    expect(registry).toBeDisabled();
    fireEvent.change(screen.getByLabelText('Compose file on host'), { target: { value: path } });
    fireEvent.click(screen.getByText('Load Compose file'));
    const review = await screen.findByRole('button', { name: 'Review selection' });
    fireEvent.click(review);
    await screen.findByText('Ready to link');
    const link = screen.getAllByRole('button', { name: 'Link Stack' })[0];
    expect(link).toBeEnabled();
    await user.click(registry);
    await user.click(await screen.findByRole('option', { name: 'Private registry' }));
    expect(link).toBeDisabled();
    expect(screen.queryByText('Ready to link')).toBeNull();
    fireEvent.click(screen.getByText('Use a published image'));
    expect(review).toBeDisabled();
    expect(screen.getByText('Enter the Compose service name.')).toBeVisible();
    fireEvent.change(screen.getByLabelText('Compose service'), { target: { value: 'web' } });
    await user.click(screen.getByRole('combobox', { name: 'Build' }));
    await user.click(screen.getByRole('option', { name: /Web build/ }));
    await user.click(screen.getByRole('combobox', { name: 'Published build' }));
    expect(screen.queryByText('Redeploy on success')).toBeNull();
    expect(screen.queryByRole('option', { name: /bbbbbbbbbbbb/ })).toBeNull();
    await user.click(screen.getByRole('option', { name: 'example.test/org/web:v1 · aaaaaaaaaaaa' }));
    fireEvent.click(review);
    await screen.findByText('Ready to link');
    expect(link).toBeEnabled();
    const reference = 'example.test/org/web@sha256:' + 'a'.repeat(64);
    expect(JSON.stringify(localStorage)).not.toContain('registry-id');
    expect(JSON.stringify(localStorage)).not.toContain(reference);
    expect(JSON.stringify(localStorage)).toContain(path);
    expect(JSON.stringify(localStorage)).not.toContain('run-id');
    await user.click(link);
    const prebuilt = [{ service: 'web', projectId: 'project-id', runId: 'run-id', reference }];
    const spec = { ...selection, $type: 'Host', images: { registryId: 'registry-id', prebuilt } };
    expect(savePrivate.mock.calls[2][0].data.selection).toEqual(spec);
    const payload = savePrivate.mock.calls[3][0].data;
    expect(payload.hostReviewId).toBe('after');
    expect(payload.spec).toEqual(spec);
    expect(payload).not.toHaveProperty('driftPolicy');
  } finally {
    reader.emptyRoots = false;
  }
});

it('hands a private path to import once and discards it on a rejected permission refresh', async () => {
  reader.emptyRoots = true;
  const path = '/opt/photos/compose.yaml';
  const selection = {
    rootId: 'project-019f0000000070008000000000000011',
    projectName: 'photos',
    projectDirectory: 'photos',
    composePaths: ['compose.yaml'],
    envMode: 'Default',
    envFilePaths: [],
    profiles: [],
    destroyBeforeDeploy: false,
  };
  savePrivate.mockReset();
  savePrivate
    .mockResolvedValueOnce({ data: { selection, services: ['web'], files: [], needsName: false, canRender: true } })
    .mockRejectedValueOnce({ status: 409, error: { detail: 'Project already in use.' } })
    .mockResolvedValueOnce({ data: { previewFingerprint: 'yes', issues: [] } });
  try {
    const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
    await user.click(screen.getByRole('combobox', { name: 'Platform' }));
    await user.click(screen.getByRole('option', { name: /Local Docker/ }));
    await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
    await user.click(screen.getByRole('option', { name: /Host files/ }));
    await user.type(screen.getByLabelText('Compose file on host'), path + '{Enter}');
    await user.click(await screen.findByRole('button', { name: 'Review selection' }));
    await user.click(await screen.findByRole('button', { name: 'Import Stack' }));
    expect(await screen.findByLabelText('Compose project name')).toHaveValue('photos');
    expect(screen.getByLabelText('Compose file on host')).toHaveValue(path);
    expect(screen.queryByText('web')).toBeNull();
    reader.rootErrorStatus = 403;
    fireEvent.change(screen.getByPlaceholderText('stack-name'), { target: { value: 'family' } });
    expect(screen.queryByLabelText('Compose file on host')).toBeNull();
    reader.rootErrorStatus = 0;
    fireEvent.change(screen.getByPlaceholderText('stack-name'), { target: { value: 'family2' } });
    expect(screen.getByLabelText('Compose file on host')).toHaveValue('');
    expect(JSON.stringify(localStorage)).not.toContain(path);
  } finally {
    reader.emptyRoots = false;
    reader.rootErrorStatus = 0;
  }
});

it('discards late Host import comparisons and cancels confirmation when access changes', async () => {
  let finish!: () => void;
  const pending = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const result = { data: { previewFingerprint: 'validated', issues: [], services: [] } };
  savePrivate
    .mockReset()
    .mockReturnValueOnce(pending.then(() => result))
    .mockResolvedValueOnce(result);
  const { user } = renderCitadel(<StackForm mode="add" />, {
    route:
      '/stacks/add?importPlatform=019f0000-0000-7000-8000-000000000011&importProject=photos&importKind=ComposeProject',
    auth: { accessToken: token },
  });
  await user.click(await screen.findByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Host files/ }));
  await user.type(screen.getByLabelText('Project directory'), 'photos');
  await user.type(screen.getByLabelText(/Compose files in order/), 'compose.yaml');
  const compare = async () => {
    await user.click(screen.getByRole('button', { name: 'Use selection' }));
    await user.click(screen.getAllByRole('button', { name: 'Import Project' })[0]);
  };
  await compare();
  expect(savePrivate).toHaveBeenCalledOnce();
  const { signal } = savePrivate.mock.calls[0][0].params;
  expect(signal.aborted).toBe(false);
  expect(screen.getAllByRole('button', { name: 'Import Project' })[0]).toBeDisabled();
  await user.type(screen.getByLabelText('Working directory'), '.');
  expect(signal.aborted).toBe(true);
  await act(async () => finish());
  expect(screen.queryByText('Source comparison')).toBeNull();

  await compare();
  expect(await screen.findByText('Source comparison')).toBeInTheDocument();
  expect(screen.getByRole('dialog')).toBeInTheDocument();
  const name = screen.getByPlaceholderText('stack-name');
  try {
    reader.rootErrorStatus = 403;
    fireEvent.change(name, { target: { value: 'family' } });
    expect(screen.queryByText('Source comparison')).toBeNull();
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(savePrivate).toHaveBeenCalledTimes(2);
  } finally {
    reader.rootErrorStatus = 0;
  }
});

it('discards shared projects and their selected inputs when discovery is denied', async () => {
  savePrivate
    .mockReset()
    .mockResolvedValueOnce({
      data: { candidates: [{ directory: 'private-photos', files: ['compose.yaml'] }], incomplete: false },
    })
    .mockRejectedValueOnce({ status: 403 });
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Host files/ }));
  const discover = screen.getByRole('button', { name: 'Find projects' });
  await user.click(discover);
  await user.click(await screen.findByRole('button', { name: /private-photos/ }));
  expect(screen.getByLabelText('Project directory')).toHaveValue('private-photos');
  await user.click(discover);
  await waitFor(() => expect(screen.getByLabelText('Project directory')).toHaveValue(''));
  expect(screen.queryByRole('button', { name: /private-photos/ })).toBeNull();
  expect(screen.getByLabelText(/Compose files in order/)).toHaveValue('');
  expect(screen.getByLabelText('Compose project name')).toHaveValue('');
  expect(screen.getByRole('button', { name: 'Review selection' })).toBeDisabled();
});

it('explains where shared roots are configured when an operator has no eligible directories', async () => {
  reader.emptyRoots = true;
  reader.operator = true;
  try {
    const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
    await user.click(screen.getByRole('combobox', { name: 'Platform' }));
    await user.click(screen.getByRole('option', { name: /Local Docker/ }));
    await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
    await user.click(screen.getByRole('option', { name: /Host files/ }));
    expect(screen.getByText(/CITADEL_STACK_HOST_ROOTS in the Core environment file/)).toBeVisible();
    expect(screen.queryByLabelText('Compose file on host')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Add directory' })).toBeNull();
  } finally {
    reader.emptyRoots = false;
    reader.operator = false;
  }
});

it('keeps Host setup and Web Editor available when HTTP permits only directory discovery', async () => {
  reader.metadataOnly = true;
  try {
    const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
    await user.click(screen.getByRole('combobox', { name: 'Platform' }));
    await user.click(screen.getByRole('option', { name: /Local Docker/ }));
    const picker = () => screen.getByRole('combobox', { name: 'Stack Source' });
    await user.click(picker());
    await user.click(screen.getByRole('option', { name: /Host files/ }));
    expect(screen.getByText('apps', { selector: 'li code' })).toBeVisible();
    expect(screen.getByText('Connect locally or use HTTPS to link files')).toBeVisible();
    expect(screen.queryByText('Add another directory')).toBeNull();
    expect(screen.queryByLabelText('Project directory')).toBeNull();
    await user.click(picker());
    await user.click(screen.getByRole('option', { name: /Web Editor/ }));
    expect(screen.getByRole('textbox', { name: 'Compose editor' })).toHaveValue(standaloneStarter);
  } finally {
    reader.metadataOnly = false;
  }
});

it('distinguishes a secure connection requirement from missing permissions', async () => {
  reader.rootErrorStatus = 403;
  reader.rootErrorType = 'secure_connection_required';
  try {
    const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
    await user.click(screen.getByRole('combobox', { name: 'Platform' }));
    await user.click(screen.getByRole('option', { name: /Local Docker/ }));
    await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
    await user.click(screen.getByRole('option', { name: /Host files/ }));
    expect(screen.getByText('Secure connection required')).toBeVisible();
    expect(screen.queryByText('Check the Local Docker socket.')).toBeNull();
    expect(screen.queryByLabelText('Parent directory on the Docker host')).toBeNull();
    expect(screen.queryByLabelText('Project directory')).toBeNull();
  } finally {
    reader.rootErrorStatus = 0;
    reader.rootErrorType = '';
  }
});

it('allows choosing Host files before the platform and only enables compatible platforms', async () => {
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  const source = screen.getByRole('combobox', { name: 'Stack Source' });
  await user.click(source);
  const host = screen.getByRole('option', { name: /Host files/ });
  expect(host).toHaveTextContent('Link the stack to Compose files on the Docker host.');
  expect(host).not.toHaveAttribute('aria-disabled', 'true');
  await user.click(host);
  expect(screen.getByText('Select a Linux Standalone platform to load Host files.')).toBeVisible();
  expect(screen.queryByText('Unsupported platform')).not.toBeInTheDocument();
  expect(screen.queryByLabelText('Project directory')).not.toBeInTheDocument();
  expect(screen.getAllByRole('button', { name: 'Link Stack' })[0]).toBeDisabled();

  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  expect(screen.getByRole('option', { name: /Production Swarm/ })).toHaveAttribute('aria-disabled', 'true');
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  expect(screen.getByLabelText('Project directory')).toBeVisible();
  expect(screen.queryByText('Select a Linux Standalone platform to load Host files.')).toBeNull();

  await user.click(source);
  await user.click(screen.getByRole('option', { name: /Git/ }));
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  expect(screen.getByRole('option', { name: /Production Swarm/ })).not.toHaveAttribute('aria-disabled', 'true');
});

it('shows why Host files are disabled for Swarm', async () => {
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add' });
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Production Swarm/ }));
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  const option = screen.getByRole('option', { name: /Host files/ });
  expect(option).toHaveTextContent('Requires a Linux Standalone platform.');
  expect(option).toHaveAttribute('aria-disabled', 'true');
});

it.each([409, 403])('discovers Host directories only after selecting Host files (HTTP %i)', async (status) => {
  reader.rootErrorStatus = status;
  discoverRoots.mockClear();
  try {
    const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
    await user.click(screen.getByRole('combobox', { name: 'Platform' }));
    await user.click(screen.getByRole('option', { name: /Local Docker/ }));
    expect(discoverRoots).not.toHaveBeenCalled();
    expect(screen.queryByText('Check the Local Docker socket.')).not.toBeInTheDocument();
    await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
    await user.click(screen.getByRole('option', { name: /Host files/ }));
    expect(discoverRoots).toHaveBeenCalledWith('019f0000-0000-7000-8000-000000000011');
    if (status === 409) {
      expect(screen.getByText('Check the Local Docker socket.')).toBeVisible();
      const retry = screen.getByRole('button', { name: 'Retry Host discovery' });
      expect(retry).toHaveAttribute('type', 'button');
      retryRoots.mockClear();
      await user.click(retry);
      expect(retryRoots).toHaveBeenCalledOnce();
    } else {
      expect(screen.queryByRole('button', { name: 'Retry Host discovery' })).not.toBeInTheDocument();
      expect(screen.queryByText('Host sources unavailable')).not.toBeInTheDocument();
      expect(screen.getByText('Insufficient permissions')).toBeVisible();
      expect(screen.queryByText('Check the Local Docker socket.')).not.toBeInTheDocument();
      expect(screen.queryByLabelText('Parent directory on the Docker host')).not.toBeInTheDocument();
    }
    expect(screen.queryByLabelText('Project directory')).not.toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Stack Source' })).toBeEnabled();
  } finally {
    reader.rootErrorStatus = 0;
  }
});

it('discards Host input when the root refresh fails with cached roots', async () => {
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Host/ }));
  await user.type(screen.getByLabelText('Project directory'), 'photos');
  const name = screen.getByPlaceholderText('stack-name');
  try {
    reader.rootErrorStatus = 409;
    fireEvent.change(name, { target: { value: 'family' } });
    expect(screen.getByText('Check the Local Docker socket.')).toBeInTheDocument();
    expect(screen.queryByLabelText('Project directory')).not.toBeInTheDocument();
    expect(screen.queryByText('No eligible Host sources on this Platform.')).not.toBeInTheDocument();
  } finally {
    reader.rootErrorStatus = 0;
  }
  fireEvent.change(name, { target: { value: 'family2' } });
  expect(screen.getByLabelText('Project directory')).toHaveValue('');
});

it('links only a reviewed Host selection and keeps private inputs out of Stack drafts', async () => {
  savePrivate.mockReset();
  savePrivate
    .mockResolvedValueOnce({
      data: { candidates: [{ directory: 'private-photos', files: ['compose.yaml'] }], incomplete: false },
    })
    .mockResolvedValueOnce({ data: { linkReviewId: 'review-1', candidates: [], incomplete: false, binds: [] } })
    .mockResolvedValueOnce({ data: { id: 'linked' } });
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  await user.type(screen.getByPlaceholderText('stack-name'), 'family');
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Host/ }));
  expect(screen.queryByRole('textbox', { name: 'Compose editor' })).not.toBeInTheDocument();
  const links = screen.getAllByRole('button', { name: 'Link Stack' });
  for (const link of links) expect(link).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Find projects' }));
  await user.click(await screen.findByRole('button', { name: /private-photos/ }));
  await user.click(screen.getByRole('button', { name: 'Review selection' }));
  await screen.findByText('Ready to link');
  for (const link of links) expect(link).toBeEnabled();
  expect(JSON.stringify(localStorage)).not.toContain('private-photos');
  await user.click(links[0]);
  expect(savePrivate).toHaveBeenLastCalledWith({
    data: expect.objectContaining({
      name: 'family',
      stackSource: 'Host',
      hostReviewId: 'review-1',
      spec: expect.objectContaining({ $type: 'Host', projectDirectory: 'private-photos' }),
    }),
  });
});
