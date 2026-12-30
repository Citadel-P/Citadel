import { useState, type ComponentProps, type ReactNode } from 'react';
import { act, screen, waitFor } from '@testing-library/react';
import {
  HostEnvMode,
  type HostSelection,
  type HostFilesView,
  type StackFileView,
  type StackSpec,
} from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import type { StackInput } from './form';
import { useSopsReview } from './hooks/useSopsReview';
import { SopsPanel } from './sops';

const { review, tool, reload } = vi.hoisted(() => ({
  review: vi.fn(),
  tool: { ready: true, revision: 'tool-1' },
  reload: vi.fn(),
}));

vi.mock('@/lib/hooks', async (load) => ({
  ...(await load<typeof import('@/lib/hooks')>()),
  useMutate: (key: string) => ({ savePrivate: key === 'reviewStackSops' ? review : vi.fn() }),
}));

vi.mock('@/features/instance/tools', () => ({
  useSopsAvailability: () => ({ data: { data: tool } }),
  SopsInstallControl: ({ children, onReady }: { children: ReactNode; onReady: () => void }) => (
    <button onClick={onReady}>{children}</button>
  ),
}));

vi.mock('@/features/credentials/picker', async () => {
  const { useEffect } = await import('react');
  return {
    CredentialPicker: ({
      value,
      onChange,
      target,
      summary,
      onRevisionChange,
    }: {
      target: string;
      summary?: boolean;
      value?: { credentialId: string };
      onChange: (value: unknown) => void;
      onRevisionChange: (revision?: number) => void;
    }) => {
      const credentialId = value?.credentialId;
      useEffect(() => onRevisionChange(credentialId ? 1 : undefined), [onRevisionChange, credentialId]);
      if (summary) return <span>saved-key</span>;
      return <button onClick={() => onChange({ kind: 'Credential', credentialId: 'credential' })}>{target}</button>;
    },
  };
});

const commit = 'd'.repeat(40);
const git: StackSpec = { $type: 'Git', gitRepoId: 'repo', branch: 'main', composePaths: ['compose.yml'] };
const file = {
  path: 'secrets.enc.env',
  role: 'project',
  services: ['api'],
  missing: false,
  encrypted: true,
  names: [],
};
const service = {
  path: 'api.env',
  required: true,
  role: 'env_file',
  services: ['api'],
  missing: true,
  encrypted: false,
  names: [],
};
const config = { files: [{ path: file.path }], credentialId: 'credential', approval: 'old' };
const selection: HostSelection = {
  directory: '/srv/project',
  composePaths: ['compose.yaml'],
  envMode: HostEnvMode.Default,
  profiles: [],
  envFilePaths: [],
};
const web: StackSpec = { $type: 'WebEditor', composeFile: 'services: {}', sops: config };
const draft: StackFileView[] = [
  { path: file.path, kind: 'Environment', project: true, content: 'TAG=ENC[...]\nsops_mac=ENC[...]' },
];

function Form({
  initial,
  host,
  files,
  permitted = true,
  editingHost = false,
  sourceEdited = false,
  appliedGitCommit,
  bindLater = false,
  stackId,
}: {
  initial: StackSpec;
  host?: HostFilesView;
  files?: StackFileView[];
  permitted?: boolean;
  editingHost?: boolean;
  sourceEdited?: boolean;
  appliedGitCommit?: string;
  bindLater?: boolean;
  stackId?: string;
}) {
  const [update, setUpdate] = useState<Partial<StackInput>>({});
  const [access, setAccess] = useState(0);
  const spec = { ...initial, ...update.spec } as StackSpec;
  const sops = useSopsReview({
    platformId: 'platform',
    mode: bindLater ? 'files' : 'import',
    stackId,
    spec,
    rowVersion: 4,
    files,
    commit,
    host,
    appliedGitCommit,
    permitted,
    disabled: false,
    editingHost,
    sourceEdited,
    access,
    reselect: reload,
  });
  return (
    <>
      <SopsPanel model={sops.panel} set={setUpdate} />
      <button disabled={sops.blocked}>Save</button>
      <button
        onClick={() => {
          setUpdate({});
          setAccess((n) => n + 1);
        }}>
        Reset
      </button>
      <output data-testid="verified">{JSON.stringify(sops.verified)}</output>
      <output data-testid="project">{sops.names && [...sops.names.values()].flat().join(',')}</output>
      <output data-testid="pending">{JSON.stringify(sops.unbound)}</output>
      <output data-testid="change">{JSON.stringify(update)}</output>
    </>
  );
}

