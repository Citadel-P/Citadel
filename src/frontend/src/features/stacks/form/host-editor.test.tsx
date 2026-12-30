import { useState } from 'react';
import type { HostFileEdit } from './file-draft';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import type { HostFilesRequest, LookupResourceInfo, StackCapabilities, StackView } from '@/api/generated/api.types';
import { createQueryClient } from '@/query-client-wrapper';
import { ResourceTabs } from '@/components/custom/resource-tabs';
import { renderCitadelRoutes, renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { useTaskSheet } from '@/lib/atoms';
import { StackSource } from '@/api/generated/api.types';
import { StackGroupActions } from '../actions';
import { StopManagingStack, StackActions } from './actions';
import { HostAction, HostStatus } from './host-actions';
import { FormShell, defineField } from '@/components/custom/form-builder';
import { HostEditor, useHostEditor, HostDraftPreview } from './host-editor';
import { hostFromPath } from '@/lib/compose-files';

const monacoEditor = vi.hoisted(() => ({
  getModel: () => ({}),
  createDecorationsCollection: vi.fn(() => ({ clear: vi.fn() })),
}));

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({
    value,
    modelPath,
    completionItems,
    diagnostics,
    readOnly,
    onValueChange,
    onEditor,
  }: {
    value: string;
    modelPath: string;
    completionItems?: string[];
    diagnostics?: { message: string }[];
    readOnly: boolean;
    onValueChange: (v: string) => void;
    onEditor: (editor: typeof monacoEditor) => void;
  }) => (
    <textarea
      ref={(node) => {
        if (node) onEditor(monacoEditor);
      }}
      aria-label="File text"
      data-model-path={modelPath}
      data-completions={completionItems?.join(',')}
      data-diagnostics={diagnostics?.map((d) => d.message).join(',')}
      value={value}
      readOnly={readOnly}
      onChange={(e) => onValueChange(e.target.value)}
    />
  ),
  MonacoDiff: ({
    original,
    modified,
    title,
    language,
  }: {
    original: string;
    modified: string;
    title: string;
    language: string;
  }) => (
    <pre data-testid="changes" aria-label={title} data-language={language}>
      {original} → {modified}
    </pre>
  ),
}));
vi.mock('monaco-editor', () => ({ MarkerSeverity: { Error: 8, Warning: 4 } }));

const documents = [
  { path: 'compose.yaml', role: 'compose', writable: true, content: 'services: {} # private' },
  { path: '.env', role: 'project', writable: true, content: 'DB_PASS=private' },
  { path: '.env', role: 'env_file', writable: true, content: 'DB_PASS=private' },
  { path: 'app.conf', role: 'configs', writable: false, content: 'app config' },
  { path: 'secret', role: 'secrets', writable: false, content: 'never show' },
  { path: 'data', role: 'bind', writable: false, content: 'never show' },
];
const stack = {
  id: 's',
  name: 'test',
  rowVersion: 3,
  platformId: 'p',
  stackSource: 'Host',
  status: 'Created',
  spec: { $type: 'Host', projectName: 'photos' },
} as StackView;
const endpoint = '*/api/v1/platforms/p/host-stack-files';
function host() {
  const calls: HostFilesRequest[] = [];
  const files = structuredClone(documents).map((f) => ({ ...f, revision: 'initial', present: true, required: true }));
  const state = {
    status: 200,
    saveStatus: 200,
    newInput: false,
    canAddFiles: false,
    saved: ['compose.yaml'],
    uncertain: [] as string[],
    changes: [] as string[],
  };
  server.use(
    http.post(endpoint, async ({ request }) => {
      const body = (await request.json()) as HostFilesRequest;
      calls.push(body);
      if (state.newInput && body.action === 'Members') {
        return HttpResponse.json({ problem: 'New input requires administrator review.' });
      }
      const status = body.action === 'Save' ? state.saveStatus : state.status;
      if (status !== 200) return HttpResponse.json({ status, detail: 'File changed' }, { status });
      return HttpResponse.json({
        canAddFiles: state.canAddFiles,
        files: files.map(({ content, ...f }) => ({
          ...f,
          ...(f.present && body.path === f.path ? { content, original: 'private original' } : {}),
        })),
        project: 'photos',
        services: ['web'],
        containers: ['Members', 'PreviewMembers'].includes(body.action) ? ['photos-web-1'] : [],
        revision: 'disk',
        changedFiles: state.changes,
        saved: state.saved,
        uncertain: state.uncertain,
      });
    }),
  );
  return { calls, files, state };
}

