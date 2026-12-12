import { StackFiles } from '@/components/custom/workload-files';
import { StackForm } from './form';
import { renderCitadel } from '@/test/render-citadel';
import standaloneStarter from './standalone-starter.yaml?raw';
import swarmStarter from './swarm-starter.yaml?raw';
import { PlatformType } from '@/api/generated/api.types';
import { screen, fireEvent } from '@testing-library/react';
import { scopedDraftKey } from '@/lib/form-drafts';

vi.mock('@/lib/hooks', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/hooks')>()),
  useMutate: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useSaveResource: () => ({ save: vi.fn(), isPending: false }),
  useRead: (key: string) => {
    const values: Record<string, unknown> = {
      listPlatforms: {
        platforms: [
          { id: '019f0000-0000-7000-8000-000000000010', name: 'Production Swarm', type: PlatformType.DockerSwarm },
          { id: '019f0000-0000-7000-8000-000000000011', name: 'Local Docker', type: PlatformType.Docker },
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
  MonacoEditor: ({ value, onValueChange }: { value: string; onValueChange: (value: string) => void }) => (
    <textarea aria-label="Compose editor" value={value} onChange={(event) => onValueChange(event.target.value)} />
  ),
  MonacoToArrayEditor: () => null,
  MonacoDiff: () => null,
}));
vi.mock('monaco-editor', () => ({ MarkerSeverity: { Error: 8, Warning: 4 } }));

const token = `header.${btoa(JSON.stringify({ sub: 'stack-draft-user' }))}.signature`;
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

it('keeps new private env files in memory across editor switches and out of the saved draft', async () => {
  const app = renderCitadel(<StackForm mode="add" />, { route: '/stacks/add', auth: { accessToken: token } });
  await app.user.click(screen.getByRole('combobox', { name: 'Stack Source' }));
  await app.user.click(screen.getByRole('option', { name: /Web Editor/ }));
  const editor = () => screen.getByRole('textbox', { name: 'Compose editor' });
  const yaml = 'services:\n  web: { image: nginx, env_file: .env }';
  fireEvent.change(editor(), { target: { value: yaml } });
  fireEvent.click(screen.getByRole('button', { name: 'Add file' }));
  expect(screen.getByRole('checkbox', { name: 'Use for Compose variables' })).toBeChecked();
  fireEvent.change(editor(), { target: { value: 'TOKEN=private-sentinel' } });
  fireEvent.click(screen.getByRole('button', { name: 'compose.yml' }));
  expect(editor()).toHaveValue(yaml);
  fireEvent.click(screen.getByRole('button', { name: /^\.env/ }));
  expect(editor()).toHaveValue('TOKEN=private-sentinel');
  expect(JSON.stringify(localStorage)).not.toContain('private-sentinel');
  app.unmount();
});

it('opens a private revision only on request and reauthorizes the download outside the query cache', async () => {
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
  vi.stubGlobal(
    'URL',
    class extends URL {
      static createObjectURL = () => 'blob:stack-file';
      static revokeObjectURL = revoke;
    },
  );
  try {
    await app.user.click(screen.getByRole('button', { name: '.env' }));
    expect(read).not.toHaveBeenCalled();
    await app.user.click(screen.getByRole('button', { name: 'Reveal private file' }));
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
    vi.unstubAllGlobals();
    click.mockRestore();
    app.unmount();
  }
});
