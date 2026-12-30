import { webcrypto } from 'node:crypto';
import { useState } from 'react';
import { StackFiles } from '@/components/custom/workload-files';
import { StackForm } from './form';
import { ImportDialog } from '../import-dialog';
import { renderCitadel, renderCitadelRoutes } from '@/test/render-citadel';
import standaloneStarter from './standalone-starter.yaml?raw';
import swarmStarter from './swarm-starter.yaml?raw';
import { PlatformType } from '@/api/generated/api.types';
import { act, screen, fireEvent, waitFor, within } from '@testing-library/react';
import { Routes, Route } from 'react-router';
import { AuthContext, useAuthContext } from '@/features/auth/auth-context';
import { scopedDraftKey } from '@/lib/form-drafts';
import { ResourceFormActionContext } from '@/lib/context/resource-form';

const credentials = {
  credentials: [
    {
      id: 'key',
      name: 'Stack key',
      method: 'SopsAge',
      usage: 'Sops',
      canUse: true,
      destination: '',
      materialRevision: 1,
    },
  ],
  capabilities: {},
};
const live = { version: 12, loading: false, saving: false, hostChanged: false };
const reader = { active: false, reveal: false, admin: true, host: false, createHost: false, shared: false };
const savePrivate = vi.hoisted(() => vi.fn());
const sopsReview = vi.hoisted(() => vi.fn());
const hostHint = vi.hoisted(() => vi.fn());
const { createStack, updateStack, validateImport, importProject } = vi.hoisted(() => ({
  updateStack: vi.fn(),
  createStack: vi.fn(),
  validateImport: vi.fn(),
  importProject: vi.fn(),
}));

vi.mock('@/lib/hooks', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/hooks')>()),
  useMutate: (key: string) => ({
    mutateAsync:
      key === 'validateComposeProjectImportDraft'
        ? validateImport
        : key === 'importComposeProject'
          ? importProject
          : key === 'createStack'
            ? createStack
            : key === 'updateStack'
              ? updateStack
              : vi.fn(),
    savePrivate: (request: { data?: { action?: string } }) =>
      key === 'reviewStackSops'
        ? sopsReview(request)
        : request.data?.action === 'Hint'
          ? hostHint(request)
          : savePrivate(request),
    isPending: false,
  }),
  useSaveResource: ({
    mode,
    onCreate,
    onUpdate,
  }: {
    mode: string;
    onCreate: () => Promise<void>;
    onUpdate: () => Promise<void>;
  }) => ({ save: mode === 'add' ? onCreate : onUpdate, isPending: live.saving }),
  useRead: (key: string, params: { stackId?: string; projectName?: string; platformId?: string } = {}) => {
    if (key === 'getComposeProjectImportDraft' && params.projectName)
      return {
        data: {
          data: {
            source: { platformId: params.platformId, projectName: params.projectName, services: [] },
            draft: { name: params.projectName, platformId: params.platformId },
            importKind: 'ComposeProject',
            issues: [],
          },
        },
      };
    if (key.startsWith('getStack') && !params?.stackId) return { data: undefined };
    if (params.stackId === 'shared' && key === 'getStackFiles') {
      return live.loading
        ? { isFetching: true }
        : { data: { data: [{ path: 'b.conf', kind: 'Config', content: 'other editor', revision: 'b' }] } };
    }
    if (params.stackId === 'git' || params.stackId === 'git-unbound') {
      const unbound = params.stackId === 'git-unbound';
      if (key === 'getStackConfig')
        return {
          data: {
            data: {
              id: params.stackId,
              name: 'voting-app',
              stackSource: 'Git',
              platformId: 'p',
              rowVersion: live.version,
              spec: {
                $type: 'Git',
                gitRepoId: 'repo',
                branch: 'main',
                composePaths: ['compose.yaml'],
                ...(unbound && { sops: { files: [{ path: '.env' }], credentialId: null } }),
                fileSetId: reader.reveal ? 'set' : undefined,
              },
            },
          },
        };
      if (key === 'getStack')
        return {
          data: {
            data: {
              status: unbound ? 'Created' : 'Healthy',
              capabilities: {
                canWriteFiles: true,
                canViewResourceBindings: true,
                canRevealPrivateEnvFiles: unbound || reader.reveal,
              },
              source: unbound ? undefined : { gitRepositoryId: 'repo', resolvedCommitSha: 'b'.repeat(40) },
            },
          },
        };
    }
    if (key === 'getGitRepository') return { data: { data: { id: 'repo', name: 'demo-stacks' } } };
    if (key === 'getGitRepositoryRefs')
      return { data: { data: { refs: [{ branch: 'main', resolvedCommitSha: 'a'.repeat(40) }] } } };
    if (key === 'discoverGitRepositoryComposeProjects')
      return {
        data: { data: { projects: [{ composePaths: ['compose.yaml', 'override.yaml'], envFilePaths: ['dev.env'] }] } },
        isSuccess: true,
        refetch: vi.fn(),
      };
    if (
      key === 'lookup' &&
      'query' in params &&
      (params.query as { TargetResourceType: string }).TargetResourceType === 'GitRepository'
    )
      return { data: { data: [{ id: 'repo', name: 'demo-stacks' }] } };
    if (key === 'getStackConfig' && params.stackId === 'host') {
      return {
        data: {
          data: {
            id: 'host',
            name: 'photos',
            platformId: 'p',
            stackSource: 'Host',
            filesPending: true,
            rowVersion: live.version,
            spec: {
              $type: 'Host',
              projectName: 'photos',
              revision: 'previous',
              changedFiles: live.hostChanged ? ['compose.yaml'] : [],
              envFilePath: null,
              host: {
                directory: '/opt/apps/photos',
                composePaths: ['compose.yaml'],
                envMode: 'Default',
                envFilePaths: [],
                profiles: [],
              },
            },
          },
        },
      };
    }
    const values: Record<string, unknown> = {
      getSopsAvailability: { ready: true, revision: 'tool' },
      listCredentials: credentials,
      getCurrentProfile: {
        authentication: { isSharedAccount: reader.shared },
        authorization: { isAdministrator: reader.admin, canCreateHostStack: reader.admin || reader.createHost },
      },
      getPlatfom: { capabilities: { canManageHostStackFiles: reader.host } },
      getStackConfig: {
        id: 'existing',
        name: 'counter',
        platformId: '019f0000-0000-7000-8000-000000000011',
        stackSource: 'WebEditor',
        stackUpdateState: { $type: 'WebEditor', recreateStackOnNewImageState: { autoUpdateStates: [] } },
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
            capabilities: { canManageHostStackFiles: reader.host },
          },
          {
            id: '019f0000-0000-7000-8000-000000000012',
            name: 'Windows Docker',
            type: PlatformType.Docker,
            platformDescriptor: { $type: 'Docker', osType: 'windows' },
          },
        ],
      },
      listBuildProjects: { projects: [] },
      lookup: [],
    };
    const data = values[key];
    return { data: data ? { data } : undefined, isFetching: false };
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
  MonacoToArrayEditor: ({ helperText, onEditor }: { helperText: string; onEditor?: (editor: unknown) => void }) => {
    const [content, setContent] = useState(helperText);
    const [editor] = useState(() => {
      let text = helperText;
      const model = {
        getLinesContent: () => text.split('\n'),
        getFullModelRange: () => ({ collapseToEnd: () => ({ startColumn: 2 }), getEndPosition: vi.fn() }),
      };
      return {
        getModel: () => model,
        executeEdits: (_: string, [edit]: { text: string }[]) => {
          text += edit.text;
          setContent(text);
        },
        pushUndoStop: vi.fn(),
        setPosition: vi.fn(),
        revealPositionInCenterIfOutsideViewport: vi.fn(),
      };
    });
    return onEditor ? (
      <pre
        data-testid={helperText}
        ref={(node) => {
          if (node) onEditor(editor);
        }}>
        {content}
      </pre>
    ) : null;
  },
  MonacoDiff: ({ original, modified }: { original: unknown; modified: unknown }) => (
    <output data-testid="changes">{JSON.stringify({ original, modified })}</output>
  ),
}));
vi.mock('monaco-editor', () => ({ MarkerSeverity: { Error: 8, Warning: 4 } }));