function EditorForm({
  version,
  lookup,
  protectedFiles,
  sopsNames,
  pendingProtection,
}: {
  version: number;
  lookup?: LookupResourceInfo[];
  protectedFiles?: { path: string }[];
  sopsNames?: ReadonlyMap<string, string[]>;
  pendingProtection?: boolean;
}) {
  const controller = useHostEditor();
  const [drafts, setDrafts] = useState(new Map<string, HostFileEdit>());
  return (
    <>
      <FormShell
        mode="edit"
        saveLabel="Save Changes"
        original={{ files: '' }}
        update={{}}
        setUpdate={() => {}}
        pendingChanges={controller.pendingChanges}
        saveDisabled={controller.saveDisabled}
        onSave={async () => {
          await controller.save();
          setDrafts(new Map());
        }}
        onReset={() => {
          controller.reset();
          setDrafts(new Map());
        }}
        renderPreview={(settings) => (
          <HostDraftPreview controller={controller} platformId="p" stackId="s" settings={settings} />
        )}
        schema={{
          General: {
            items: [
              defineField<{ files: string }>({
                key: 'files',
                label: 'Files',
                render: () => (
                  <HostEditor
                    controller={controller}
                    drafts={drafts}
                    onDraftsChange={setDrafts}
                    firstPath="compose.yaml"
                    request={{ stackId: 's' }}
                    platformId="p"
                    rowVersion={3}
                    writable
                    canView
                    updatedAt={version}
                    protectedFiles={protectedFiles}
                    sopsNames={sopsNames}
                    pendingProtection={pendingProtection}
                    lookup={lookup}
                  />
                ),
              }),
            ],
          },
        }}
      />
      <HostAction stack={stack} action="Read" />
    </>
  );
}

function page(version = 0, lookup?: LookupResourceInfo[]) {
  return <EditorForm version={version} lookup={lookup} />;
}

const button = (name: string) => screen.getAllByRole('button', { name })[0];
const editor = () => screen.getByRole('textbox', { name: 'File text' });
const edit = (value: string) => fireEvent.change(editor(), { target: { value } });

it('splits absolute paths, keeping nested overrides in explicit project directories', () => {
  const base = hostFromPath('/opt/stacks/photos/compose.yaml');
  expect(base).toMatchObject({ directory: '/opt/stacks/photos', composePaths: ['compose.yaml'] });
  expect(
    hostFromPath('/opt/stacks/photos/config/base.yaml', { ...base, composePaths: ['config/compose.yml', 'prod.yaml'] }),
  ).toMatchObject({ directory: '/opt/stacks/photos', composePaths: ['config/base.yaml', 'prod.yaml'] });
});

it('shows the active filename once and keeps editor actions available across tabs', async () => {
  host();
  const { user } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  expect(screen.getByText('compose.yaml')).toBeVisible();
  const model = () => screen.getByLabelText('File text').getAttribute('data-model-path');
  expect(model()).toMatch(/^file:\/\/\/citadel-[^/]+\/compose\.yaml$/);
  expect(button('Download file')).toBeEnabled();
  await user.click(button('Expand editor'));
  await user.click(button('Collapse editor'));
  await user.click(button('app.conf'));
  await screen.findByDisplayValue('app config');
  expect(screen.getByText('app.conf')).toBeVisible();
  expect(model()).toMatch(/\/input$/);
  await user.hover(screen.getByText('Read-only'));
  expect(await screen.findByRole('tooltip')).toHaveTextContent('This configuration file is read-only on the host.');
  expect(button('Download file')).toBeEnabled();
});

function upload(name: string, text: string) {
  const file = new File([text], name);
  Object.defineProperty(file, 'arrayBuffer', { value: async () => new TextEncoder().encode(text).buffer });
  return file;
}

function writableHost() {
  const result = host();
  result.state.canAddFiles = true;
  result.files.splice(2, 1);
  Object.assign(result.files[1], { revision: '', present: false, required: false, writable: false });
  return result;
}

it('explains why files cannot be added to a read-only project', async () => {
  host();
  const { user, container } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  const add = button('Add file menu');
  expect(add).toBeDisabled();
  await user.hover(add.parentElement!);
  expect(await screen.findByRole('tooltip')).toHaveTextContent('writable project directory');
  expect(container.querySelector('input[type=file]')).toBeNull();
});

it('creates an absent .env and a configuration file through shared preview and save', async () => {
  const { state, calls } = writableHost();
  const { user, queryClient } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  await user.click(button('.env'));
  await user.click(await screen.findByRole('button', { name: 'Create file' }));
  expect(editor()).toHaveValue('');
  edit('TAG=private-draft');
  await waitFor(() => expect(button('Add file menu')).toBeEnabled());
  await user.click(button('Add file menu'));
  await user.click(screen.getByRole('menuitem', { name: /Configuration file/ }));
  const field = screen.getByLabelText('Relative file path');
  fireEvent.change(field, { target: { value: 'app.conf' } });
  await user.click(button('Create file'));
  expect(await screen.findByRole('alert')).toHaveTextContent('unique path');
  fireEvent.change(field, { target: { value: 'config/site.conf' } });
  await user.click(button('Create file'));
  edit('port=8080');
  await user.click(button('Preview Changes'));
  expect(await screen.findByTestId('changes')).toHaveAccessibleName('Added file');
  expect(screen.getByTestId('changes')).toHaveTextContent('→ port=8080');
  await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: '.env' }));
  expect(screen.getByTestId('changes')).toHaveTextContent('→ TAG=private-draft');
  await user.keyboard('{Escape}');
  expect(calls.some((call) => call.action === 'Save')).toBe(false);
  state.saved = ['.env', 'config/site.conf'];
  await user.click(button('Save Changes'));
  await waitFor(() =>
    expect(calls.filter((call) => call.action === 'Save')).toEqual([
      {
        action: 'Save',
        stackId: 's',
        rowVersion: 3,
        edits: [
          { path: '.env', kind: 'Environment', content: 'TAG=private-draft', revision: '' },
          { path: 'config/site.conf', kind: 'Config', content: 'port=8080', revision: '' },
        ],
      },
    ]),
  );
  expect(
    JSON.stringify([
      queryClient
        .getQueryCache()
        .getAll()
        .map((q) => q.state.data),
      queryClient.getMutationCache().getAll(),
      localStorage,
      sessionStorage,
    ]),
  ).not.toContain('private-draft');
});