const button = (name: string) => screen.getByRole('button', { name });
const changes = () => JSON.parse(screen.getByTestId('change').textContent!);

beforeEach(() => {
  tool.revision = 'tool-1';
  tool.ready = true;
  reload.mockClear();
  review.mockReset().mockImplementation(({ data: { test, spec } }) => {
    const mapped = spec.sops?.files.find((f: { useAs?: string }) => f.useAs === 'api.env');
    return Promise.resolve({
      data: {
        files: [
          { ...file, names: test ? ['TAG'] : [] },
          mapped
            ? { ...service, path: mapped.path, encrypted: true, missing: false, names: test ? ['TOKEN'] : [] }
            : service,
        ],
        revision: 'checked-revision',
        needsReview: spec.sops?.approval === 'old',
        approval: test ? 'reviewed' : undefined,
      },
    });
  });
});

it('inspects an immutable Git revision and maps a missing service input before connecting one identity', async () => {
  const { user, rerender } = renderCitadel(<Form initial={git} />);
  await user.click(await screen.findByRole('button', { name: 'Supply api.env with SOPS' }));
  expect(review.mock.calls[0][0].data).toMatchObject({ spec: { commitSha: commit }, test: false });
  const source = screen.getByRole('textbox', { name: 'Encrypted source for api.env' });
  await user.type(source, './api.env');
  expect(button('Use as api.env')).toBeDisabled();
  await user.clear(source);
  await user.type(source, 'api.enc.env');
  await user.click(button('Use as api.env'));
  expect(button('Save')).toBeDisabled();
  expect(screen.queryByText('Connect credential')).toBeNull();
  await user.click(button('git:repo'));
  const selection = changes().spec.sops;
  expect(selection).toMatchObject({
    credentialId: 'credential',
    files: [{ path: file.path }, { path: 'api.enc.env', useAs: 'api.env' }],
  });
  expect(button('Save')).toBeDisabled();
  expect(await screen.findByText('Verified · 2 keys')).toHaveAttribute('title', commit);
  expect(review.mock.calls.filter(([request]) => request.data.test)).toHaveLength(1);
  expect(review.mock.lastCall![0].data).toMatchObject({
    test: true,
    revision: 'checked-revision',
    spec: { commitSha: commit, sops: selection },
  });
  expect(screen.getByTestId('project')).toHaveTextContent(/^TAG$/);
  expect(JSON.stringify(changes())).not.toContain('TOKEN');
  tool.revision = 'tool-2';
  rerender(<Form initial={git} />);
  expect(screen.getByTestId('project')).toBeEmptyDOMElement();
  expect(screen.getByText('Unverified')).toBeVisible();
});

it('restores approved project references in Config without opening the credential and drops stale references', async () => {
  const saved = { ...web, sops: { ...config, approval: 'saved' } };
  review.mockResolvedValueOnce({
    data: {
      files: [
        { ...file, referencedNames: ['APP_MODE'] },
        { ...service, missing: false, encrypted: true, referencedNames: ['SERVICE_ONLY'] },
      ],
      revision: 'saved-inputs',
      needsReview: false,
    },
  });
  const { rerender } = renderCitadel(<Form initial={saved} stackId="stack" bindLater />);
  await waitFor(() => expect(screen.getByTestId('project')).toHaveTextContent(/^APP_MODE$/));
  expect(review).toHaveBeenCalledTimes(1);
  expect(review.mock.calls[0][0].data.test).toBe(false);
  expect(screen.getByTestId('verified')).toBeEmptyDOMElement();
  rerender(<Form initial={saved} stackId="stack" bindLater permitted={false} />);
  expect(screen.getByTestId('project')).toBeEmptyDOMElement();
});