beforeEach(() => {
  sopsReview.mockReset().mockResolvedValue({ data: { files: [], revision: 'review' } });
  reader.admin = true;
  reader.host = false;
  reader.createHost = false;
  reader.shared = false;
  hostHint.mockResolvedValue({ data: { discoveryConfigured: false, projects: [] } });
});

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

it('creates a Web Editor Stack with encrypted files before a credential is bound', async () => {
  const { user, container } = renderCitadel(
    <ResourceFormActionContext.Provider value={{ mode: 'add', label: 'Create Stack' }}>
      <StackForm mode="add" />
    </ResourceFormActionContext.Provider>,
    { route: '/stacks/add', auth: { accessToken: token }, groups: { realtimeTransport: 'Disabled' } },
  );
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  await user.type(screen.getByPlaceholderText('stack-name'), 'protected');
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Web Editor/ }));
  const content = 'TAG=ENC[private]\nsops_mac=ENC[mac]';
  const file = new File([content], 'demo.enc.env');
  const input = { path: file.name, encrypted: true, services: [], role: 'project', missing: false };
  sopsReview.mockImplementation(({ data }) =>
    Promise.resolve({ data: { files: [{ ...input, names: data.test ? ['TAG'] : [] }], revision: 'review' } }),
  );
  Object.defineProperty(file, 'arrayBuffer', { value: async () => new TextEncoder().encode(content).buffer });
  await user.upload(container.querySelector<HTMLInputElement>('input[type=file]')!, file);
  const create = within(screen.getByRole('complementary')).getByRole('button', { name: 'Create Stack' });
  expect(create).toBeDisabled();
  await waitFor(() => expect(create).toBeEnabled());
  expect(screen.queryByRole('combobox', { name: 'Credential' })).toBeNull();
  expect(screen.getByText('Encrypted environment file detected')).toBeVisible();
  expect(screen.getByText('Connect an age credential in Bindings after creating the Stack.')).toBeVisible();
  expect(within(screen.getByRole('button', { name: file.name })).getByText('SOPS')).toBeVisible();
  expect(sopsReview.mock.calls.filter(([r]) => r.data.test)).toHaveLength(0);
  savePrivate.mockClear().mockResolvedValueOnce({ data: {} });
  await user.click(create);
  await waitFor(() => expect(savePrivate).toHaveBeenCalledOnce());
  expect(savePrivate.mock.calls[0][0].data.spec).toMatchObject({
    $type: 'WebEditor',
    sops: { credentialId: null, files: [{ path: file.name }] },
    files: [{ path: file.name, project: true, content }],
  });
  expect(JSON.stringify(localStorage)).not.toContain('ENC[private]');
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