it('targets a protected upload at the optional .env path and allows reset without writing', async () => {
  const { calls } = writableHost();
  const { user, container } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  await user.click(button('.env'));
  await user.click(await screen.findByRole('button', { name: 'Upload file' }));
  const encrypted = 'TOKEN=ENC[AES256_GCM,data:... ]';
  await user.upload(container.querySelector<HTMLInputElement>('input[type=file]')!, upload('other.enc.env', encrypted));
  expect(await screen.findByDisplayValue(encrypted)).toHaveAttribute('readonly');
  expect(within(button('.env')).getByText('SOPS')).toBeVisible();
  expect(screen.queryByText('other.enc.env')).toBeNull();
  await waitFor(() => expect(button('Save Changes')).toBeEnabled());
  await user.click(button('Reset'));
  expect(await screen.findByText('Optional file absent')).toBeVisible();
  expect(calls.every((call) => call.action === 'Read')).toBe(true);
});

it('uploads multiple files, blocks a conflicting creation and preserves new drafts', async () => {
  const { files, calls } = writableHost();
  const { user, container, rerender } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  await user.click(button('Add file menu'));
  await user.click(screen.getByRole('menuitem', { name: 'Upload files' }));
  await user.upload(container.querySelector<HTMLInputElement>('input[type=file]')!, [
    upload('app.env', 'A=value'),
    upload('new.conf', 'port=80'),
  ]);
  expect(await screen.findByDisplayValue('A=value')).not.toHaveAttribute('readonly');
  await user.click(button('new.conf'));
  expect(editor()).toHaveValue('port=80');
  files.push({ ...files[0], role: 'extra_config', path: 'new.conf', content: 'on disk' });
  rerender(page(1));
  expect(await screen.findByText(/Changed on disk.*new.conf/)).toBeVisible();
  expect(editor()).toHaveValue('port=80');
  expect(button('Save Changes')).toBeDisabled();
  await user.click(button('Discard new file'));
  expect(screen.getByRole('dialog')).toHaveTextContent('new.conf');
  await user.keyboard('{Escape}');
  expect(editor()).toHaveValue('port=80');
  await user.click(button('Discard new file'));
  await user.click(button('Discard file'));
  expect(editor()).toHaveValue('A=value');
  await waitFor(() => expect(button('Save Changes')).toBeEnabled());
  expect(calls.every((call) => call.action === 'Read')).toBe(true);
});

it('uses the pending Compose references for uploads with ambiguous filenames', async () => {
  const { calls, state } = writableHost();
  const { user, container } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  edit(
    'services: { web: { image: nginx, env_file: settings, configs: [app] } }\nconfigs: { app: { file: app.env.template } }',
  );
  await user.click(button('Add file menu'));
  await user.click(screen.getByRole('menuitem', { name: 'Upload files' }));
  await user.upload(container.querySelector<HTMLInputElement>('input[type=file]')!, [
    upload('settings', 'MODE=demo'),
    upload('app.env.template', 'port=80'),
  ]);
  await screen.findByDisplayValue('MODE=demo');
  state.saved = ['settings', 'app.env.template', 'compose.yaml'];
  await waitFor(() => expect(button('Save Changes')).toBeEnabled());
  await user.click(button('Save Changes'));
  await waitFor(() =>
    expect(calls.find((c) => c.action === 'Save')?.edits).toEqual([
      expect.objectContaining({ path: 'compose.yaml' }),
      expect.objectContaining({ path: 'settings', kind: 'Environment' }),
      expect.objectContaining({ path: 'app.env.template', kind: 'Config' }),
    ]),
  );
});

it.each(['configs', 'extra_config', 'extra_env'])(
  'saves a writable %s with the selected revision after switching tabs',
  async (role) => {
    const { files, state, calls } = writableHost();
    const config = files.find((f) => f.role === 'configs')!;
    config.role = role;
    config.writable = true;
    const { user } = renderCitadel(page());
    await screen.findByDisplayValue(documents[0].content);
    await user.click(button(config.path));
    await screen.findByDisplayValue(config.content);
    edit('updated');
    config.revision = 'present';
    await user.click(button('compose.yaml'));
    await screen.findByDisplayValue(documents[0].content);
    state.saved = [config.path];
    await user.click(button('Save Changes'));
    await waitFor(() =>
      expect(calls.find((c) => c.action === 'Save')?.edits).toEqual([
        { path: config.path, revision: 'initial', content: 'updated' },
      ]),
    );
  },
);