it('keeps approved project references during local Host edits only for the same revision and access', async () => {
  const initial: StackSpec = { $type: 'Host', host: selection, revision: 'disk', sops: config };
  const host = { target: 'identity', project: 'demo', revision: 'disk', files: [file] } as unknown as HostFilesView;
  const props = { initial, host, stackId: 'stack', bindLater: true };
  review.mockResolvedValue({
    data: { files: [{ ...file, referencedNames: ['APP_MODE'] }], revision: 'saved-inputs', needsReview: false },
  });
  const { rerender } = renderCitadel(<Form {...props} />);
  const project = screen.getByTestId('project');
  await waitFor(() => expect(project).toHaveTextContent(/^APP_MODE$/));
  rerender(<Form {...props} editingHost />);
  expect(project).toHaveTextContent(/^APP_MODE$/);
  expect(review).toHaveBeenCalledOnce();
  expect(review.mock.calls[0][0].data.test).toBe(false);
  rerender(<Form {...props} editingHost host={{ ...host, revision: 'new' }} />);
  expect(project).toBeEmptyDOMElement();
  rerender(<Form {...props} />);
  await waitFor(() => expect(project).toHaveTextContent(/^APP_MODE$/));
  rerender(<Form {...props} editingHost permitted={false} />);
  expect(project).toBeEmptyDOMElement();
});

it('drops an in-flight discovery when the Git source changes and never tests the credential', async () => {
  const page = (branch: string) => <Form initial={{ ...git, sops: config, branch }} stackId="stack" bindLater />;
  const response = (name: string) => ({
    data: { files: [{ ...file, referencedNames: [name] }], revision: name, needsReview: false },
  });
  let finish!: (value: unknown) => void;
  review.mockReturnValueOnce(new Promise((resolve) => (finish = resolve))).mockResolvedValueOnce(response('NEW'));
  const { rerender } = renderCitadel(page('main'));
  await waitFor(() => expect(review).toHaveBeenCalledOnce());
  const signal = review.mock.calls[0][0].params.signal as AbortSignal;
  rerender(page('release'));
  expect(signal.aborted).toBe(true);
  const project = screen.getByTestId('project');
  await waitFor(() => expect(project).toHaveTextContent(/^NEW$/));
  await act(async () => finish(response('OLD')));
  expect(project).toHaveTextContent(/^NEW$/);
  expect(review.mock.calls.map(([request]) => request.data.test)).toEqual([false, false]);
});

it('skips unchanged deployed Git inputs and inspects a different revision', async () => {
  const page = (appliedGitCommit: string) => (
    <Form initial={git} stackId="stack" appliedGitCommit={appliedGitCommit} bindLater />
  );
  const { rerender } = renderCitadel(page(commit));
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 350));
  });
  expect(review).not.toHaveBeenCalled();
  rerender(page('b'.repeat(40)));
  await waitFor(() => expect(review).toHaveBeenCalledOnce());
  expect(review.mock.calls[0][0].data).toMatchObject({ spec: { commitSha: commit }, test: false });
});

it('allows unrelated settings when Git review fails but keeps source changes blocked', async () => {
  const initial: StackSpec = { ...git, sops: config };
  review.mockRejectedValue({ error: { detail: 'Git snapshot unavailable' } });
  const page = (sourceEdited: boolean) => (
    <Form initial={initial} stackId="stack" bindLater sourceEdited={sourceEdited} />
  );
  const { rerender } = renderCitadel(page(false));
  expect(await screen.findByRole('alert')).toBeVisible();
  expect(button('Save')).toBeEnabled();
  expect(screen.getByTestId('pending')).toBeEmptyDOMElement();
  rerender(page(true));
  expect(button('Save')).toBeDisabled();
  expect(review.mock.calls.every(([request]) => !request.data.test)).toBe(true);
});

it('reuses the structural revision for a credential change and tests only the newly selected key', async () => {
  const initial: StackSpec = { ...git, sops: { ...config, credentialId: 'original-credential' } };
  const { user } = renderCitadel(<Form initial={initial} stackId="stack" />);
  await waitFor(() => expect(button('Test access')).toBeEnabled());
  await user.click(button('git:repo'));
  await screen.findByText('Verified · 1 key');
  expect(review.mock.calls.map(([r]) => [r.data.test, r.data.spec.sops.credentialId])).toEqual([
    [false, 'original-credential'],
    [true, 'credential'],
  ]);
  expect(changes().spec.sops.approval).toBeNull();
});

it('saves detected Git inputs without using an identity or requiring SOPS to be installed', async () => {
  tool.ready = false;
  renderCitadel(<Form initial={git} bindLater />);
  expect(await screen.findByText('Encrypted environment file detected')).toBeVisible();
  expect(button('Save')).toBeEnabled();
  expect(JSON.parse(screen.getByTestId('pending').textContent!)).toMatchObject({
    files: [{ path: file.path }],
    credentialId: null,
    approval: null,
  });
  expect(review.mock.calls.every(([request]) => !request.data.test)).toBe(true);
});

