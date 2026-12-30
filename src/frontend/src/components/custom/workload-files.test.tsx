import { useState } from 'react';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { LookupResourceType } from '@/api/generated/api.types';
import { useDeploymentGroup } from '@/features/deployments/form/hooks/useDeploymentGroup';
import { useStackGroup } from '@/features/stacks/form/hooks/useStackGroup';
import { useSwarmServiceGroup } from '@/features/swarm-services/hooks/useSwarmServiceGroup';
import { useRead } from '@/lib/hooks';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { server } from '@/test/server';
import { renderCitadel } from '@/test/render-citadel';
import type { ConfigFile, StackFileView } from '@/api/generated/api.types';
import { MonacoEditor } from '@/lib/monaco';
import { fileForSave } from '@/lib/file-bindings';
import { categoryColors } from './category-colors';
import { StackFiles, ManagedFiles } from './workload-files';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({
    value,
    language,
    readOnly,
    onValueChange,
  }: {
    value: string;
    language: string;
    readOnly?: boolean;
    onValueChange: (value: string) => void;
  }) => (
    <textarea
      aria-label={language}
      readOnly={readOnly}
      value={value}
      onChange={(event) => onValueChange(event.target.value)}
    />
  ),
}));

const config = { path: 'app.json', kind: 'Config', project: false, revision: 'json', content: '{}' };
const env = { path: '.env', kind: 'Environment', project: true, revision: 'env' };
const yaml = 'services:\n  web: { image: "nginx:${TAG}" }';

function WebEditor({
  saved = [],
  lookup,
  moving,
}: {
  saved?: StackFileView[];
  lookup?: import('@/api/generated/api.types').LookupResourceInfo[];
  moving?: boolean;
}) {
  const [files, change] = useState(saved);
  const [compose, setCompose] = useState(yaml);
  return (
    <StackFiles
      git={false}
      sops={moving ? { moving, files: [] } : undefined}
      lookup={lookup}
      files={files}
      saved={saved}
      compose={compose}
      savedCompose={yaml}
      change={change}
      canReveal={false}
      canWrite
      canWriteEnv>
      <MonacoEditor value={compose} language="yaml" onValueChange={setCompose} />
    </StackFiles>
  );
}

const button = (name: string) => screen.getByRole('button', { name });

it('shows missing Compose inputs, keeps file controls contextual and leaves review to FormBuilder', async () => {
  const { user } = renderCitadel(<WebEditor saved={[config]} />);
  expect(screen.getByText('Variable references')).toBeInTheDocument();
  expect(screen.getByText('1 missing')).toBeVisible();
  expect(screen.getByText('Missing')).toBeVisible();
  fireEvent.change(screen.getByLabelText('yaml'), { target: { value: 'image: app:${TAG:-latest}' } });
  expect(screen.queryByText('1 missing')).not.toBeInTheDocument();
  expect(screen.getByText('1 using a default')).toBeVisible();
  expect(screen.getByText('Using Compose default')).toBeInTheDocument();
  await user.click(button('Add file menu'));
  await user.click(screen.getByRole('menuitem', { name: /Environment file/ }));
  const path = screen.getByLabelText('Relative file path');
  fireEvent.change(path, { target: { value: 'app.json' } });
  await user.click(button('Create file'));
  expect(screen.getByRole('alert')).toHaveTextContent('unique path');
  fireEvent.change(path, { target: { value: '.env' } });
  await user.click(button('Create file'));
  expect(screen.queryByText('Variable references')).not.toBeInTheDocument();
  expect(screen.getByRole('switch', { name: 'Compose interpolation' })).toBeChecked();
  fireEvent.change(screen.getByLabelText('key_value'), { target: { value: 'TAG=private-sentinel' } });
  await user.click(button('app.json'));
  fireEvent.change(screen.getByLabelText('json'), { target: { value: '{"port":80}' } });
  expect(screen.queryByText(/Review changes/)).not.toBeInTheDocument();
  expect(within(button('app.json')).getByTitle('Unsaved changes')).toBeInTheDocument();
});