it('keeps a protected dotenv read-only when another role and the host directory allow writes', async () => {
  const { files } = host();
  const ciphertext = 'KEY=ENC[...]\nsops_mac=ENC[...]';
  Object.assign(files[1], { content: ciphertext });
  Object.assign(files[2], { content: ciphertext, encrypted: true });
  const { user } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  await user.click(button('.env'));
  expect(within(button('.env')).getByText('SOPS')).toBeVisible();
  expect(screen.getByText('Read-only')).toBeVisible();
  expect(editor()).toHaveValue(ciphertext);
  expect(editor()).toHaveAttribute('readonly');
  edit('KEY=changed');
  expect(editor()).toHaveValue(ciphertext);
});

it('keeps configured SOPS inputs read-only after an external plaintext replacement', async () => {
  host();
  const { user } = renderCitadel(<EditorForm version={0} protectedFiles={[{ path: '.env' }]} />);
  await screen.findByDisplayValue(documents[0].content);
  await user.click(button('.env'));
  await screen.findByDisplayValue(documents[1].content);
  expect(editor()).toHaveAttribute('readonly');
});

it('waits for SOPS settings to be saved or reset before accepting host file edits', async () => {
  host();
  const { rerender } = renderCitadel(<EditorForm version={0} pendingProtection />);
  await screen.findByDisplayValue(documents[0].content);
  expect(screen.getByText('Save or reset SOPS changes before editing host files.')).toBeVisible();
  expect(editor()).toHaveAttribute('readonly');
  rerender(page());
  expect(editor()).not.toHaveAttribute('readonly');
});

it('passes shared variable diagnostics to Monaco only for Compose files', async () => {
  const { files } = host();
  files[0].content = 'services: { web: { image: "app:${invalid name}" } }';
  const { user } = renderCitadel(page());
  await screen.findByDisplayValue(files[0].content);
  expect(editor()).toHaveAttribute('data-diagnostics', 'Unsupported Compose variable expression.');
  await user.click(button('.env'));
  await screen.findByDisplayValue(documents[1].content);
  expect(editor()).not.toHaveAttribute('data-diagnostics');
  expect(editor()).not.toHaveAttribute('data-completions');
});

it('highlights the bound name inside a Compose default and clears it when the binding disappears', async () => {
  const { files, calls } = host();
  const line = '  APP_MODE: ${APP_MODE:-development}';
  files[0].content = line;
  files[0].writable = false;
  const binding = { bindingId: 'v', name: 'APP_MODE', kind: 'Variable', scope: 'Stack' };
  const { rerender } = renderCitadel(page());
  await screen.findByDisplayValue(line.trim());
  rerender(page(0, [{ id: 'v', name: binding.name, binding }]));
  expect(editor()).toHaveAttribute('data-completions', 'APP_MODE');
  const startColumn = line.lastIndexOf(binding.name) + 1;
  expect(monacoEditor.createDecorationsCollection).toHaveBeenCalledWith([
    {
      range: { startLineNumber: 1, endLineNumber: 1, startColumn, endColumn: startColumn + binding.name.length },
      options: expect.objectContaining({ inlineClassName: 'file-variable' }),
    },
  ]);
  const collection = monacoEditor.createDecorationsCollection.mock.results.at(-1)!.value;
  rerender(page(0, []));
  expect(collection.clear).toHaveBeenCalledOnce();
  expect(editor()).toHaveValue(line);
  expect(calls.map((c) => c.path)).toEqual(['compose.yaml']);
});

it('highlights a SOPS reference without opening the encrypted Host file', async () => {
  const { files, calls } = host();
  const line = '  DB: ${DB_PASS:?required}';
  files[0].content = line;
  const { user, rerender } = renderCitadel(<EditorForm version={0} sopsNames={new Map([['.env', ['DB_PASS']]])} />);
  await screen.findByDisplayValue(line.trim());
  const startColumn = line.indexOf('DB_PASS') + 1;
  expect(monacoEditor.createDecorationsCollection).toHaveBeenCalledWith([
    {
      range: { startLineNumber: 1, endLineNumber: 1, startColumn, endColumn: startColumn + 'DB_PASS'.length },
      options: { inlineClassName: 'file-secret', hoverMessage: { value: expect.stringContaining('SOPS secret') } },
    },
  ]);
  const summary = screen.getByText('Variable references');
  await user.click(summary);
  const references = within(summary.closest('details')!);
  expect(references.getByText('SOPS')).toBeVisible();
  expect(references.getByText('.env')).toBeVisible();
  const collection = monacoEditor.createDecorationsCollection.mock.results.at(-1)!.value;
  rerender(page());
  expect(collection.clear).toHaveBeenCalled();
  expect(calls.map((c) => c.path)).toEqual(['compose.yaml']);
});