it('stages encrypted Host files on creation and links to Bindings for the first input already on disk', async () => {
  const initial: StackSpec = { $type: 'Host', host: selection, revision: 'disk' };
  const host = {
    target: 'identity',
    project: 'demo',
    revision: 'disk',
    files: [{ ...file, present: true }],
  } as unknown as HostFilesView;
  const { rerender } = renderCitadel(<Form initial={initial} host={host} bindLater />);
  await waitFor(() => expect(button('Save')).toBeEnabled());
  expect(JSON.parse(screen.getByTestId('pending').textContent!)).toMatchObject({
    files: [{ path: file.path }],
    credentialId: null,
  });
  rerender(<Form initial={initial} host={host} bindLater stackId="stack" />);
  expect(await screen.findByRole('link', { name: 'Configure binding' })).toHaveAttribute('href', '/#bindings');
  expect(screen.queryByText('Include new files')).toBeNull();
  expect(screen.getByTestId('pending')).toBeEmptyDOMElement();
  expect(changes()).toEqual({});
  expect(review.mock.calls.every(([request]) => !request.data.test)).toBe(true);
});

it('keeps connected SOPS details in Bindings while inspecting Files without using the key', async () => {
  review.mockResolvedValue({ data: { files: [file], revision: 'saved', needsReview: false } });
  renderCitadel(<Form initial={web} stackId="stack" bindLater />);
  await waitFor(() => expect(review).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(button('Save')).toBeEnabled());
  expect(screen.queryByText('Encrypted environment file detected')).toBeNull();
  expect(screen.queryByRole('link', { name: 'Manage binding' })).toBeNull();
  expect(screen.queryByText(file.path)).toBeNull();
  expect(screen.queryByText(/Project interpolation/)).toBeNull();
  expect(screen.queryByText('Test access')).toBeNull();
  expect(review.mock.calls[0][0].data.test).toBe(false);
});

it('cancels the queued check when the source changes after selecting a credential', async () => {
  const initial: StackSpec = { $type: 'WebEditor', composeFile: 'services: {}' };
  const { user, rerender } = renderCitadel(<Form initial={initial} files={draft} />);
  await user.click(button('web:platform'));
  rerender(<Form initial={{ ...initial, composeFile: 'services: {api: {image: nginx}}' }} files={draft} />);
  await waitFor(() => expect(button('Test access')).toBeEnabled());
  expect(review.mock.calls.every(([request]) => !request.data.test)).toBe(true);
});

it('requires a fresh test on consumer changes and fences a pending test when file content changes', async () => {
  const page = (props?: Partial<ComponentProps<typeof Form>>) => (
    <Form stackId="stack" initial={web} files={draft} {...props} />
  );
  const { user, rerender } = renderCitadel(page());
  expect(await screen.findByText(/review the file destinations/i)).toBeVisible();
  expect(button('Save')).toBeDisabled();
  expect(review.mock.calls[0][0].data).toMatchObject({
    stackId: 'stack',
    rowVersion: 4,
    spec: { files: draft },
    test: false,
  });
  await user.click(button('Test access'));
  expect(JSON.parse(screen.getByTestId('verified').textContent!)).toEqual({
    ...config,
    approval: 'reviewed',
    materialRevision: 1,
  });
  expect(changes()).toEqual({});
  expect(button('Save')).toBeEnabled();
  await user.click(button('Reset'));
  expect(button('Save')).toBeDisabled();
  expect(screen.getByTestId('project')).toBeEmptyDOMElement();
  expect(await screen.findByText('Review required')).toBeVisible();
  let resolve!: (value: unknown) => void;
  review.mockImplementationOnce(
    () =>
      new Promise((done) => {
        resolve = done;
      }),
  );
  await user.click(button('Test access'));
  const signal = review.mock.lastCall![0].params.signal as AbortSignal;
  rerender(page({ files: [{ ...draft[0], content: 'TAG=ENC[new]\nsops_mac=ENC[mac]' }] }));
  expect(signal.aborted).toBe(true);
  await act(async () =>
    resolve({ data: { revision: 'late', files: [{ ...file, names: ['OLD'] }], approval: 'late' } }),
  );
  expect(screen.getByTestId('project')).toBeEmptyDOMElement();
  expect(screen.getByTestId('verified')).toBeEmptyDOMElement();
  expect(changes()).toEqual({});
  rerender(page({ permitted: false }));
  expect(screen.getByText('Restricted')).toBeVisible();
  expect(screen.queryByText('Test access')).toBeNull();
});