it('attributes SOPS secrets in Web Editor even when the private file has never been opened', async () => {
  const project = { ...env, path: 'demo.enc.env' };
  const compose =
    'services:\n  web:\n    environment:\n      MODE: ${APP_MODE:-development}\n      MESSAGE: ${APP_MESSAGE}';
  const form = (names?: Map<string, string[]>) => (
    <StackFiles
      git={false}
      files={[project]}
      saved={[project]}
      compose={compose}
      stackId="stack"
      sops={{ files: [{ path: project.path }], names }}
      canWrite
      canWriteEnv
      canReveal
      change={vi.fn()}>
      <MonacoEditor value={compose} language="yaml" onValueChange={vi.fn()} />
    </StackFiles>
  );
  const { user, rerender } = renderCitadel(form());
  expect(within(button(project.path)).getByText('SOPS')).toBeVisible();
  const summary = screen.getByText('Variable references');
  expect(summary).toHaveTextContent('2');
  expect(screen.getByText('Checked on deploy')).toBeVisible();
  expect(screen.getByText('APP_MODE')).not.toBeVisible();
  rerender(form(new Map([[project.path, ['APP_MODE', 'APP_MESSAGE']]])));
  await user.click(summary);
  const references = within(summary.closest('details')!);
  expect(references.getAllByText('SOPS')).toHaveLength(2);
  expect(references.getAllByText('SOPS')[0]).toHaveClass(categoryColors.amber.chip);
  expect(references.getAllByText(project.path)[0]).toBeVisible();
  expect(screen.queryByText('Checked on deploy')).toBeNull();
  expect(screen.getByLabelText('yaml')).toHaveValue(compose);
});

it('shares reference counts, sources and line navigation without offering manual links for Compose', async () => {
  const lookup = ['HOST', 'TOKEN'].map((name, i) => ({
    id: name,
    name,
    binding: { name, kind: i ? 'Secret' : 'Variable', scope: 'Stack', bindingId: name },
  }));
  const { user } = renderCitadel(
    <WebEditor
      lookup={lookup}
      saved={[
        { ...env, content: 'TAG=latest' },
        { ...config, content: 'host=${HOST}' },
      ]}
    />,
  );
  fireEvent.change(screen.getByLabelText('yaml'), {
    target: { value: 'image: app:${TAG}\ncommand: echo $HOST $HOST\nentrypoint: ${HOST} ${TOKEN}' },
  });
  expect(screen.getByText('Variable references')).toBeVisible();
  expect(screen.queryByText('Stack')).toBeNull();
  expect(screen.getByText('Variable')).toHaveClass(categoryColors.emerald.chip);
  expect(screen.getByText('Secret')).toHaveClass(categoryColors.amber.chip);
  await user.click(screen.getByText('Variable references'));
  expect(screen.getByText('3 references')).toBeVisible();
  expect(screen.getAllByText('.env')).toHaveLength(2);
  expect(screen.queryByRole('button', { name: /Link variable|Link secret|Link all|Unlink/ })).toBeNull();
  const host = within(screen.getByText('HOST').parentElement!);
  expect(host.getByText('Line 2')).toBeVisible();
  await user.click(host.getByRole('button', { name: 'Next reference line' }));
  expect(host.getByText('Line 3')).toBeVisible();
  await user.click(button('app.json'));
  expect(screen.getByText('Variable references')).toBeVisible();
  expect(screen.getByText('1 to review')).toBeVisible();
  expect(screen.getByText('Variable')).toHaveClass(categoryColors.emerald.chip);
  expect(button('Link variable')).toBeEnabled();
  expect(screen.queryByRole('button', { name: /Link all/ })).toBeNull();
});

it('shows service usage and interpolation help without flagging application placeholders', async () => {
  const { user } = renderCitadel(<WebEditor saved={[{ ...env, content: 'MODE=dev\nAPP=${OTHER}' }]} />);
  fireEvent.change(screen.getByLabelText('yaml'), { target: { value: 'services: {nginx: {env_file: ./.env}}' } });
  await user.click(button('.env'));
  expect(screen.getByText('Used by nginx')).toBeVisible();
  expect(screen.queryByText(/UTF-8|2 lines/)).toBeNull();
  expect(screen.queryByText(/to review/)).toBeNull();
  const toggle = screen.getByRole('switch', { name: 'Compose interpolation' });
  expect(toggle).toHaveAccessibleDescription(/service’s env_file/);
  await user.click(toggle);
  expect(toggle).not.toBeChecked();
  expect(screen.getByLabelText('key_value')).toHaveValue('MODE=dev\nAPP=${OTHER}');
  fireEvent.change(screen.getByLabelText('key_value'), { target: { value: 'MODE=prod' } });
  expect(screen.queryByText('Variable references')).toBeNull();
  expect(screen.queryByText(/UTF-8|1 line/)).toBeNull();
});