it('loads one file on demand, coalesces roles, and never opens data or secret mounts', async () => {
  const { calls } = host();
  const { queryClient, user } = renderCitadel(page());
  expect(await screen.findByDisplayValue(documents[0].content)).not.toHaveAttribute('readonly');
  expect(calls.map((c) => c.path)).toEqual(['compose.yaml']);
  await user.click(button('.env'));
  expect(await screen.findByDisplayValue('DB_PASS=private')).not.toHaveAttribute('readonly');
  await user.click(button('app.conf'));
  expect(await screen.findByDisplayValue('app config')).toHaveAttribute('readonly');
  await user.click(button('secret'));
  await user.click(button('data'));
  expect(calls.filter((c) => c.path).map((c) => c.path)).toEqual(['compose.yaml', '.env', 'app.conf']);
  expect(
    JSON.stringify([
      queryClient
        .getQueryCache()
        .getAll()
        .map((q) => q.state.data),
      queryClient.getMutationCache().getAll(),
      localStorage,
      sessionStorage,
    ]),
  ).not.toContain('private');
});

it('refreshes clean files, saves only dirty inputs with their own revisions and keeps the draft after conflicts', async () => {
  const { files, calls, state } = host();
  const { user, rerender } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  files[0].content = 'services: {} # from SSH';
  rerender(page(1));
  await screen.findByDisplayValue(files[0].content);
  edit('services: {} # draft');
  expect(button('Deploy')).toBeDisabled();
  files[0].content = 'services: {} # changed again';
  files[0].revision = 'new';
  state.saveStatus = 409;
  await user.click(button('Save Changes'));
  expect(await screen.findByText(/Changed on disk/)).toHaveClass('text-destructive');
  expect(calls.filter((c) => c.action === 'Save')).toEqual([
    {
      action: 'Save',
      stackId: 's',
      rowVersion: 3,
      edits: [{ path: 'compose.yaml', content: 'services: {} # draft', revision: 'initial' }],
    },
  ]);
  expect(editor()).toHaveValue('services: {} # draft');
  expect(button('Save Changes')).toBeDisabled();
  await user.click(button('Preview Changes'));
  expect(await screen.findByTestId('changes')).toHaveTextContent(/changed again.*draft/);
  await user.keyboard('{Escape}');
  await user.click(button('Reset'));
  expect(await screen.findByDisplayValue(files[0].content)).toBeInTheDocument();
  expect(button('Deploy')).toBeEnabled();
});

it('does not reopen the old file for editing when the read after a save fails', async () => {
  const { state } = host();
  const { user } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  edit('services: {} # saved');
  state.status = 503;
  await user.click(button('Save Changes'));
  await screen.findByRole('button', { name: 'Reload' });
  expect(screen.queryByDisplayValue(documents[0].content)).toBeNull();
  expect(button('Save Changes')).toBeDisabled();
});

it('keeps an unresolved draft private until the project lists its file again', async () => {
  const { files, state } = host();
  const { user, rerender } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  edit('services: {} # changed');
  await user.click(button('.env'));
  await screen.findByDisplayValue('DB_PASS=private');
  edit('DB_PASS=new');
  state.uncertain = ['.env'];
  const removed = files.splice(1, 2);
  await user.click(button('Save Changes'));
  await screen.findByText(/Saved compose.yaml.*Uncertain .env/);
  await waitFor(() => expect(screen.queryByRole('button', { name: '.env' })).toBeNull());
  expect(screen.queryByDisplayValue('DB_PASS=new')).toBeNull();
  expect(button('Save Changes')).toBeDisabled();
  expect(button('Deploy')).toBeDisabled();
  files.push(...removed);
  rerender(page(2));
  expect(await screen.findByDisplayValue('DB_PASS=new')).toBeVisible();
  await waitFor(() => expect(button('Save Changes')).toBeEnabled());
});

it('retains the unresolved env edit after an interrupted save and clears all text on permission loss', async () => {
  const { state, calls } = host();
  const { user, rerender } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  edit('services: {} # changed');
  await user.click(button('.env'));
  await screen.findByDisplayValue('DB_PASS=private');
  edit('DB_PASS=new');
  state.uncertain = ['.env'];
  await user.click(button('Save Changes'));
  expect(await screen.findByText(/Saved compose.yaml.*Uncertain .env/)).toHaveClass('text-destructive');
  expect(calls.filter((c) => c.action === 'Save')[0].edits).toHaveLength(2);
  expect(await screen.findByDisplayValue('DB_PASS=new')).toBeInTheDocument();
  state.status = 403;
  rerender(page(2));
  await screen.findByText(/do not have permission/);
  expect(screen.queryByDisplayValue('DB_PASS=new')).not.toBeInTheDocument();
  expect(button('Save Changes')).toBeDisabled();
  expect(button('Preview Changes')).toBeDisabled();
});

function CurrentTask() {
  const { state } = useTaskSheet('Stack');
  return <output>{JSON.stringify(state.task)}</output>;
}