it('keeps verified names from service-only Web uploads out of Monaco interpolation', async () => {
  const files = [{ ...draft[0], project: false }];
  review.mockImplementation(({ data: { test } }) =>
    Promise.resolve({
      data: {
        files: [{ ...file, role: 'env_file', names: test ? ['SERVICE_TOKEN'] : [] }],
        revision: 'current',
      },
    }),
  );
  const { user } = renderCitadel(<Form initial={web} files={files} />);
  await waitFor(() => expect(button('Test access')).toBeEnabled());
  await user.click(button('Test access'));
  expect(await screen.findByText(/Verified · 1 key/)).toBeVisible();
  expect(screen.getByTestId('project')).toBeEmptyDOMElement();
});

it('blocks a failed first connection until access is retested or the selection changes', async () => {
  const { user } = renderCitadel(<Form initial={{ ...web, sops: { ...config, approval: null } }} files={draft} />);
  await waitFor(() => expect(button('Test access')).toBeEnabled());
  expect(button('Save')).toBeEnabled();
  review.mockRejectedValueOnce({ error: { detail: 'Wrong identity' } });
  await user.click(button('Test access'));
  expect(await screen.findByRole('alert')).toBeVisible();
  expect(button('Save')).toBeDisabled();
  await user.click(button('Test access'));
  expect(await screen.findByText(/Verified · 1 key/)).toBeVisible();
  expect(button('Save')).toBeEnabled();
});

it('stores Host mappings once and reloads the project on alias changes', async () => {
  const initial: StackSpec = { $type: 'Host', host: selection, revision: 'disk' };
  const snapshot = {
    target: 'verified',
    project: 'demo',
    revision: 'disk',
    files: [
      { ...file, present: true },
      { ...service, present: false },
    ],
  } as unknown as HostFilesView;
  const { user } = renderCitadel(<Form initial={initial} host={snapshot} />);
  await user.click(button('host:platform:verified'));
  await screen.findByText(/Verified · 1 key/);
  expect(reload).not.toHaveBeenCalled();
  await user.click(button('Supply api.env with SOPS'));
  await user.type(screen.getByRole('textbox', { name: 'Encrypted source for api.env' }), 'api.enc.env');
  await user.click(button('Use as api.env'));
  expect(changes().spec.host).toBeUndefined();
  expect(changes().spec.sops.files).toContainEqual({ path: 'api.enc.env', useAs: 'api.env' });
  expect(reload).toHaveBeenCalledTimes(1);
  await waitFor(() => expect(review).toHaveBeenCalled());
  expect(review.mock.lastCall![0].data.spec).toMatchObject({ projectName: 'demo', revision: 'disk' });
  await user.click(button('Remove mapping'));
  expect(reload).toHaveBeenCalledTimes(2);
  expect(changes().spec.sops.files).toEqual([{ path: file.path }]);
});

it('does not suggest SOPS for optional inputs on a plain Host Stack', () => {
  const initial: StackSpec = { $type: 'Host', host: selection, revision: 'disk' };
  const host = {
    target: 'verified',
    project: 'bulk-nginx',
    revision: 'disk',
    files: [
      { path: '.env', role: 'project', required: false, present: false },
      { path: 'optional.env', role: 'env_file', required: false, present: false },
    ],
  } as unknown as HostFilesView;
  renderCitadel(<Form initial={initial} host={host} stackId="existing" bindLater />);
  expect(screen.queryByText(/SOPS/)).toBeNull();
  expect(button('Save')).toBeEnabled();
  expect(review).not.toHaveBeenCalled();
});

it('does not request SOPS access for uploaded files until Compose references them', () => {
  const initial: StackSpec = { $type: 'Host', host: selection, revision: 'disk' };
  const host = {
    target: 'verified',
    project: 'demo',
    revision: 'disk',
    files: [{ ...file, role: 'extra_env', present: true }],
  } as unknown as HostFilesView;
  renderCitadel(<Form initial={initial} host={host} stackId="existing" bindLater />);
  expect(screen.queryByText(/SOPS/)).toBeNull();
  expect(review).not.toHaveBeenCalled();
});