it('loads a saved config on selection, ignores cancelled reads and retries a missing revision', async () => {
  const file = { ...config, content: undefined };
  const change = vi.fn();
  const { user, apiClient } = renderCitadel(
    <StackFiles git={false} stackId="stack" files={[file]} saved={[file]} change={change} canWrite canReveal={false}>
      <MonacoEditor value={yaml} language="yaml" onValueChange={vi.fn()} />
    </StackFiles>,
  );
  let finish!: () => void;
  const slow = new Promise((resolve) => {
    finish = () => resolve({ data: [{ ...config, content: 'cancelled' }] });
  });
  const read = vi
    .fn()
    .mockReturnValueOnce(slow)
    .mockResolvedValueOnce({ data: [] })
    .mockResolvedValue({ data: [config] });
  apiClient.api.getStackFiles = read;
  await user.click(button('app.json'));
  expect(screen.getByRole('status')).toHaveTextContent('Loading file');
  await user.click(button('app.json'));
  expect(read).toHaveBeenCalledOnce();
  await user.click(button('compose.yml'));
  expect(read.mock.calls[0][2].signal.aborted).toBe(true);
  await act(async () => {
    finish();
    await slow;
  });
  expect(screen.getByLabelText('yaml')).toHaveValue(yaml);
  await user.click(button('app.json'));
  expect(screen.getByRole('alert')).toHaveTextContent('load this file');
  await user.click(button('Retry'));
  expect(await screen.findByLabelText('json')).toHaveValue('{}');
  await user.click(button('compose.yml'));
  await user.click(button('app.json'));
  expect(screen.getByLabelText('json')).toHaveValue('{}');
  expect(read).toHaveBeenCalledTimes(3);
  expect(change).not.toHaveBeenCalled();
});

it('tracks rename, order and removal by revision without marking remaining files as moved', async () => {
  const { user } = renderCitadel(<WebEditor saved={[env, config]} />);
  await user.click(button('app.json'));
  await user.click(button('Rename file'));
  fireEvent.change(screen.getByLabelText('Relative file path'), { target: { value: 'config/app.yaml' } });
  await user.click(button('Rename'));
  expect(button('config/app.yaml')).toHaveAttribute('aria-pressed', 'true');
  expect(screen.getByLabelText('yaml')).toHaveValue('{}');
  await user.click(button('File actions'));
  await user.click(screen.getByRole('menuitem', { name: 'Move earlier' }));
  expect(within(button('config/app.yaml')).getByTitle('Unsaved changes')).toBeInTheDocument();
  expect(within(button('.env')).getByTitle('Unsaved changes')).toBeInTheDocument();
  await user.click(button('File actions'));
  await user.click(screen.getByRole('menuitem', { name: 'Remove file' }));
  expect(screen.queryByRole('button', { name: 'config/app.yaml' })).not.toBeInTheDocument();
  expect(within(button('.env')).queryByTitle('Unsaved changes')).not.toBeInTheDocument();
  expect(button('compose.yml')).toHaveAttribute('aria-pressed', 'true');
});