it('keeps an unchanged first deployment free of host notices and file lists', async () => {
  host();
  const { user } = renderCitadel(
    <>
      <HostStatus stack={stack} />
      <HostAction stack={stack} action="Read" />
      <CurrentTask />
    </>,
  );
  expect(screen.queryByText(/No Citadel deployment yet|drift repair are paused/)).toBeNull();
  await user.click(button('Deploy'));
  const dialog = within(await screen.findByRole('dialog'));
  await user.type(dialog.getByRole('textbox'), 'test');
  const confirm = dialog.getByRole('button', { name: 'Deploy' });
  await waitFor(() => expect(confirm).toBeEnabled());
  expect(dialog.queryByText(/compose\.yaml|Deploy saved settings/)).toBeNull();
  await user.click(confirm);
  await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('"hostRevision":"disk"'));
});

it.each(['Created', 'Failed'])(
  'deploys the reviewed disk revision without forcing recreation for a %s Stack',
  async (status) => {
    const { calls, state } = host();
    state.changes = ['.env'];
    const { user } = renderCitadel(
      <>
        <HostAction stack={{ ...stack, status, hasApplied: false } as StackView} action="Read" />
        <CurrentTask />
      </>,
    );
    await user.click(button('Deploy'));
    const dialog = await screen.findByRole('dialog');
    await within(dialog).findByText(/Changed files/);
    await user.type(within(dialog).getByRole('textbox'), 'test');
    await user.click(within(dialog).getByRole('button', { name: 'Deploy' }));
    expect(calls).toEqual([{ action: 'Read', stackId: 's', rowVersion: 3 }]);
    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('"hostRevision":"disk"'));
    expect(screen.getByRole('status')).toHaveTextContent('"recreate":false');
  },
);

function banner(changedFiles: string[], applied = false, canRevealPrivateEnvFiles = true) {
  const capabilities = { canWrite: true, canViewResourceBindings: true, canRevealPrivateEnvFiles } as StackCapabilities;
  const spec = { ...stack.spec, $type: 'Host', applied, changedFiles } as StackView['spec'];
  return <HostStatus stack={{ ...stack, capabilities, spec }} />;
}

it('distinguishes invalid Host files from pending changes and clears the error on recovery', () => {
  const problem = 'Invalid Compose YAML. Correct the document and reload.';
  const invalid = {
    ...stack,
    spec: { ...stack.spec, sourceProblem: problem, changedFiles: ['compose.yaml'] },
  } as StackView;
  const { rerender } = renderCitadel(<HostStatus stack={invalid} />);
  expect(screen.getByText(problem).closest('.bg-status-danger-subtle')).toBeVisible();
  expect(screen.queryByText('Pending host changes')).toBeNull();

  rerender(banner(['compose.yaml']));
  expect(screen.queryByText(problem)).toBeNull();
  expect(screen.getByText('Pending host changes').closest('.bg-status-warning-subtle')).toBeVisible();
  rerender(banner([]));
  expect(screen.queryByText('Pending host changes')).toBeNull();
});

it('opens the actual host diff from the banner and reads only the selected file', async () => {
  const { calls, state } = host();
  state.changes = ['compose.yaml', '.env'];
  const { user, rerender, queryClient } = renderCitadel(banner(state.changes));
  expect(calls).toEqual([]);
  await user.click(button('View changes'));
  const diff = await screen.findByTestId('changes');
  expect(diff).toHaveTextContent('private original → services: {} # private');
  expect(diff).toHaveAccessibleName('Initial files → Current host file');
  expect(diff).toHaveAttribute('data-language', 'yaml');
  await user.click(button('.env'));
  const env = await screen.findByTestId('changes');
  expect(env).toHaveTextContent('private original → DB_PASS=private');
  expect(env).toHaveAttribute('data-language', 'key_value');
  expect(calls.map((c) => c.path)).toEqual(['compose.yaml', '.env']);
  expect(
    JSON.stringify([
      queryClient
        .getQueryCache()
        .getAll()
        .map((q) => q.state.data),
      queryClient.getMutationCache().getAll(),
      localStorage,
      sessionStorage,
    ]),
  ).not.toContain('private');
  rerender(banner(state.changes, false, false));
  expect(screen.queryByTestId('changes')).toBeNull();
  expect(screen.queryByRole('button', { name: 'View changes' })).toBeNull();
});

it('marks changed editor tabs independently of unsaved drafts', async () => {
  const { state } = host();
  state.changes = ['compose.yaml'];
  const { user } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  expect(button('compose.yaml')).toHaveAccessibleDescription('Changed on host');
  expect(button('compose.yaml')).toHaveTextContent('Changed');
  expect(button('.env')).not.toHaveTextContent('Changed');
  edit('services: {} # unsaved');
  expect(button('compose.yaml')).toHaveTextContent('Changed · Unsaved');
  await user.click(button('Preview Changes'));
  expect(await screen.findByTestId('changes')).toHaveTextContent(/private.*unsaved/);
});

it('keeps secrets and bind mounts out of the comparison', async () => {
  const { state } = host();
  state.changes = ['secret', 'data'];
  const { user } = renderCitadel(banner(state.changes));
  await user.click(button('View changes'));
  expect(await screen.findByRole('alert')).toHaveTextContent('No text comparison');
  await user.click(button('data'));
  expect(await screen.findByRole('alert')).toHaveTextContent('No text comparison');
  expect(screen.queryByTestId('changes')).toBeNull();
});