it('keeps one repository browser on Add Stack and scopes discovery to each Git path editor', async () => {
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add' });
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /^Git/ }));
  const discover = screen.getByRole('button', { name: 'Discover Compose paths' });
  expect(discover).toBeDisabled();
  await user.click(screen.getByRole('combobox', { name: 'Git Repository' }));
  await user.click(screen.getByText('demo-stacks'));
  await user.click(screen.getByRole('combobox', { name: 'Branch' }));
  await user.click(screen.getByRole('option', { name: /main/ }));
  expect(screen.getByRole('button', { name: 'Browse' })).toBeEnabled();
  expect(screen.queryByText('Source files')).toBeNull();
  expect(screen.getByRole('button', { name: 'Add environment file' })).toBeVisible();
  expect(screen.queryByText('a'.repeat(40))).toBeNull();
  await user.click(discover);
  expect(screen.queryByRole('button', { name: 'Add dev.env' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Add compose.yaml' }));
  await user.click(discover);
  expect(screen.getByRole('button', { name: 'Added compose.yaml' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Add override.yaml' }));
  await user.click(screen.getByRole('button', { name: 'Discover environment files' }));
  await user.click(screen.getByRole('button', { name: 'Add dev.env' }));
  await user.click(discover);
  expect(screen.getByRole('button', { name: 'Added override.yaml' })).toBeDisabled();
  expect(screen.getByTestId('# compose.yml').textContent).toBe('# compose.yml\ncompose.yaml\noverride.yaml');
  expect(screen.getByTestId('# .env').textContent).toBe('# .env\ndev.env');
});

it('allows a platform move for an undeployed Git Stack with a saved unbound SOPS file', async () => {
  const { user } = mountEdit('git-unbound');
  const platform = screen.getByRole('combobox', { name: 'Platform' });
  expect(screen.getByText('Encrypted environment file detected')).toBeVisible();
  await user.click(platform);
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  expect(platform).toHaveTextContent('Local Docker');
  await user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
  expect(updateStack).toHaveBeenCalledWith({
    stackId: 'git-unbound',
    data: { platformId: '019f0000-0000-7000-8000-000000000011', rowVersion: live.version, spec: { $type: 'Git' } },
  });
});

it('allows a settings save after reverting a Git pin when SOPS review is unavailable', async () => {
  sopsReview.mockRejectedValue({ error: { detail: 'Git snapshot unavailable' } });
  mountEdit('git-unbound');
  const pin = screen.getByRole('textbox', { name: 'Pin Commit SHA' });
  fireEvent.change(screen.getByRole('textbox', { name: 'Project name' }), { target: { value: 'demo' } });
  const save = () => screen.getAllByRole('button', { name: 'Save' })[0];
  fireEvent.change(pin, { target: { value: 'c'.repeat(40) } });
  await waitFor(() => expect(sopsReview).toHaveBeenCalled());
  expect(save()).toBeDisabled();
  fireEvent.change(pin, { target: { value: '' } });
  expect(save()).toBeEnabled();
});

it('offers a comparison only for distinct deployed and selected Git commits', () => {
  mountEdit('git');
  expect(screen.getByRole('button', { name: /Deployed · b{12}/ })).toBeVisible();
  expect(screen.getByRole('button', { name: /Latest · a{12}/ })).toBeVisible();
  expect(screen.getByRole('button', { name: 'View changes' })).toBeVisible();
  const pin = screen.getByRole('textbox', { name: 'Pin Commit SHA' });
  fireEvent.change(pin, { target: { value: 'b'.repeat(40) } });
  expect(screen.queryByRole('button', { name: 'View changes' })).toBeNull();
  expect(screen.queryByRole('button', { name: /Pinned ·/ })).toBeNull();
  fireEvent.change(pin, { target: { value: 'c'.repeat(40) } });
  expect(screen.getByRole('button', { name: /Pinned · c{12}/ })).toBeVisible();
  expect(screen.getByRole('button', { name: 'View changes' })).toBeVisible();
});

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

it.each(['existing', 'git'])('separates changed files from settings before saving %s', async (id) => {
  reader.reveal = true;
  try {
    const original = {
      path: 'saved.env',
      kind: 'Environment',
      project: false,
      revision: 'saved',
      content: 'APP=before',
    };
    const read = vi.fn().mockResolvedValue({ data: [original] });
    const app = mountEdit(id);
    app.apiClient.api.getStackFiles = read;
    if (id === 'existing') {
      fireEvent.change(screen.getByDisplayValue('services: {}'), { target: { value: 'services: {} # changed' } });
      await app.user.click(screen.getByRole('button', { name: 'saved.env' }));
    }
    fireEvent.change(await screen.findByDisplayValue('APP=before'), { target: { value: 'APP=after' } });
    const setting =
      id === 'git'
        ? screen.getByRole('textbox', { name: 'Pin Commit SHA' })
        : screen.getByPlaceholderText('Default generated path');
    const value = id === 'git' ? 'c'.repeat(40) : 'generated.env';
    fireEvent.change(setting, { target: { value } });
    read.mockClear();
    await app.user.click(screen.getAllByRole('button', { name: 'Preview Changes' })[0]);
    const dialog = within(screen.getByRole('dialog'));
    const tabs = within(dialog.getByRole('group', { name: 'Project files' }));
    expect(tabs.getAllByRole('button')).toHaveLength(id === 'existing' ? 3 : 2);
    if (id === 'existing') {
      expect(JSON.parse(dialog.getByTestId('changes').textContent!)).toEqual({
        original: 'services: {}',
        modified: 'services: {} # changed',
      });
    }
    expect(read).not.toHaveBeenCalled();
    await app.user.click(tabs.getByRole('button', { name: 'saved.env' }));
    expect(JSON.parse((await dialog.findByTestId('changes')).textContent!)).toEqual({
      original: 'APP=before',
      modified: 'APP=after',
    });
    expect(read).toHaveBeenCalledTimes(1);
    expect(read.mock.calls[0][1]).toEqual({ revision: 'saved', download: false });
    await app.user.click(tabs.getByRole('button', { name: 'Stack settings' }));
    expect(dialog.getByTestId('changes')).toHaveTextContent(value);
    expect(dialog.getByTestId('changes')).not.toHaveTextContent(/APP=|services:|composeFile|draftId/);
    expect(JSON.stringify([app.queryClient.getQueriesData({}), localStorage, sessionStorage])).not.toContain('APP=');
  } finally {
    reader.reveal = false;
  }
});

it('cancels a private preview on tab switch and rejects a different saved revision', async () => {
  reader.reveal = true;
  try {
    const app = mountEdit();
    const read = vi
      .fn()
      .mockResolvedValueOnce({ data: [{ revision: 'saved', content: 'APP=before' }] })
      .mockImplementationOnce(
        (_id, _query, { signal }) =>
          new Promise((_resolve, reject) => signal.addEventListener('abort', () => reject(signal.reason))),
      )
      .mockResolvedValueOnce({ data: [{ revision: 'another', content: 'APP=wrong' }] });
    app.apiClient.api.getStackFiles = read;
    fireEvent.change(screen.getByDisplayValue('services: {}'), { target: { value: 'services: {} # changed' } });
    await app.user.click(screen.getByRole('button', { name: 'saved.env' }));
    fireEvent.change(await screen.findByDisplayValue('APP=before'), { target: { value: 'APP=after' } });
    await app.user.click(screen.getAllByRole('button', { name: 'Preview Changes' })[0]);
    const dialog = within(screen.getByRole('dialog'));
    expect(dialog.queryByRole('button', { name: 'Stack settings' })).toBeNull();
    await app.user.click(dialog.getByRole('button', { name: 'saved.env' }));
    expect(dialog.getByRole('status')).toHaveTextContent('Loading changes');
    await app.user.click(dialog.getByRole('button', { name: 'compose.yml' }));
    expect(read.mock.calls[1][2].signal.aborted).toBe(true);
    expect(dialog.getByTestId('changes')).toHaveTextContent('# changed');
    await app.user.click(dialog.getByRole('button', { name: 'saved.env' }));
    expect(await dialog.findByRole('alert')).toHaveTextContent('revision is unavailable');
    expect(dialog.queryByTestId('changes')).toBeNull();
  } finally {
    reader.reveal = false;
  }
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
  const dialog = within(screen.getByRole('dialog'));
  await first.user.click(dialog.getByRole('button', { name: 'saved.env' }));
  expect(dialog.getByText(/permission to reveal/)).toBeVisible();
  expect(dialog.queryByTestId('changes')).toBeNull();
  await first.user.click(dialog.getByRole('button', { name: 'app.json' }));
  expect(JSON.parse(dialog.getByTestId('changes').textContent!)).toEqual({ original: '', modified: '{"port":8080}' });
  await first.user.click(dialog.getByRole('button', { name: 'Stack settings' }));
  const preview = JSON.parse(dialog.getByTestId('changes').textContent!);
  expect(preview.original.files).toMatchObject([{ path: 'saved.env' }]);
  expect(preview.modified.files).toMatchObject([{ path: 'saved.env' }, { path: 'app.json' }]);
  expect(JSON.stringify(preview)).not.toMatch(/8080|composeFile|revision|stackUpdateState/);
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

function detachedProject(protectedFile = false) {
  const platformId = '019f0000-0000-7000-8000-000000000011';
  const composePaths = ['compose.yaml', 'compose.override.yml'];
  const directory = '/srv/stacks/pictures';
  const result = renderCitadelRoutes(
    [
      {
        path: '/stacks',
        element: (
          <ImportDialog
            open
            onClose={vi.fn()}
            platforms={[]}
            platformId={platformId}
            onPlatform={vi.fn()}
            directories={[]}
            rows={[
              {
                project: 'photos',
                directory,
                composePaths,
                services: 1,
                status: 'Review files',
                detail: protectedFile ? 'SOPS setup required' : undefined,
              },
            ]}
            scanning={false}
            onRescan={vi.fn()}
            phase="selection"
            onImport={vi.fn()}
            onRetry={vi.fn()}
          />
        ),
      },
      { path: '/stacks/add', element: <StackForm mode="add" /> },
    ],
    { route: '/stacks', auth: { accessToken: token }, groups: { realtimeTransport: 'Disabled' } },
  );
  const preview = {
    project: 'photos',
    services: ['web'],
    containers: ['web · running'],
    revision: 'review',
    target: 'verified',
    files: [
      ...composePaths.map((path) => ({ path, role: 'compose', revision: 'file', present: true })),
      ...(protectedFile ? [{ path: '.env', role: 'project', revision: 'env', present: true, encrypted: true }] : []),
    ],
  };
  savePrivate
    .mockResolvedValueOnce({ data: preview })
    .mockResolvedValueOnce({ data: { ...preview, files: [{ ...preview.files[0], content: 'services: {}' }] } });
  return { ...result, directory, composePaths, platformId };
}

it('routes encrypted bulk results to credential setup without importing or decrypting', async () => {
  const { user } = detachedProject(true);
  expect(screen.getByRole('checkbox', { name: 'Select photos' })).toBeDisabled();
  await user.click(screen.getByRole('link', { name: 'Set up SOPS' }));
  const picker = await screen.findByRole('combobox', { name: 'Credential' });
  expect(picker).toBeEnabled();
  expect(picker).toHaveTextContent('Choose an age credential');
  await waitFor(() => expect(sopsReview).toHaveBeenCalled());
  expect(sopsReview.mock.calls.every(([request]) => !request.data.test)).toBe(true);
  expect(within(screen.getByRole('complementary')).getByRole('button', { name: 'Import Stack' })).toBeDisabled();
  expect(importProject).not.toHaveBeenCalled();
});

it('opens a detached project with its name and files, leaving import and unrelated drafts alone', async () => {
  const draftKey = scopedDraftKey('stack:new', token, 'http://localhost')!;
  localStorage.setItem(draftKey, JSON.stringify({ name: 'another-project' }));
  const { user, router, directory, composePaths, platformId } = detachedProject();
  expect(screen.getByRole('checkbox', { name: 'Select photos' })).toBeDisabled();
  const review = screen.getByRole('link', { name: 'Review files' });
  expect(review).toHaveAttribute('href', '/stacks/add');
  await user.click(review);
  expect(await screen.findByDisplayValue(directory + '/compose.yaml')).toBeVisible();
  expect(screen.getByDisplayValue('photos')).toBeVisible();
  expect(await screen.findByDisplayValue('services: {}')).toHaveAttribute('readonly');
  expect(screen.getByText('Read-only')).toBeVisible();
  await user.hover(screen.getByRole('button', { name: '1 service · 1 container' }));
  const detail = await screen.findByRole('tooltip');
  expect(detail).toHaveTextContent('Services · web');
  expect(detail).toHaveTextContent('Containers · web · running');
  expect(savePrivate.mock.calls.map(([r]) => r.data.action)).toEqual(['Preview', 'Read']);
  expect(savePrivate).toHaveBeenCalledWith(
    expect.objectContaining({
      platformId,
      data: expect.objectContaining({ action: 'Preview', host: expect.objectContaining({ directory, composePaths }) }),
    }),
  );
  const sidebar = within(screen.getByRole('complementary'));
  expect(await sidebar.findByRole('button', { name: 'Import Stack' })).toBeEnabled();
  expect(importProject).not.toHaveBeenCalled();
  expect(createStack).not.toHaveBeenCalled();
  expect(JSON.parse(localStorage.getItem(draftKey)!)).toEqual({ name: 'another-project' });
  await act(() => router.navigate(-1));
  await screen.findByRole('link', { name: 'Review files' });
  await act(() => router.navigate(1));
  expect(await screen.findByDisplayValue(directory + '/compose.yaml')).toBeVisible();
  expect(savePrivate).toHaveBeenCalledTimes(2);
  expect(screen.queryByDisplayValue('services: {}')).toBeNull();
});

it('prefills the project while waiting for delegated access and preserves an edited name on preview', async () => {
  reader.admin = false;
  reader.host = reader.createHost = true;
  let allow!: () => void;
  hostHint.mockImplementationOnce(
    () =>
      new Promise((resolve) => {
        allow = () => resolve({ data: { discoveryConfigured: true, projects: [] } });
      }),
  );
  const { user } = detachedProject();
  await user.click(screen.getByRole('link', { name: 'Review files' }));
  const name = await screen.findByDisplayValue('photos');
  fireEvent.change(name, { target: { value: 'my-stack' } });
  expect(savePrivate).not.toHaveBeenCalled();
  allow();
  expect(await screen.findByDisplayValue('services: {}')).toHaveAttribute('readonly');
  expect(screen.getByDisplayValue('my-stack')).toBeVisible();
  expect(savePrivate.mock.calls.map(([r]) => r.data.action)).toEqual(['Preview', 'Read']);
});

it.each(['running', 'stopped'])('offers Import Stack as the primary action for %s Host containers', async (state) => {
  const mount = () =>
    renderCitadel(
      <ResourceFormActionContext.Provider value={{ mode: 'add', label: 'Create Stack' }}>
        <StackForm mode="add" />
      </ResourceFormActionContext.Provider>,
      { route: '/stacks/add', auth: { accessToken: token } },
    );
  const path = '/opt/stacks/photos/compose.yaml';
  const first = mount();
  const file = () => screen.getByRole('textbox', { name: 'Project directory' });
  await first.user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await first.user.click(screen.getByRole('option', { name: /Local Docker/ }));
  await first.user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await first.user.click(screen.getByRole('option', { name: /Host files/ }));
  fireEvent.change(file(), { target: { value: path } });
  first.unmount();
  const { user } = mount();
  expect(await screen.findByDisplayValue(path)).toBeInTheDocument();
  expect(screen.getAllByText('Auto Update').length).toBeGreaterThan(0);
  expect(screen.getAllByText('Build Images').length).toBeGreaterThan(0);
  expect(screen.getAllByText('Drift Management').length).toBeGreaterThan(0);
  const preview = {
    project: 'photos',
    services: ['web'],
    files: [{ path: 'compose.yaml', role: 'compose', revision: 'file', present: true }],
    revision: 'review',
    containers: ['web · ' + state],
  };
  const text = 'services: {} # private-host-file-marker';
  const load = async () => {
    savePrivate
      .mockResolvedValueOnce({ data: preview })
      .mockResolvedValueOnce({ data: { ...preview, files: [{ ...preview.files[0], content: text }] } });
    await user.click(screen.getByRole('button', { name: 'Load' }));
    expect(await screen.findByDisplayValue(text)).toHaveAttribute('readonly');
  };
  const sidebar = within(screen.getByRole('complementary'));
  const create = () => sidebar.getByRole('button', { name: 'Create Stack' });
  expect(create()).toBeDisabled();
  await load();
  expect(JSON.stringify(localStorage)).not.toContain('private-host-file-marker');
  expect(screen.getByText('Existing Compose project detected')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Create Stack' })).toBeNull();
  validateImport.mockResolvedValueOnce({
    data: {
      services: [],
      issues: [{ severity: 'Error', code: 'MissingSourceService', message: 'Previous selection' }],
    },
  });
  await user.click(sidebar.getByRole('button', { name: 'Import Stack' }));
  expect(await screen.findByText('Previous selection')).toBeVisible();
  fireEvent.change(file(), { target: { value: '/opt/new/compose.yaml' } });
  expect(screen.queryByRole('button', { name: 'Import Stack' })).toBeNull();
  expect(screen.queryByText('Previous selection')).toBeNull();
  savePrivate.mockResolvedValueOnce({ data: { ...preview, existingStackId: 'managed' } });
  await user.click(screen.getByRole('button', { name: 'Load' }));
  expect(await screen.findByRole('link', { name: 'Open existing Stack' })).toHaveAttribute(
    'href',
    '/stacks/edit/managed/',
  );
  expect(screen.queryByRole('button', { name: 'Import Stack' })).toBeNull();
  expect(create()).toBeDisabled();
  fireEvent.change(file(), { target: { value: path } });
  await load();
  const actions = screen.getAllByRole('button', { name: 'Import Stack' });
  expect(actions).toHaveLength(2); // Sidebar and mobile action bar
  for (const action of actions) expect(action).toBeEnabled();
  createStack.mockClear();
  importProject.mockClear();
  savePrivate.mockClear();
  const comparison = {
    services: [{ name: 'web', runtimeContainerCount: 1, definedInSource: true }],
    issues: [],
    previewFingerprint: 'runtime-and-files',
  };
  validateImport.mockReset().mockResolvedValue({ data: comparison });
  if (state === 'running') {
    validateImport.mockResolvedValueOnce({ data: { ...comparison, previewFingerprint: 'cancelled' } });
  } else {
    validateImport.mockResolvedValueOnce({
      data: { ...comparison, issues: [{ severity: 'Error', code: 'MissingSourceService', message: 'Missing worker' }] },
    });
  }
  fireEvent.change(screen.getByDisplayValue('photos'), { target: { value: 'family-photos' } });
  await user.click(state === 'running' ? sidebar.getByRole('button', { name: 'Import Stack' }) : actions[1]);
  if (state === 'running') {
    const dialog = within(await screen.findByRole('dialog'));
    await user.click(dialog.getByRole('button', { name: 'Close' }));
  } else {
    expect(await screen.findByText('Missing worker')).toBeVisible();
  }
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(importProject).not.toHaveBeenCalled();
  expect(screen.getByDisplayValue(text)).toHaveAttribute('readonly');
  expect(file()).toHaveValue(path);
  expect(screen.getByDisplayValue('family-photos')).toBeVisible();
  await user.click(sidebar.getByRole('button', { name: 'Import Stack' }));
  const dialog = within(await screen.findByRole('dialog'));
  const target = { platformId: '019f0000-0000-7000-8000-000000000011', projectName: 'photos' };
  const reviewed = {
    name: 'family-photos',
    stackSource: 'Host',
    importKind: 'ComposeProject',
    spec: expect.objectContaining({
      projectName: 'photos',
      revision: 'review',
      host: expect.objectContaining({ directory: '/opt/stacks/photos', composePaths: ['compose.yaml'] }),
      destroyBeforeDeploy: false,
    }),
  };
  expect(validateImport).toHaveBeenCalledTimes(2);
  expect(validateImport).toHaveBeenLastCalledWith({ ...target, data: reviewed });
  await user.type(dialog.getByRole('textbox', { name: 'Enter photos to confirm' }), 'photos');
  await user.click(dialog.getByRole('button', { name: 'Import' }));
  await waitFor(() => expect(importProject).toHaveBeenCalledTimes(1));
  expect(importProject).toHaveBeenCalledWith({
    ...target,
    data: expect.objectContaining({
      ...reviewed,
      previewFingerprint: 'runtime-and-files',
      importSensitiveEnvironmentAsSecrets: false,
    }),
  });
  expect(createStack).not.toHaveBeenCalled();
  expect(savePrivate).not.toHaveBeenCalled();
  expect(JSON.stringify(importProject.mock.calls)).not.toContain('private-host-file-marker');
});

it('browses only on request, then loads the selected Compose file and optional override', async () => {
  hostHint.mockResolvedValueOnce({ data: { discoveryConfigured: true, projects: [] } });
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add' });
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Host files/ }));
  const browse = await screen.findByRole('button', { name: 'Browse projects' });
  expect(hostHint).toHaveBeenCalledWith(expect.objectContaining({ data: { action: 'Hint', project: undefined } }));
  const path = '/opt/stacks/photos/compose.yaml';
  const override = '/opt/stacks/photos/compose.override.yaml';
  savePrivate.mockClear().mockResolvedValueOnce({ data: { projects: [path, override] } });
  await user.click(browse);
  expect(savePrivate).toHaveBeenCalledTimes(1);
  expect(savePrivate.mock.calls[0][0].data).toEqual({ action: 'Discover' });
  const preview = {
    project: 'photos',
    services: ['web'],
    containers: [],
    revision: 'disk',
    files: [{ path: 'compose.yaml', role: 'compose', revision: 'one', present: true }],
  };
  for (const [label, paths] of [
    [path, ['compose.yaml']],
    ['Add compose.override.yaml', ['compose.yaml', 'compose.override.yaml']],
  ] as const) {
    const text = 'services: {} # ' + label;
    savePrivate
      .mockClear()
      .mockResolvedValueOnce({ data: preview })
      .mockResolvedValueOnce({
        data: { ...preview, files: [{ ...preview.files[0], content: text }] },
      });
    await user.click(await screen.findByRole('button', { name: label }));
    expect(await screen.findByDisplayValue(text)).toHaveAttribute('readonly');
    expect(screen.getByRole('textbox', { name: 'Project directory' })).toHaveValue(path);
    expect(savePrivate.mock.calls.map(([r]) => r.data.action)).toEqual(['Preview', 'Read']);
    expect(savePrivate.mock.calls[0][0].data.host.composePaths).toEqual(paths);
  }
});

it('distinguishes Host file errors from an empty discovery result', async () => {
  hostHint.mockResolvedValueOnce({ data: { discoveryConfigured: true, projects: [] } });
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add' });
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Host files/ }));
  const file = screen.getByRole('textbox', { name: 'Project directory' });
  fireEvent.change(file, { target: { value: '/opt/stacks/photos' } });
  savePrivate.mockClear().mockResolvedValueOnce({ data: { projects: [] } });
  await user.click(screen.getByRole('button', { name: 'Browse projects' }));
  expect(await screen.findByText(/No projects found/)).toHaveClass('text-muted-foreground');
  savePrivate.mockRejectedValueOnce(new Error('Directory is not empty'));
  await user.click(screen.getByRole('button', { name: 'Load' }));
  expect(savePrivate.mock.calls[1][0].data).toEqual({ action: 'Inspect', path: '/opt/stacks/photos' });
  expect(await screen.findByRole('alert')).toBeVisible();
  expect(screen.getByRole('alert')).toHaveClass('text-destructive');
  expect(screen.queryByText(/No projects found/)).toBeNull();
  expect(savePrivate).toHaveBeenCalledTimes(2);
  fireEvent.change(file, { target: { value: '/opt/stacks/photos/compose.yml' } });
  expect(screen.queryByRole('alert')).toBeNull();
  savePrivate.mockRejectedValueOnce(new Error('Host unavailable'));
  await user.click(screen.getByRole('button', { name: 'Load' }));
  expect(await screen.findByRole('alert')).toHaveClass('text-destructive');
  expect(savePrivate).toHaveBeenCalledTimes(3);
});

async function delegatedHost(configured: boolean) {
  reader.admin = false;
  reader.host = true;
  reader.createHost = true;
  hostHint.mockResolvedValue({ data: { discoveryConfigured: configured, projects: [] } });
  savePrivate.mockClear();
  const view = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  await view.user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await view.user.click(screen.getByRole('option', { name: /Local Docker/ }));
  await view.user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await view.user.click(screen.getByRole('option', { name: /Host files/ }));
  return {
    ...view,
    path: screen.getByRole('textbox', { name: 'Project directory' }),
    load: screen.getByRole('button', { name: 'Load' }),
  };
}

it.each([
  [false, true],
  [true, false],
])('requires both Host permissions for selection (platform %s, creation %s)', async (platform, creation) => {
  reader.admin = false;
  reader.host = platform;
  reader.createHost = creation;
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add' });
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  expect(screen.getByRole('option', { name: /Host files/ })).toHaveAttribute('aria-disabled', 'true');
});

it('lets a delegated user recheck Host directories after setup or a failed check', async () => {
  const { path, load, user } = await delegatedHost(false);
  expect(await screen.findByText(/No host directories are available/)).toBeVisible();
  expect(path).toBeDisabled();
  expect(load).toBeDisabled();
  expect(screen.queryByRole('button', { name: 'Browse projects' })).toBeNull();
  hostHint.mockRejectedValueOnce(new Error('Host unavailable'));
  await user.click(screen.getByRole('button', { name: 'Check again' }));
  expect(await screen.findByRole('alert')).toHaveClass('text-destructive');
  expect(path).toBeDisabled();
  hostHint.mockResolvedValueOnce({ data: { discoveryConfigured: true, projects: [] } });
  await user.click(screen.getByRole('button', { name: 'Check again' }));
  expect(await screen.findByRole('button', { name: 'Browse projects' })).toBeEnabled();
  expect(path).toBeEnabled();
  expect(screen.queryByRole('alert')).toBeNull();
  expect(savePrivate).not.toHaveBeenCalled();
});

it('keeps administrator path entry available when the directory check fails', async () => {
  hostHint.mockRejectedValueOnce(new Error('Host unavailable'));
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add' });
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Host files/ }));
  expect(await screen.findByRole('button', { name: 'Check again' })).toBeEnabled();
  const path = screen.getByRole('textbox', { name: 'Project directory' });
  expect(path).toBeEnabled();
  fireEvent.change(path, { target: { value: '/opt/apps/photos/compose.yaml' } });
  expect(screen.getByRole('button', { name: 'Load' })).toBeEnabled();
});