it('opens only .env for a Git editor and keeps the selected tab when another attachment is edited', async () => {
  const other = { ...env, path: 'app.env', revision: 'app' };
  const change = vi.fn();
  const view = (files: StackFileView[]) => (
    <StackFiles git stackId="stack" saved={[other, env]} files={files} change={change} canWrite canWriteEnv canReveal />
  );
  const { apiClient, user, rerender, queryClient } = renderCitadel(view([]));
  const read = vi
    .fn()
    .mockResolvedValueOnce({ data: [{ ...env, content: 'TAG=one' }] })
    .mockResolvedValueOnce({ data: [{ ...other, content: 'MODE=test' }] });
  apiClient.api.getStackFiles = read;
  rerender(view([other, env]));
  expect(screen.getByRole('heading', { name: 'Private environment files' })).toBeVisible();
  expect(await screen.findByDisplayValue('TAG=one')).toBeVisible();
  expect(button('.env')).toHaveAttribute('aria-pressed', 'true');
  expect(read).toHaveBeenCalledOnce();
  expect(read.mock.calls[0][1]).toEqual({ revision: 'env', download: false });
  expect(change).not.toHaveBeenCalled();
  await user.click(button('app.env'));
  fireEvent.change(await screen.findByDisplayValue('MODE=test'), { target: { value: 'MODE=prod' } });
  rerender(view(change.mock.calls[0][0]));
  expect(button('app.env')).toHaveAttribute('aria-pressed', 'true');
  expect(screen.getByDisplayValue('MODE=prod')).toBeVisible();
  await user.click(button('.env'));
  expect(screen.getByDisplayValue('TAG=one')).toBeVisible();
  expect(read).toHaveBeenCalledTimes(2);
  expect(JSON.stringify(queryClient.getQueriesData({}))).not.toContain('TAG=one');
});

it('waits for a read-only Git user to open private text explicitly', async () => {
  const view = (files: StackFileView[]) => (
    <StackFiles git stackId="stack" files={files} change={vi.fn()} canWrite={false} canReveal />
  );
  const { user, rerender, apiClient } = renderCitadel(view([]));
  const read = vi.fn().mockResolvedValue({ data: [{ ...env, content: 'TAG=one' }] });
  apiClient.api.getStackFiles = read;
  rerender(view([env]));
  expect(read).not.toHaveBeenCalled();
  await user.click(button('Open .env'));
  expect(await screen.findByDisplayValue('TAG=one')).toBeVisible();
  expect(read).toHaveBeenCalledOnce();
});