it('does not open a file reused as a secret even when an env reference appears first', async () => {
  const { files, calls } = host();
  files.push({ ...files[1], role: 'secrets', writable: false });
  const { user } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  await user.click(button('.env'));
  expect(screen.getByText(/Contents unavailable/)).toBeInTheDocument();
  expect(calls.some((c) => c.path === '.env')).toBe(false);
  expect(screen.queryByRole('button', { name: 'Download file' })).toBeNull();
});

it('shows Deploy for a running Host import until its first successful deployment', () => {
  const imported = {
    ...stack,
    status: 'Healthy',
    hasApplied: false,
    imported: true,
    hasPendingDesiredChanges: false,
  } as StackView;
  const { rerender } = renderCitadel(<HostAction stack={imported} action="Read" />);
  expect(button('Deploy')).toBeEnabled();
  expect(button('Deploy')).toHaveAttribute('data-variant', 'outline');
  expect(button('Deploy')).not.toHaveClass('motion-safe:animate-pending-action');
  rerender(
    <HostAction
      stack={{ ...imported, spec: { ...imported.spec, $type: 'Host', changedFiles: ['.env'] } } as StackView}
      action="Read"
    />,
  );
  expect(button('Deploy')).toHaveClass('motion-safe:animate-pending-action');
  rerender(<HostAction stack={{ ...imported, imported: false, hasApplied: true }} action="Read" />);
  expect(button('Redeploy')).toBeEnabled();
});

it.each([
  [StackSource.Host, 'photos'],
  [StackSource.WebEditor, 'test'],
  [StackSource.Git, 'test'],
] as const)(
  'stops managing an offline %s Stack only with Delete permission and confirmation',
  async (stackSource, confirmation) => {
    const calls: unknown[] = [];
    server.use(
      http.post('*/api/v1/stacks/s/detach', async ({ request }) => {
        calls.push(await request.json());
        return new HttpResponse(null, { status: 204 });
      }),
    );
    const action = (canDelete: boolean) => (
      <StopManagingStack stack={{ ...stack, stackSource, capabilities: { canDelete } as StackCapabilities }} />
    );
    const { user, rerender } = renderCitadel(action(false));
    expect(screen.queryByRole('button', { name: 'Stop managing' })).toBeNull();
    rerender(action(true));
    await user.click(await screen.findByRole('button', { name: 'Stop managing' }));
    const dialog = await screen.findByRole('dialog');
    const confirm = within(dialog).getByRole('button', { name: 'Stop managing' });
    expect(confirm).toBeDisabled();
    await user.type(within(dialog).getByRole('textbox'), confirmation);
    await user.click(confirm);
    await waitFor(() => expect(calls).toEqual([{ rowVersion: 3, confirmation }]));
  },
);

it('guards deployment while editing and allows tab navigation without a separate Host dialog', async () => {
  host();
  const tabs = [
    { label: 'Config', Content: () => page() },
    { label: 'Services', Content: () => <div>Services panel</div> },
  ];
  const { user } = renderCitadelRoutes([
    {
      path: '/',
      element: (
        <>
          <HostStatus stack={stack} />
          <ResourceTabs resource={stack} tabs={tabs} localKey="host-tabs" />
        </>
      ),
    },
  ]);
  await screen.findByDisplayValue(documents[0].content);
  edit('services: {} # unsaved');
  expect(button('Deploy')).toBeDisabled();
  await user.click(screen.getByRole('tab', { name: 'Services' }));
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(await screen.findByText('Services panel')).toBeInTheDocument();
});

it('clears private text and exits Preview when the comparison read loses access', async () => {
  const { state } = host();
  const { user } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  edit('services: {} # unsaved');
  state.status = 403;
  await user.click(button('Preview Changes'));
  await screen.findByText(/do not have permission/);
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(screen.queryByDisplayValue('services: {} # unsaved')).toBeNull();
  expect(button('Save Changes')).toBeDisabled();
});

it('reauthorizes a private download and clears the editor when permission was revoked', async () => {
  const { state, calls } = host();
  const { user } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  await user.click(button('.env'));
  await screen.findByDisplayValue('DB_PASS=private');
  state.status = 403;
  await user.click(button('Download file'));
  await screen.findByText(/do not have permission/);
  expect(calls.filter((c) => c.path === '.env')).toHaveLength(2);
  expect(screen.queryByDisplayValue('DB_PASS=private')).toBeNull();
});

