import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import type { HostFilesRequest, StackCapabilities, StackView } from '@/api/generated/api.types';
import { ResourceTabs } from '@/components/custom/resource-tabs';
import { renderCitadelRoutes, renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { useTaskSheet } from '@/lib/atoms';
import { StackSource } from '@/api/generated/api.types';
import { StackGroupActions } from '../actions';
import { StopManagingStack, StackActions } from './actions';
import { HostAction, HostStatus } from './host-actions';
import { HostEditor } from './host-editor';
import { hostFromPath } from './host-selection';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({
    value,
    readOnly,
    onValueChange,
  }: {
    value: string;
    readOnly: boolean;
    onValueChange: (v: string) => void;
  }) => (
    <textarea
      aria-label="File text"
      value={value}
      readOnly={readOnly}
      onChange={(e) => onValueChange(e.target.value)}
    />
  ),
  MonacoDiff: ({ original, modified }: { original: string; modified: string }) => (
    <pre data-testid="changes">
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
    saved: ['compose.yaml'],
    uncertain: [] as string[],
    changes: [] as string[],
  };
  server.use(
    http.post(endpoint, async ({ request }) => {
      const body = (await request.json()) as HostFilesRequest;
      calls.push(body);
      const status = body.action === 'Save' ? state.saveStatus : state.status;
      if (status !== 200) return HttpResponse.json({ status, detail: 'File changed' }, { status });
      return HttpResponse.json({
        files: files.map(({ content, ...f }) => ({
          ...f,
          ...(body.path === f.path ? { content, original: 'private original' } : {}),
        })),
        project: 'photos',
        services: ['web'],
        containers: [],
        revision: 'disk',
        changedFiles: state.changes,
        saved: state.saved,
        uncertain: state.uncertain,
      });
    }),
  );
  return { calls, files, state };
}

function page(version = 0) {
  return (
    <>
      <HostEditor
        firstPath="compose.yaml"
        request={{ stackId: 's' }}
        platformId="p"
        rowVersion={3}
        writable
        canView
        updatedAt={version}
      />
      <HostAction stack={stack} action="Read" />
    </>
  );
}

const button = (name: string) => screen.getByRole('button', { name });
const editor = () => screen.getByRole('textbox', { name: 'File text' });
const edit = (value: string) => fireEvent.change(editor(), { target: { value } });

it('splits absolute paths, keeping nested overrides in explicit project directories', () => {
  const base = hostFromPath('/opt/stacks/photos/compose.yaml');
  expect(base).toMatchObject({ directory: '/opt/stacks/photos', composePaths: ['compose.yaml'] });
  expect(
    hostFromPath('/opt/stacks/photos/config/base.yaml', { ...base, composePaths: ['config/compose.yml', 'prod.yaml'] }),
  ).toMatchObject({ directory: '/opt/stacks/photos', composePaths: ['config/base.yaml', 'prod.yaml'] });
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
  await user.click(button('Save to host'));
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
  expect(button('Save to host')).toBeDisabled();
  await user.click(button('Compare with disk'));
  expect(await screen.findByTestId('changes')).not.toHaveTextContent('draft');
  await user.click(button('Show original text'));
  expect(screen.getByTestId('changes')).toHaveTextContent(/changed again.*draft/);
  const confirm = vi.spyOn(window, 'confirm').mockReturnValueOnce(false).mockReturnValueOnce(true);
  await user.click(button('Reload'));
  expect(button('Deploy')).toBeDisabled();
  await user.click(button('Reload'));
  expect(await screen.findByDisplayValue(files[0].content)).toBeInTheDocument();
  expect(button('Deploy')).toBeEnabled();
  confirm.mockRestore();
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
  await user.click(button('Save to host'));
  expect(await screen.findByText(/Saved compose.yaml.*Uncertain .env/)).toHaveClass('text-destructive');
  expect(calls.filter((c) => c.action === 'Save')[0].edits).toHaveLength(2);
  expect(await screen.findByDisplayValue('DB_PASS=new')).toBeInTheDocument();
  state.status = 403;
  rerender(page(2));
  await screen.findByText(/do not have permission/);
  expect(screen.queryByDisplayValue('DB_PASS=new')).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Save to host' })).toBeNull();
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

it('compares disk with the stored reference and masks inline values until deliberately shown', async () => {
  const { state } = host();
  state.changes = ['compose.yaml'];
  const { user } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  await user.click(button('View changes'));
  expect(await screen.findByTestId('changes')).not.toHaveTextContent('private');
  await user.click(button('Show original text'));
  expect(screen.getByTestId('changes')).toHaveTextContent('private original → services: {} # private');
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
  const imported = { ...stack, status: 'Healthy', hasApplied: false } as StackView;
  const { rerender } = renderCitadel(<HostAction stack={imported} action="Read" />);
  expect(button('Deploy')).toBeEnabled();
  rerender(<HostAction stack={{ ...imported, hasApplied: true }} action="Read" />);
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

it('keeps unsaved Host drafts and the deployment guard active when a tab change is cancelled', async () => {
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
  await user.click(screen.getByRole('tab', { name: 'Services' }));
  await user.click(await screen.findByRole('button', { name: 'Keep editing' }));
  expect(editor()).toHaveValue('services: {} # unsaved');
  expect(button('Deploy')).toBeDisabled();
  await user.click(screen.getByRole('tab', { name: 'Services' }));
  await user.click(await screen.findByRole('button', { name: 'Discard' }));
  expect(await screen.findByText('Services panel')).toBeInTheDocument();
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

it('keeps masked comparison open when a refresh fails without showing raw text', async () => {
  const { state } = host();
  state.changes = ['compose.yaml'];
  const { user, rerender } = renderCitadel(page());
  await screen.findByDisplayValue(documents[0].content);
  await user.click(button('View changes'));
  expect(await screen.findByTestId('changes')).not.toHaveTextContent('private');
  state.status = 503;
  rerender(page(1));
  await screen.findByRole('alert');
  expect(screen.queryByDisplayValue(documents[0].content)).toBeNull();
  expect(button('Back to editor')).toBeEnabled();
  state.status = 200;
  rerender(page(2));
  expect(await screen.findByTestId('changes')).not.toHaveTextContent('private');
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