it('loads the existing Compose file from a project directory before offering import', async () => {
  const { path, load, user } = await delegatedHost(true);
  const directory = '/opt/apps/photos';
  const composePath = directory + '/docker-compose.yml';
  const file = { path: 'docker-compose.yml', role: 'compose', present: true };
  const optionalEnv = { path: '.env', role: 'project', required: false, present: false };
  const preview = {
    project: 'photos',
    services: ['web'],
    containers: ['web'],
    revision: 'disk',
    files: [file, optionalEnv],
  };
  savePrivate
    .mockResolvedValueOnce({ data: { composePath } })
    .mockResolvedValueOnce({ data: preview })
    .mockResolvedValueOnce({
      data: { ...preview, files: [{ ...file, content: 'services: {} # existing' }, optionalEnv] },
    });
  fireEvent.change(path, { target: { value: directory } });
  await user.click(load);
  expect(await screen.findByDisplayValue('services: {} # existing')).toHaveAttribute('readonly');
  expect(screen.getByText('Existing Compose project detected')).toBeVisible();
  expect(screen.queryByText('Unsaved host files')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Supply .env with SOPS' })).toBeNull();
  expect(sopsReview).not.toHaveBeenCalled();
  expect(path).toHaveValue(composePath);
  expect(savePrivate.mock.calls.map(([r]) => r.data.action)).toEqual(['Inspect', 'Preview', 'Read']);
  expect(savePrivate.mock.calls[0][0].data).toEqual({ action: 'Inspect', path: directory });
});

it('derives Host previews from the current SOPS mappings, including removal', async ({ onTestFinished }) => {
  const { path, load, user } = await delegatedHost(true);
  onTestFinished(() => {
    savePrivate.mockReset();
  });
  const compose = { path: 'compose.yaml', role: 'compose', present: true };
  const mapping = { path: 'private.env', useAs: '.env' };
  const previews: unknown[] = [];
  savePrivate.mockImplementation(async ({ data }) => {
    const mapped = !!data.host.sopsFiles?.length;
    if (data.action === 'Preview') previews.push(data.host.sopsFiles);
    return {
      data: {
        project: 'demo',
        revision: mapped ? 'mapped' : 'original',
        services: ['web'],
        containers: [],
        files: [
          { ...compose, content: data.action === 'Read' ? 'services: {}' : undefined },
          { path: mapped ? mapping.path : '.env', role: 'project', required: true, present: mapped, encrypted: mapped },
        ],
      },
    };
  });
  fireEvent.change(path, { target: { value: '/opt/apps/demo/compose.yaml' } });
  await user.click(load);
  await user.click(await screen.findByRole('button', { name: 'Supply .env with SOPS' }));
  await user.type(screen.getByRole('textbox', { name: 'Encrypted source for .env' }), mapping.path);
  await user.click(screen.getByRole('button', { name: 'Use as .env' }));
  await user.click(await screen.findByRole('button', { name: 'Remove mapping' }));
  await waitFor(() => expect(previews).toEqual([undefined, [mapping], undefined]));
});

it('clears a reverted new Host edit before selecting another directory', async () => {
  const { path, load, user } = await delegatedHost(true);
  savePrivate.mockResolvedValueOnce({ data: { newProject: true } });
  fireEvent.change(path, { target: { value: '/opt/apps/first' } });
  await user.click(load);
  const editor = screen.getByRole('textbox', { name: 'Compose editor' });
  fireEvent.change(editor, { target: { value: 'services: {} # temporary edit' } });
  await screen.findByText(/Private edits are encrypted/);
  fireEvent.change(editor, { target: { value: standaloneStarter } });
  expect(path).toBeEnabled();
  expect(sessionStorage.length).toBe(0);
  expect(JSON.stringify(localStorage)).not.toContain('hostDraftId');
  fireEvent.change(path, { target: { value: '/opt/apps/second' } });
  expect(screen.queryByRole('textbox', { name: 'Compose editor' })).toBeNull();
});

it('discards Host edits only on confirmed directory changes and preserves shared settings', async () => {
  const { path, load, user } = await delegatedHost(true);
  savePrivate
    .mockResolvedValueOnce({ data: { newProject: true } })
    .mockResolvedValueOnce({ data: { newProject: true } });
  fireEvent.change(path, { target: { value: '/opt/apps/first' } });
  await user.click(load);
  fireEvent.change(screen.getByRole('textbox', { name: 'Generated env file path' }), {
    target: { value: 'generated.env' },
  });
  fireEvent.change(screen.getByRole('textbox', { name: 'Compose editor' }), {
    target: { value: 'services: {} # first-private' },
  });
  const change = screen.getByRole('button', { name: 'Change directory' });
  await user.click(change);
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(screen.getByDisplayValue('services: {} # first-private')).toBeVisible();
  expect(path).toBeDisabled();
  await user.click(change);
  await user.click(screen.getByRole('button', { name: 'Discard files' }));
  expect(screen.queryByDisplayValue('services: {} # first-private')).toBeNull();
  expect(path).toBeEnabled();
  fireEvent.change(path, { target: { value: '/opt/apps/second' } });
  await user.click(screen.getByRole('button', { name: 'Load' }));
  expect(screen.getByDisplayValue('second')).toBeVisible();
  expect(screen.getByDisplayValue('generated.env')).toBeVisible();
  expect(screen.getByRole('textbox', { name: 'Compose editor' })).toHaveValue(standaloneStarter);
});

it('keeps new Host project bytes encrypted and submits them only on private creation', async () => {
  const { path, load, user, unmount } = await delegatedHost(true);
  const directory = '/opt/apps/photos';
  const compose = 'name: photo-gallery\nservices:\n  web: { image: nginx } # private-comment';
  const env = 'MODE=private-env';
  createStack.mockClear();
  savePrivate.mockResolvedValueOnce({ data: { newProject: true } });
  fireEvent.change(path, { target: { value: directory + '/' } });
  await user.click(load);
  const notice = screen.getByText('Unsaved host files').closest('[role="status"]');
  expect(notice).toBeVisible();
  expect(notice).toHaveTextContent('Choose Create Stack to write these files to the Docker host.');
  const editor = () => screen.getByRole('textbox', { name: 'Compose editor' });
  expect(editor()).toHaveValue(standaloneStarter);
  fireEvent.change(editor(), { target: { value: compose } });
  expect(path).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Add file menu' }));
  await user.click(screen.getByRole('menuitem', { name: /Environment file/ }));
  await user.click(screen.getByRole('button', { name: 'Create file' }));
  fireEvent.change(editor(), { target: { value: env } });
  expect(savePrivate).toHaveBeenCalledTimes(1);
  expect(savePrivate.mock.calls[0][0].data).toEqual({ action: 'Inspect', path: directory });
  await screen.findByText(/Private edits are encrypted/);
  expect(JSON.stringify([localStorage, sessionStorage])).not.toMatch(/private-comment|private-env/);
  unmount();
  const restored = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  await screen.findByText(/Restored your settings/);
  expect(await screen.findByRole('textbox', { name: 'Compose editor' })).toHaveValue(compose);
  await restored.user.click(screen.getByRole('button', { name: '.env' }));
  expect(editor()).toHaveValue(env);
  savePrivate.mockResolvedValueOnce({ data: {} });
  await restored.user.click(screen.getAllByRole('button', { name: 'Save' })[0]);
  expect(createStack).not.toHaveBeenCalled();
  expect(savePrivate).toHaveBeenLastCalledWith({
    data: expect.objectContaining({
      name: 'photos',
      stackSource: 'Host',
      spec: expect.objectContaining({
        $type: 'Host',
        projectName: 'photo-gallery',
        revision: '',
        host: { directory, composePaths: ['compose.yaml'], envMode: 'Default', envFilePaths: [], profiles: [] },
      }),
      newHostFiles: [
        { path: 'compose.yaml', content: compose },
        { path: '.env', content: env },
      ],
    }),
  });
});

it('creates an unused Host Stack through Create Stack with the reviewed selection and no original bytes', async () => {
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add' });
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  await user.click(screen.getByRole('option', { name: /Local Docker/ }));
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Host files/ }));
  const file = screen.getByRole('textbox', { name: 'Project directory' });
  expect(screen.queryByRole('button', { name: 'Browse projects' })).toBeNull();
  savePrivate.mockClear();
  fireEvent.change(file, { target: { value: '/opt/apps/example/compose.yaml' } });
  expect(savePrivate).not.toHaveBeenCalled();
  const save = () => screen.getAllByRole('button', { name: 'Save' })[0];
  expect(save()).toBeDisabled();
  const response = {
    project: 'example',
    containers: [],
    services: ['web'],
    files: [{ path: 'compose.yaml', role: 'compose', present: true }],
    revision: 'server-reviewed',
  };
  savePrivate.mockResolvedValueOnce({ data: response }).mockResolvedValueOnce({
    data: { ...response, files: [{ ...response.files[0], content: 'services: {} # inline-private' }] },
  });
  await user.click(screen.getByRole('button', { name: 'Load' }));
  await screen.findByDisplayValue('services: {} # inline-private');
  expect(save()).toBeEnabled();
  await user.click(save());
  expect(createStack).toHaveBeenCalledWith({
    data: expect.objectContaining({
      stackSource: 'Host',
      name: 'example',
      spec: expect.objectContaining({
        $type: 'Host',
        projectName: 'example',
        revision: 'server-reviewed',
        host: expect.objectContaining({ directory: '/opt/apps/example', composePaths: ['compose.yaml'] }),
      }),
    }),
  });
  expect(JSON.stringify(createStack.mock.calls)).not.toContain('inline-private');
});