it('lists locked private filenames on Git Stacks without selecting or loading them', async () => {
  const { apiClient, user } = renderCitadel(
    <StackFiles git saved={[env]} stackId="stack" files={[env]} change={vi.fn()} canWrite={false} canReveal={false} />,
  );
  apiClient.api.getStackFiles = vi.fn();
  expect(button('.env')).toBeDisabled();
  await user.click(button('.env'));
  expect(button('.env')).toHaveAttribute('aria-pressed', 'false');
  expect(screen.getByText(/Reveal private env files/)).toBeVisible();
  expect(screen.queryByRole('textbox')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Replace contents' })).toBeNull();
  expect(apiClient.api.getStackFiles).not.toHaveBeenCalled();
});

it('limits Git attachments to private files and keeps replacement separate from reveal', async () => {
  function GitFiles() {
    const [files, change] = useState<StackFileView[]>([env]);
    return (
      <StackFiles
        git
        directory="services/api"
        saved={[env]}
        stackId="stack"
        files={files}
        change={change}
        canWrite
        canWriteEnv
        canReveal={false}
      />
    );
  }
  const { user } = renderCitadel(<GitFiles />);
  expect(button('Add environment file')).toBeVisible();
  expect(screen.getByText('services/api/.env')).toBeVisible();
  expect(screen.queryByText('Add configuration file')).not.toBeInTheDocument();
  expect(screen.queryByText('Reveal private file')).not.toBeInTheDocument();
  await user.click(button('Replace contents'));
  expect(within(button('.env')).getByTitle('Unsaved changes')).toBeInTheDocument();
  expect(screen.queryByText('View diff')).not.toBeInTheDocument();
});

it('requires an absolute container destination for managed files and allows editing it', async () => {
  function Managed() {
    const [files, setFiles] = useState<ConfigFile[]>([]);
    return <ManagedFiles files={files} disabled={false} onChange={setFiles} />;
  }
  const { user } = renderCitadel(<Managed />);
  await user.click(button('Add configuration file'));
  await user.type(screen.getByLabelText('Filename'), 'app.json');
  const target = screen.getByLabelText('Container destination');
  expect(target).toHaveValue('/etc/app.json');
  fireEvent.change(target, { target: { value: 'invalid' } });
  await user.click(button('Create file'));
  expect(screen.getByRole('alert')).toHaveTextContent('absolute destination');
  fireEvent.change(target, { target: { value: '/app/config.json' } });
  await user.click(button('Create file'));
  expect(screen.getByLabelText('json')).toBeInTheDocument();
  expect(screen.queryByText('View diff')).not.toBeInTheDocument();
  await user.click(button('Edit file location'));
  expect(screen.getByLabelText('Container destination')).toHaveValue('/app/config.json');
});

it('flags a re-imported variable even on an inactive config file until the new source is confirmed', async () => {
  const binding = { bindingId: 'original', name: 'SITE', kind: 'Variable', scope: 'Deployment' };
  const replacement = { ...binding, bindingId: 'replacement' };
  const lookup = [{ id: replacement.bindingId, name: binding.name, binding: replacement }];
  function Managed() {
    const [files, setFiles] = useState<ConfigFile[]>([
      { path: 'first.json', target: '/etc/first.json', content: '{}' },
      { ...config, target: '/etc/app.json', content: '{"site":"${SITE}"}', bindings: [binding] },
    ]);
    return <ManagedFiles files={files} lookup={lookup} disabled={false} onChange={setFiles} />;
  }
  const { user } = renderCitadel(<Managed />);
  expect(within(button('app.json')).getByLabelText('Review variable references')).toBeVisible();
  await user.click(button('app.json'));
  expect(screen.getByText(/A linked variable is missing or changed/)).toBeVisible();
  await user.click(button('Confirm source'));
  expect(screen.queryByLabelText('Review variable references')).toBeNull();
  expect(screen.queryByText(/A linked variable is missing or changed/)).toBeNull();
  expect(screen.getByText('Linked to Citadel')).toBeVisible();
  expect(screen.getByLabelText('json')).toHaveValue('{"site":"${SITE}"}');
});

it('requires explicit linking, reviews new secret destinations and blocks project use', async () => {
  const lookup = [
    {
      id: 'one',
      name: 'TOKEN',
      binding: { bindingId: 'one', scope: 'Stack', kind: 'Secret', name: 'TOKEN', secretRef: 'opaque' },
    },
  ];
  const { user } = renderCitadel(<WebEditor lookup={lookup} />);
  await user.click(button('Add file menu'));
  await user.click(screen.getByRole('menuitem', { name: /Environment file/ }));
  fireEvent.change(screen.getByLabelText('Relative file path'), { target: { value: 'env/api.env' } });
  await user.click(button('Create file'));
  const field = screen.getByLabelText('key_value');
  fireEvent.change(field, { target: { value: 'PASSWORD=${TOKEN}' } });
  expect(screen.getByText('Not linked')).toBeInTheDocument();
  expect(screen.getByText('PASSWORD')).toBeInTheDocument();
  expect(screen.queryByText('Stack')).toBeNull();
  expect(screen.getByText('Secret')).toHaveClass(categoryColors.amber.chip);
  await user.click(screen.getByText('Variable references'));
  expect(screen.getByText('1 to review')).toBeVisible();
  expect(screen.getByText('Secret')).not.toBeVisible();
  await user.click(screen.getByText('Variable references'));
  await user.click(button('Link secret'));
  expect(field).toHaveValue('PASSWORD=${TOKEN}');
  fireEvent.change(field, { target: { value: 'PASSWORD=${TOKEN' } });
  fireEvent.change(field, { target: { value: 'PASSWORD=${TOKEN}' } });
  expect(screen.getByText('Linked to Citadel')).toBeInTheDocument();
  fireEvent.change(field, { target: { value: 'PASSWORD=${TOKEN}\nOTHER=${TOKEN}' } });
  expect(screen.getByText('Review source')).toBeVisible();
  expect(screen.getByText('1 to review')).toBeVisible();
  expect(screen.getByText('2 references')).toBeVisible();
  expect(screen.getByText('PASSWORD, OTHER')).toBeInTheDocument();
  await user.click(button('Confirm source'));
  await user.click(screen.getByRole('switch', { name: 'Compose interpolation' }));
  expect(screen.getByText(/Secret links require/)).toBeInTheDocument();
  await user.click(button('Unlink'));
  expect(screen.queryByText('Review source')).not.toBeInTheDocument();
});

it('records source-only edits and leaves placeholders unchanged through bulk review', async () => {
  const saved = [{ ...config, content: '{"host":"${HOST}","port":"${PORT}"}' }];
  const lookup = ['HOST', 'PORT'].map((name) => ({
    id: name,
    name,
    binding: { name, kind: 'Variable', scope: 'Global', bindingId: name },
  }));
  const { user } = renderCitadel(<WebEditor saved={saved} lookup={lookup} />);
  await user.click(button('app.json'));
  expect(screen.getAllByText('Global')).toHaveLength(2);
  expect(screen.getAllByRole('button', { name: 'Link variable' })).toHaveLength(2);
  expect(within(button('app.json')).queryByTitle('Unsaved changes')).toBeNull();
  await user.click(button('Link all (2)'));
  expect(screen.getByLabelText('json')).toHaveValue(saved[0].content);
  expect(within(button('app.json')).getByTitle('Unsaved changes')).toBeInTheDocument();
  expect(screen.queryByText('View diff')).not.toBeInTheDocument();
  expect(screen.getAllByRole('button', { name: 'Unlink' })).toHaveLength(2);
  expect(screen.queryByText(/linked bindings|UTF-8/)).toBeNull();
  expect(screen.getByText('Linked to Citadel')).toBeVisible();
  await user.click(screen.getAllByRole('button', { name: 'Unlink' })[0]);
  expect(screen.getByText('Not linked')).toBeVisible();
  expect(button('Unlink')).toBeVisible();
  expect(screen.getByText('1 to review')).toBeVisible();
});

it('links only eligible names and leaves changed sources for individual confirmation', async () => {
  const lookup = ['HOST', 'PORT', 'MODE', 'TOKEN', 'REGION'].map((name) => ({
    id: name,
    name,
    binding: { name, kind: name === 'TOKEN' ? 'Secret' : 'Variable', scope: 'Stack', bindingId: name },
  }));
  const saved = [
    {
      ...config,
      content: '${HOST}:${PORT} ${HOST} ${MODE} ${TOKEN} ${UNKNOWN} ${REGION}',
      bindings: [{ ...lookup[2].binding, bindingId: 'old-mode' }, lookup[4].binding],
    },
  ];
  const { user } = renderCitadel(<WebEditor saved={saved} lookup={lookup} />);
  await user.click(button('app.json'));
  await user.click(button('Link all (2)'));
  expect(screen.queryByRole('button', { name: /Link all/ })).toBeNull();
  expect(button('Confirm source')).toBeVisible();
  expect(screen.getByText('Review source')).toBeVisible();
  expect(screen.getByText(/Secret links require/)).toBeVisible();
  expect(screen.getByText('Not linked')).toBeVisible();
  expect(screen.getAllByRole('button', { name: 'Unlink' })).toHaveLength(4);
  expect(screen.getByLabelText('json')).toHaveValue(saved[0].content);
});

it.each(['Environment', 'Config'])('keeps the approved %s source through undo, save and reopen', async (kind) => {
  const managed = kind === 'Config';
  const binding = {
    name: 'TOKEN',
    kind: managed ? 'Variable' : 'Secret',
    bindingId: 'token',
    scope: 'Stack',
    ...(managed ? {} : { secretRef: 'opaque', destinations: ['PASS'] }),
  };
  const lookup = [{ id: 'token', name: 'TOKEN', binding }];
  const content = 'PASS=${TOKEN}';
  let saved: StackFileView[] = [
    { path: managed ? 'app.json' : 'api.env', kind, project: false, content, bindings: [binding] },
  ];
  function Editor() {
    const [files, setFiles] = useState(saved);
    const save = () => {
      saved = files.map(fileForSave);
    };
    return (
      <>
        <StackFiles
          git={false}
          managed={managed}
          files={files}
          lookup={lookup}
          change={setFiles}
          canWrite
          canWriteEnv
          canReveal
        />
        <button onClick={save}>Save</button>
      </>
    );
  }
  const { user, rerender } = renderCitadel(<Editor />);
  const field = () => screen.getByLabelText(managed ? 'json' : 'key_value');
  fireEvent.change(field(), { target: { value: content.slice(0, -1) } });
  fireEvent.change(field(), { target: { value: content } });
  await user.click(button('Save'));
  rerender(<Editor key="reopened" />);
  expect(screen.getByText('Linked to Citadel')).toBeInTheDocument();
  fireEvent.change(field(), { target: { value: 'PASS=' } });
  await user.click(button('Save'));
  expect(saved[0].bindings).toEqual([]);
});

const encryptedText = 'TAG=ENC[first]\nsops_mac=ENC[mac]';

function textFile(name: string, text: string) {
  const file = new File([text], name);
  Object.defineProperty(file, 'arrayBuffer', { value: async () => new TextEncoder().encode(text).buffer });
  return file;
}

it('uses the referenced Config kind for a targeted .env upload', async () => {
  const { user, container } = renderCitadel(<WebEditor />);
  fireEvent.change(screen.getByLabelText('yaml'), {
    target: { value: 'services: {web: {configs: [app]}}\nconfigs: {app: {file: ./settings.env}}' },
  });
  await user.click(button('Upload'));
  const file = textFile('settings.env', 'test');
  await user.upload(container.querySelector<HTMLInputElement>('input[type=file]')!, file);
  expect(await screen.findByText('Configuration')).toBeVisible();
  expect(screen.queryByText(/Service web needs/)).toBeNull();
});

it.each([
  { host: true, restricted: false, error: 'load an existing Host project' },
  { host: false, restricted: true, error: 'permission to manage private Stack files' },
])(
  'rejects the entire batch if an encrypted file cannot be uploaded (host $host)',
  async ({ host, restricted, error }) => {
    const change = vi.fn();
    const { user, container } = renderCitadel(
      <StackFiles
        git={false}
        host={host}
        canWrite
        canWriteEnv
        canReveal
        files={[]}
        change={change}
        sops={{ files: [], restricted }}
      />,
    );
    const files = [textFile('app.env', 'MODE=demo'), textFile('api.enc.env', encryptedText)];
    await user.upload(container.querySelector<HTMLInputElement>('input[type=file]')!, files);
    expect(await screen.findByRole('alert')).toHaveTextContent(error);
    expect(change).not.toHaveBeenCalled();
  },
);

it('keeps an encrypted upload scoped to its service when Compose already references it', async () => {
  const { user, container } = renderCitadel(<WebEditor />);
  fireEvent.change(screen.getByLabelText('yaml'), {
    target: { value: 'services:\n  api:\n    image: nginx\n    env_file: ./api.enc.env' },
  });
  const file = textFile('api.enc.env', encryptedText);
  await user.upload(container.querySelector<HTMLInputElement>('input[type=file]')!, file);
  expect(await screen.findByText('Read-only')).toBeVisible();
  expect(screen.getByRole('switch', { name: 'Compose interpolation' })).not.toBeChecked();
  expect(screen.getByText(/Used by api/)).toBeVisible();
});

it.each([
  { servicePaths: undefined, project: false },
  { servicePaths: ['api.env'], project: false },
  { servicePaths: [], project: true },
])('uses confirmed Git service paths $servicePaths for encrypted upload scope', async ({ servicePaths, project }) => {
  const change = vi.fn();
  const { user, container } = renderCitadel(
    <StackFiles
      git
      canWrite
      canWriteEnv
      canReveal
      files={[]}
      change={change}
      sops={{ files: [{ path: 'api.enc.env', useAs: 'api.env' }], servicePaths }}
    />,
  );
  const file = textFile('api.enc.env', encryptedText);
  await user.upload(container.querySelector<HTMLInputElement>('input[type=file]')!, file);
  expect(change).toHaveBeenCalledWith([expect.objectContaining({ path: file.name, kind: 'Environment', project })]);
});

it('opens an uploaded SOPS file read-only and replaces ciphertext without renaming or enabling inline edits', async () => {
  const { user, container, rerender } = renderCitadel(<WebEditor moving />);
  const upload = (name: string, text: string) =>
    user.upload(container.querySelector<HTMLInputElement>('input[type=file]')!, textFile(name, text));
  const original = encryptedText;
  await upload('secrets.enc', original);
  expect(await screen.findByRole('alert')).toHaveTextContent('Save the platform change');
  expect(screen.queryByText('secrets.enc')).toBeNull();
  rerender(<WebEditor />);
  await upload('secrets.enc', original);
  expect(await screen.findByText('Read-only')).toBeVisible();
  const editor = screen.getByLabelText('key_value');
  expect(screen.getByRole('switch', { name: 'Compose interpolation' })).toBeChecked();
  expect(editor).toHaveAttribute('readonly');
  expect(editor).toHaveValue(original);
  expect(screen.queryByRole('button', { name: 'Rename file' })).toBeNull();
  await user.click(button('Replace encrypted file'));
  await upload('plain.env', 'TAG=plain');
  expect(await screen.findByRole('alert')).toHaveTextContent('encrypted SOPS dotenv');
  expect(editor).toHaveValue(original);
  await user.click(button('Replace encrypted file'));
  const updated = 'TAG=ENC[second]\nsops_mac=ENC[mac]';
  await upload('other-name.env', updated);
  expect(editor).toHaveValue(updated);
  expect(button('secrets.enc')).toBeVisible();
  expect(screen.queryByText('other-name.env')).toBeNull();
});

it.each([
  {
    scope: LookupResourceType.Stack,
    path: 'stacks',
    event: 'StackInfoUpdated',
    useDetail: () => useStackGroup('r1').stack,
  },
  {
    scope: LookupResourceType.Deployment,
    path: 'deployments',
    event: 'DeploymentInfoUpdated',
    useDetail: () => useDeploymentGroup('r1').deployment,
  },
  {
    scope: LookupResourceType.SwarmService,
    path: 'swarmServices',
    event: 'SwarmServiceInfoUpdated',
    useDetail: () => useSwarmServiceGroup('r1').service,
  },
])(
  'refreshes $scope file sources without discarding edits when a binding is deleted and recreated',
  async ({ scope, path, event, useDetail }) => {
    const fake = new FakeRealtimeConnection();
    const resource = { id: 'r1', rowVersion: 1, spec: { image: { $type: 'External' } } };
    const binding = { bindingId: 'original', name: 'SITE', kind: 'Variable', scope: 'Global' };
    const file = { ...config, target: '/etc/app.json', content: '{"site":"${SITE}"}', bindings: [binding] };
    let sources = [{ id: binding.bindingId, name: binding.name, binding }];
    const lookup = vi.fn(() => HttpResponse.json(sources));
    server.use(
      http.get('*/api/v1/' + path + '/r1', () => HttpResponse.json(resource)),
      http.get('*/api/v1/lookup', lookup),
    );
    function Editor() {
      const detail = useDetail();
      const { data } = useRead('lookup', {
        query: {
          TargetResourceType: LookupResourceType.ResourceBinding,
          SourceResourceType: scope,
          SourceResourceId: 'r1',
        },
      });
      const [files, setFiles] = useState<ConfigFile[]>([file]);
      if (!detail) return null;
      return scope === LookupResourceType.Stack ? (
        <WebEditor saved={[file]} lookup={data?.data} />
      ) : (
        <ManagedFiles files={files} lookup={data?.data} disabled={false} onChange={setFiles} />
      );
    }
    const { user, queryClient } = renderCitadel(<Editor />, {
      groups: {
        connectionFactory: () => fake.asRealtimeConnection(),
        startConnection: () => fake.start(),
      },
    });
    await user.click(await screen.findByRole('button', { name: 'app.json' }));
    await screen.findByText('Linked to Citadel');
    await waitFor(() => expect(fake.invoke).toHaveBeenCalled());
    const draft = '{"site":"${SITE}", "editing":true}';
    fireEvent.change(screen.getByLabelText('json'), { target: { value: draft } });
    const list = (resourceId: string) => ['getResourceBindings', { scope, resourceId }];
    for (const id of ['r1', 'r2']) queryClient.setQueryData(list(id), { data: [] });
    const missing = { ...resource, bindingStatus: 'Missing' };
    sources = [];
    act(() => fake.emit(event, missing, 'update'));
    await screen.findByText('Review source');
    expect(screen.queryByRole('button', { name: 'Confirm source' })).toBeNull();
    expect(queryClient.getQueryState(list('r1'))?.isInvalidated).toBe(true);
    expect(queryClient.getQueryState(list('r2'))?.isInvalidated).toBe(false);
    act(() => fake.emit(event, missing, 'update'));
    expect(lookup).toHaveBeenCalledTimes(2);
    sources = [{ id: 'replacement', name: binding.name, binding: { ...binding, scope, bindingId: 'replacement' } }];
    act(() => fake.emit(event, missing, 'update', 'bindings'));
    await user.click(await screen.findByRole('button', { name: 'Confirm source' }));
    expect(screen.getByText('Linked to Citadel')).toBeVisible();
    expect(screen.getByLabelText('json')).toHaveValue(draft);
  },
);