it('clears stale text during a failed realtime refresh and recovers on the next host update', async () => {
  const { state, files } = host();
  state.changes = ['compose.yaml'];
  const { user, queryClient, rerender } = renderCitadel(banner(state.changes, true));
  const refresh = (hostFilesUpdatedAt: number) =>
    queryClient.setQueryData(['getStack', { stackId: stack.id }], { data: stack, hostFilesUpdatedAt });
  await user.click(button('View changes'));
  expect(await screen.findByTestId('changes')).toHaveAccessibleName('Last deployed → Current host file');
  state.status = 503;
  refresh(1);
  await screen.findByRole('alert');
  expect(screen.queryByTestId('changes')).toBeNull();
  state.status = 200;
  files[0].content = 'services: {} # SSH edit';
  refresh(2);
  expect(await screen.findByTestId('changes')).toHaveTextContent('SSH edit');
  rerender(banner([], true));
  expect(screen.queryByRole('dialog')).toBeNull();
});

it('discards the deployment review on lost Apply permission and requires a fresh confirmation', async () => {
  const { calls, state } = host();
  state.changes = ['compose.yaml'];
  const action = (canApply: boolean) => (
    <HostAction stack={{ ...stack, capabilities: { canRead: true, canApply } as StackCapabilities }} action="Read" />
  );
  const { user, rerender } = renderCitadel(action(true));
  await user.click(button('Deploy'));
  await screen.findByText(/Changed files · compose.yaml/);
  rerender(action(false));
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(button('Deploy')).toBeDisabled();
  await user.hover(button('Deploy').parentElement!);
  expect(await screen.findByRole('tooltip')).toHaveTextContent('Requires Stack Execute and Apply.');
  expect(calls).toHaveLength(1);
  rerender(action(true));
  expect(screen.queryByRole('dialog')).toBeNull();
  await user.click(button('Deploy'));
  await screen.findByText(/Changed files · compose.yaml/);
  expect(calls.map((c) => c.action)).toEqual(['Read', 'Read']);
});

it('exposes the shared Delete action on Host Stacks and explains volume and file preservation', async () => {
  const { user } = renderCitadel(<StackActions.delete resource={stack} />);
  await user.click(button('Delete'));
  expect(await screen.findByText(/Volumes and host files are preserved/)).toBeInTheDocument();
});

it('protects unsaved Host changes from both removal actions', async () => {
  host();
  renderCitadel(
    <>
      {page()}
      <StackActions.delete resource={stack} />
      <StopManagingStack stack={{ ...stack, capabilities: { canDelete: true } as StackCapabilities }} />
    </>,
  );
  await screen.findByDisplayValue(documents[0].content);
  expect(button('Delete')).toBeEnabled();
  expect(button('Stop managing')).toBeEnabled();
  edit('services: {} # unsaved');
  expect(screen.queryByRole('button', { name: 'Delete' })).toBeNull();
  expect(button('Stop managing')).toBeDisabled();
});

it('offers bulk deletion for mixed Stack sources and blocks the selection while any Stack is busy', () => {
  const sources = Object.values(StackSource).map((stackSource) => ({ ...stack, stackSource, id: stackSource }));
  const { rerender } = renderCitadel(<StackGroupActions.delete resources={sources} />);
  expect(button('Delete')).toBeEnabled();
  rerender(
    <StackGroupActions.delete resources={[...sources, { ...stack, controlState: 'Processing' } as StackView]} />,
  );
  expect(button('Delete')).toBeDisabled();
});

it.each([false, true])('reviews unverified containers with the current revision (new input %s)', async (newInput) => {
  const { calls, state } = host();
  state.newInput = newInput;
  const reviewAction = newInput ? 'PreviewMembers' : 'Members';
  const queryClient = createQueryClient();
  queryClient.setQueryData(['getCurrentProfile', {}], { data: { authorization: { isAdministrator: true } } });
  const header = (needsContainerReview: boolean) => {
    const current = {
      ...stack,
      spec: {
        ...stack.spec,
        needsContainerReview,
        sourceProblem: newInput ? 'New input requires administrator review.' : undefined,
      },
    } as StackView;
    return (
      <>
        <HostStatus stack={current} />
        <HostAction stack={current} action="Read" />
      </>
    );
  };
  const { user, rerender } = renderCitadel(header(false), { queryClient });
  if (newInput) expect(screen.getByText('Host files need review').closest('.bg-status-warning-subtle')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Review containers' })).toBeNull();
  rerender(header(true));
  expect(button('Deploy')).toBeDisabled();
  expect(calls).toHaveLength(0);
  await user.click(button('Review containers'));
  if (newInput) {
    await user.click(await screen.findByRole('button', { name: 'Review new inputs' }));
    await screen.findByText(/Referenced files .*compose.yaml/);
  }
  await screen.findByText('photos-web-1');
  const dialog = within(screen.getByRole('dialog'));
  await user.type(dialog.getByRole('textbox'), 'test');
  await user.click(dialog.getByRole('button', { name: 'Review containers' }));
  await waitFor(() =>
    expect(calls).toEqual([
      { action: 'Members', stackId: 's', rowVersion: 3 },
      ...(newInput ? [{ action: reviewAction, stackId: 's', rowVersion: 3 }] : []),
      { action: reviewAction, stackId: 's', rowVersion: 3, revision: 'disk' },
    ]),
  );
  rerender(header(false));
  expect(screen.queryByText('Compose containers changed')).toBeNull();
  expect(button('Deploy')).toBeEnabled();
});