it('restores encrypted Host edits alongside Stack settings and resets both without a prompt or write', async () => {
  reader.reveal = true;
  const content = 'services: {} # on disk';
  savePrivate.mockResolvedValue({
    data: {
      files: [{ path: 'compose.yaml', role: 'compose', content, writable: true, present: true, revision: 'file' }],
      saved: [],
      uncertain: [],
    },
  });
  try {
    const first = mountEdit('host');
    fireEvent.change(await screen.findByDisplayValue(content), { target: { value: 'services: {} # draft-private' } });
    fireEvent.change(screen.getByPlaceholderText('Default generated path'), { target: { value: 'generated.env' } });
    await screen.findByText(/Private edits are encrypted/);
    expect(JSON.stringify([localStorage, sessionStorage])).not.toMatch(/draft-private|# on disk/);
    first.unmount();
    const { user } = mountEdit('host');
    expect(await screen.findByText(/Restored your settings/)).toBeVisible();
    expect(await screen.findByDisplayValue('services: {} # draft-private')).toBeVisible();
    expect(screen.getByDisplayValue('generated.env')).toBeVisible();
    await user.click(screen.getAllByRole('button', { name: 'Reset' })[0]);
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(screen.queryByText(/Restored your settings/)).toBeNull();
    expect(sessionStorage.length).toBe(0);
    expect(await screen.findByDisplayValue(content)).toBeVisible();
    expect(screen.queryByDisplayValue('generated.env')).toBeNull();
    expect(savePrivate.mock.calls.some(([v]) => v.data.action === 'Save')).toBe(false);
  } finally {
    reader.reveal = false;
    savePrivate.mockReset();
  }
});

it.each(['changed revision', 'missing storage', 'new login'])(
  'blocks a restored Host draft after %s',
  async (scenario) => {
    reader.reveal = true;
    const file = {
      path: 'compose.yaml',
      role: 'compose',
      content: 'services: {} # disk',
      writable: true,
      present: true,
      revision: 'one',
    };
    savePrivate.mockResolvedValue({ data: { files: [file] } });
    try {
      const first = mountEdit('host');
      const edit = 'services: {} # private host edit';
      fireEvent.change(await screen.findByDisplayValue(file.content), { target: { value: edit } });
      await screen.findByText(/Private edits are encrypted/);
      first.unmount();
      if (scenario === 'missing storage') sessionStorage.clear();
      if (scenario === 'changed revision') {
        file.revision = 'two';
        live.hostChanged = true;
      }
      mountEdit('host', scenario === 'new login' ? sessionToken('b') : token);
      if (scenario === 'changed revision') {
        expect(await screen.findByText(/Changed on disk or no longer writable/)).toBeVisible();
        expect(screen.getByDisplayValue(edit)).toBeVisible();
      } else {
        expect(await screen.findByText('Host file edits unavailable')).toBeVisible();
        expect(screen.queryByDisplayValue(edit)).toBeNull();
      }
      for (const save of screen.getAllByRole('button', { name: 'Save' })) expect(save).toBeDisabled();
    } finally {
      live.hostChanged = false;
      reader.reveal = false;
      savePrivate.mockReset();
    }
  },
);

it('restores only unconfirmed Host edits after a partial save', async () => {
  reader.reveal = true;
  const files = [
    { path: 'compose.yaml', role: 'compose', content: 'services: {}', writable: true, present: true, revision: 'one' },
    { path: '.env', role: 'project', content: 'APP=original', writable: true, present: true, revision: 'two' },
  ];
  savePrivate.mockImplementation(async ({ data }) => {
    if (data.action === 'Save') {
      const file = files.find((item) => item.path === data.edits[0].path)!;
      file.content = data.edits[0].content;
      file.revision = 'saved';
    }
    return { data: { files, saved: data.action === 'Save' ? [data.edits[0].path] : [], uncertain: [] } };
  });
  try {
    const first = mountEdit('host');
    fireEvent.change(await screen.findByDisplayValue(files[0].content), { target: { value: 'services: {} # saved' } });
    await first.user.click(screen.getByRole('button', { name: '.env' }));
    fireEvent.change(await screen.findByDisplayValue(files[1].content), { target: { value: 'APP=pending' } });
    const save = () => screen.getAllByRole('button', { name: 'Save' })[0];
    await waitFor(() => expect(save()).toBeEnabled());
    await first.user.click(save());
    await screen.findByText(/Unsaved .env/);
    await screen.findByText(/Private edits are encrypted/);
    first.unmount();
    const next = mountEdit('host');
    await screen.findByText(/Private edits are encrypted/);
    await next.user.click(await screen.findByRole('button', { name: '.env' }));
    expect(await screen.findByDisplayValue('APP=pending')).toBeVisible();
    await waitFor(() => expect(save()).toBeEnabled());
    await next.user.click(save());
    await waitFor(() =>
      expect(savePrivate.mock.calls.filter(([v]) => v.data.action === 'Save')[1]?.[0].data.edits).toEqual([
        { path: '.env', revision: 'two', content: 'APP=pending' },
      ]),
    );
  } finally {
    reader.reveal = false;
    savePrivate.mockReset();
  }
});

it.each(['untouched', 'reverted', 'changed', 'settings-failure'])(
  'saves private Host drafts with FormBuilder (settings %s)',
  async (settings) => {
    const mixed = settings === 'changed' || settings === 'settings-failure';
    reader.reveal = true;
    updateStack.mockReset();
    let content = 'services: {} # disk version';
    const draft = 'services: {} # private draft';
    const actions: string[] = [];
    savePrivate.mockImplementation(async ({ data }) => {
      actions.push(data.action);
      if (data.action === 'Save') content = data.edits[0].content;
      return {
        data: {
          saved: data.action === 'Save' ? ['compose.yaml'] : [],
          settingsError: data.action === 'Save' && settings === 'settings-failure' ? 'Settings changed' : undefined,
          uncertain: [],
          files: [{ path: 'compose.yaml', role: 'compose', content, writable: true, present: true, revision: 'file' }],
        },
      };
    });
    const button = (name: string) => screen.getAllByRole('button', { name })[0];
    try {
      const { user } = mountEdit('host');
      fireEvent.change(await screen.findByDisplayValue(content), { target: { value: draft } });
      expect(screen.queryByRole('button', { name: 'Save to host' })).toBeNull();
      if (settings !== 'untouched') {
        const field = screen.getByPlaceholderText('Default generated path');
        fireEvent.change(field, { target: { value: 'generated.env' } });
        if (!mixed) fireEvent.change(field, { target: { value: '' } });
      }
      expect(JSON.stringify([sessionStorage, localStorage])).not.toContain('private draft');
      await user.click(button('Preview Changes'));
      expect(await screen.findByTestId('changes')).toHaveTextContent(/disk version.*private draft/);
      if (mixed) {
        await user.click(button('Stack settings'));
        expect(screen.getByTestId('changes')).toHaveTextContent('generated.env');
        expect(screen.getByTestId('changes')).not.toHaveTextContent('private draft');
      }
      await user.keyboard('{Escape}');
      await user.click(button('Save'));
      await waitFor(() => expect(actions).toContain('Save'));
      const sent = savePrivate.mock.calls.find(([v]) => v.data.action === 'Save')?.[0].data.settings;
      if (mixed) expect(sent.spec.envFilePath).toBe('generated.env');
      else expect(sent).toBeUndefined();
      expect(updateStack).not.toHaveBeenCalled();
      if (settings === 'settings-failure') {
        await waitFor(() => expect(button('Save')).toBeEnabled());
        expect(screen.getByDisplayValue('generated.env')).toBeVisible();
        await user.click(button('Save'));
        expect(updateStack).toHaveBeenCalledTimes(1);
        expect(JSON.stringify(updateStack.mock.calls)).not.toContain('private draft');
      }
      await waitFor(() => expect(button('Save')).toBeDisabled());
      expect(actions.filter((a) => a === 'Save')).toHaveLength(1);
      expect(screen.getByDisplayValue(draft)).toBeVisible();
      expect(sessionStorage.length).toBe(0);
      expect(JSON.stringify(localStorage)).not.toContain('hostDraftId');
    } finally {
      reader.reveal = false;
      savePrivate.mockReset();
    }
  },
);

it('preserves host edits during token renewal and drops them on a new login or lost write access', async () => {
  function HostForm({ accessToken }: { accessToken: string }) {
    const auth = useAuthContext();
    return (
      <AuthContext.Provider value={{ ...auth, accessToken }}>
        <Routes>
          <Route path="/stacks/edit/:id" element={<StackForm mode="edit" />} />
        </Routes>
      </AuthContext.Provider>
    );
  }
  reader.reveal = true;
  const content = 'services: {} # disk version';
  savePrivate.mockResolvedValue({
    data: {
      files: [{ path: 'compose.yaml', role: 'compose', content, writable: true, present: true, revision: 'file' }],
    },
  });
  try {
    const { user, rerender } = renderCitadel(<HostForm accessToken={token} />, { route: '/stacks/edit/host' });
    fireEvent.change(await screen.findByDisplayValue(content), { target: { value: 'services: {} # unsaved' } });
    expect(screen.queryByText('File changes pending')).toBeNull();
    rerender(<HostForm accessToken={token + 'renewed'} />);
    expect(screen.getByDisplayValue('services: {} # unsaved')).toBeInTheDocument();
    rerender(<HostForm accessToken={sessionToken('b')} />);
    expect(await screen.findByDisplayValue(content)).not.toHaveAttribute('readonly');
    reader.admin = false;
    reader.host = true;
    reader.shared = true;
    rerender(<HostForm accessToken={sessionToken('b')} />);
    expect(await screen.findByDisplayValue(content)).toHaveAttribute('readonly');
    reader.shared = false;
    rerender(<HostForm accessToken={sessionToken('b')} />);
    expect(await screen.findByDisplayValue(content)).not.toHaveAttribute('readonly');
    expect(screen.getByRole('textbox', { name: 'Compose file on host' })).toBeDisabled();
    fireEvent.change(screen.getByDisplayValue(content), { target: { value: 'services: {} # delegated edit' } });
    await user.click(screen.getAllByRole('button', { name: 'Preview Changes' })[0]);
    expect(await screen.findByTestId('changes')).toHaveTextContent('delegated edit');
    reader.host = false;
    rerender(<HostForm accessToken={sessionToken('b')} />);
    expect(screen.queryByText(/delegated edit/)).toBeNull();
    await user.keyboard('{Escape}');
    expect(await screen.findByDisplayValue(content)).toHaveAttribute('readonly');
    expect(screen.getByRole('textbox', { name: 'Compose file on host' })).toBeDisabled();
    expect(screen.queryByRole('button', { name: 'Browse projects' })).toBeNull();
    reader.reveal = false;
    rerender(<HostForm accessToken={sessionToken('b')} />);
    expect(screen.queryByDisplayValue(content)).toBeNull();
    expect(screen.getByText(/Private file access is required/)).toBeVisible();
  } finally {
    reader.admin = true;
    reader.reveal = false;
    savePrivate.mockReset();
  }
});

it('filters unsupported platforms when Host files is selected before Platform', async () => {
  const { user } = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add' });
  await user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await user.click(screen.getByRole('option', { name: /Host files/ }));
  await user.click(screen.getByRole('combobox', { name: 'Platform' }));
  expect(screen.getByRole('option', { name: /Local Docker/ })).toBeVisible();
  expect(screen.queryByRole('option', { name: /Windows Docker|Production Swarm/ })).toBeNull();
});