it('offers a mapping for an explicitly required Host file on a plain Stack', async () => {
  const initial: StackSpec = { $type: 'Host', host: selection, revision: 'disk' };
  const snapshot = {
    target: 'verified',
    project: 'demo',
    revision: 'disk',
    files: [{ path: '.env', role: 'project', required: true, present: false }],
  } as unknown as HostFilesView;
  const { user } = renderCitadel(<Form initial={initial} host={snapshot} />);
  expect(button('Save')).toBeEnabled();
  await user.click(button('Supply .env with SOPS'));
  await user.type(screen.getByRole('textbox', { name: 'Encrypted source for .env' }), 'protected.env');
  expect(review).not.toHaveBeenCalled();
  await user.click(button('Use as .env'));
  expect(changes().spec.sops.files).toEqual([{ path: 'protected.env', useAs: '.env' }]);
  expect(button('Save')).toBeDisabled();
});

it('keeps optional mappings available when an encrypted Host file is detected', () => {
  const initial: StackSpec = { $type: 'Host', host: selection, revision: 'disk' };
  const host = {
    target: 'verified',
    revision: 'disk',
    files: [
      { path: '.env', role: 'project', required: false, present: false },
      { ...file, present: true },
    ],
  } as unknown as HostFilesView;
  renderCitadel(<Form initial={initial} host={host} bindLater />);
  expect(button('Supply .env with SOPS')).toBeEnabled();
});

it('only suggests required missing inputs after reviewing a plain Git source', async () => {
  review.mockResolvedValueOnce({
    data: { files: [service, { ...service, path: 'optional.env', required: false }], revision: 'checked' },
  });
  renderCitadel(<Form initial={git} bindLater />);
  expect(await screen.findByRole('button', { name: 'Supply api.env with SOPS' })).toBeEnabled();
  expect(screen.queryByText('Supply optional.env with SOPS')).toBeNull();
});

it('submits the verified target and current file revision for a linked Host project', async () => {
  const host = { ...selection, target: 'verified' };
  const initial: StackSpec = { $type: 'Host', host, revision: 'previous', sops: config };
  const snapshot = {
    target: 'verified',
    project: 'demo',
    revision: 'current',
    files: [{ ...file, present: true }],
  } as unknown as HostFilesView;
  const { user } = renderCitadel(<Form stackId="stack" initial={initial} host={snapshot} />);
  await waitFor(() => expect(button('Test access')).toBeEnabled());
  await user.click(button('Test access'));
  expect(review).toHaveBeenCalledTimes(2);
  for (const [request] of review.mock.calls)
    expect(request.data).toMatchObject({
      stackId: 'stack',
      rowVersion: 4,
      spec: { projectName: 'demo', host, revision: 'current' },
    });
});

it('allows a single connection without a test, then requires review after credential rotation', async () => {
  const first: StackSpec = { ...web, sops: { ...config, approval: undefined } };
  const { user, rerender } = renderCitadel(<Form initial={first} files={draft} />);
  await waitFor(() => expect(button('Save')).toBeEnabled());
  expect(review.mock.calls.every(([request]) => !request.data.test)).toBe(true);
  const rotated: StackSpec = { ...web, sops: { ...config, approval: 'reviewed', materialRevision: 3 } };
  rerender(<Form initial={rotated} files={draft} stackId="stack" />);
  expect(button('Save')).toBeDisabled();
  await waitFor(() => expect(button('Test access')).toBeEnabled());
  await user.click(button('Test access'));
  expect(JSON.parse(screen.getByTestId('verified').textContent!)).toEqual({
    ...config,
    approval: 'reviewed',
    materialRevision: 1,
  });
  expect(changes()).toEqual({});
  expect(button('Save')).toBeEnabled();
});

it.each([
  [undefined, 'apps/api/'],
  ['.', ''],
  ['custom', 'custom/'],
])('uses the Git working directory (%s) for private attachment paths', async (workingDirectory, prefix) => {
  const initial: StackSpec = {
    ...git,
    $type: 'Git',
    gitRepoId: 'repo',
    branch: 'main',
    composePaths: ['apps/api/compose.yaml'],
    workingDirectory,
  };
  const { user } = renderCitadel(<Form initial={initial} files={draft} />);
  await user.click(button('git:repo'));
  expect(changes().spec.sops.files[0].path).toBe(prefix + file.path);
});
