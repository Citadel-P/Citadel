import { screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { useRef } from 'react';
import { HostEnvironment, HostSourceState, type StackView } from '@/api/generated/api.types';
import { AuthContext, useAuthContext } from '@/features/auth/auth-context';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { HostDeployment, HostSourcePanel } from './host-source';
import { StackActions } from './actions';
import { HostSelectionField, type LinkReview } from './host-selection';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({
    value,
    readOnly,
    language,
    onValueChange,
  }: {
    value: string;
    readOnly: boolean;
    language: string;
    onValueChange: (text: string) => void;
  }) => (
    <textarea
      aria-label="Compose draft"
      data-language={language}
      value={value}
      readOnly={readOnly}
      onChange={(event) => onValueChange(event.target.value)}
    />
  ),
  MonacoDiff: ({ modified }: { modified: string }) => <pre>{modified}</pre>,
}));

const project = {
  rootId: 'apps',
  projectDirectory: 'photos',
  projectName: 'photos',
  composePaths: ['compose.yaml'],
  envMode: 'Default',
  envFilePaths: [],
  profiles: [],
  destroyBeforeDeploy: false,
};

function DeploymentControl({ releaseId, disabled }: { releaseId?: string; disabled?: boolean }) {
  const rollbackRef = useRef<((id: string) => void) | null>(null);
  if (!releaseId) return <HostDeployment stackId="s1" disabled={disabled} />;
  return (
    <>
      <button type="button" disabled={disabled} onClick={() => rollbackRef.current?.(releaseId)}>
        Review rollback
      </button>
      <HostDeployment stackId="s1" rollbackRef={rollbackRef} disabled={disabled} />
    </>
  );
}

const documentsPreview = { $type: 'Documents', inputs: [], pendingSave: null };
const deploymentPreview = {
  $type: 'Deployment',
  expiresAt: null,
  reviewId: 'approved',
  changes: [],
  binds: [],
  outcome: null,
};

it('requires complete inputs and explicit mount approval on the loaded path and invalidates on edits', async () => {
  const review = vi.fn();
  const requestReview = vi.fn();
  const calls: unknown[] = [];
  const compose = {
    role: 'compose',
    path: 'compose.yaml',
    present: true,
    optional: false,
    readOnly: true,
    content: 'services:\n  web:\n    image: ${IMAGE}',
  };
  const dependencies = [
    { role: 'project', path: '.env', present: false, optional: true, readOnly: true },
    { role: 'env_file', path: 'db.env', present: true, optional: false, readOnly: true },
    { role: 'label_file', path: 'site.labels', present: true, optional: true, readOnly: true },
  ];
  let present = false;
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-file', async ({ request }) => {
      calls.push(await request.json());
      return HttpResponse.json({
        selection: project,
        canRender: false,
        needsName: false,
        services: ['web', 'db'],
        files: [
          compose,
          ...dependencies.map((file) => (file.role === 'env_file' ? { ...file, present } : file)),
          { role: 'configs', path: 'app.conf', present: true, optional: false, readOnly: true },
          { role: 'secrets', path: 'fixture.key', present: true, optional: false, readOnly: true },
          { role: 'bind', path: 'data', present: true, optional: false, readOnly: false },
        ],
      });
    }),
    http.post('*/api/v1/platforms/local/host-stack-projects', async ({ request }) => {
      requestReview(await request.json());
      return HttpResponse.json({
        linkReviewId: 'ok',
        incomplete: false,
        candidates: [],
        files: [
          compose,
          ...dependencies,
          { role: 'configs', path: 'app.conf', present: true, optional: false, readOnly: true },
        ],
        binds: [
          { source: 'data', service: 'web', target: '/data', directory: true, readOnly: false, createHostPath: true },
        ],
      });
    }),
  );
  const { user } = renderCitadel(
    <HostSelectionField platformId="local" roots={['apps']} canLoadFile onReview={review} />,
  );
  const input = screen.getByLabelText('Compose file on host');
  const path = '/opt/photos/compose.yaml';
  await user.type(input, path + '{Enter}');
  expect((await screen.findByText('db.env')).parentElement).toHaveTextContent('Missing');
  expect(screen.getByLabelText('Compose draft')).toHaveValue(compose.content);
  expect(screen.getByLabelText('Compose draft')).toHaveAttribute('readonly');
  expect(screen.getByText('Variable references')).toBeVisible();
  expect(screen.queryByText('Found')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Download file' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Expand editor' }));
  expect(screen.getByRole('button', { name: 'Collapse editor' })).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'site.labels' }));
  expect(screen.getByText('Service labels · Optional')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Reveal' })).toBeNull();
  expect(screen.getByText(/Complete the project selection/)).toBeVisible();
  expect(screen.getByText('Protected')).toBeVisible();
  expect(screen.queryByLabelText('Compose draft')).toBeNull();
  await user.click(screen.getByRole('button', { name: 'fixture.key' }));
  expect(screen.getByText(/without reading its contents/)).toBeVisible();
  expect(calls).toHaveLength(1);
  expect(screen.getByText('Optional · absent')).toBeVisible();
  expect(screen.getByText('2 services')).toBeVisible();
  expect(screen.getByRole('button', { name: 'app.conf' })).toBeVisible();
  const files = within(input.closest('section')!);
  const allow = { name: 'Allow mounts and review' };
  expect(screen.queryByRole('button', allow)).toBeNull();
  present = true;
  await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
  const submit = await files.findByRole('button', allow);
  expect(submit).toHaveAccessibleDescription(/access shown above/);
  expect(screen.queryByRole('button', { name: 'Review selection' })).toBeNull();
  expect(screen.queryByText('Link review')).toBeNull();
  expect(files.queryByRole('checkbox')).toBeNull();
  expect(requestReview).not.toHaveBeenCalled();
  await user.click(submit);
  await screen.findByText('Ready to link');
  expect(screen.getAllByRole('region', { name: 'Data mounts' })).toHaveLength(1);
  expect(screen.getByText('data').parentElement).toHaveTextContent('data → web · /data');
  expect(requestReview).toHaveBeenCalledExactlyOnceWith({
    rootId: project.rootId,
    includeCompose: true,
    selection: { ...project, $type: 'Host' },
  });
  expect(review).toHaveBeenCalledWith(expect.objectContaining({ hostReviewId: 'ok', fromFile: true }));
  expect(calls[0]).toMatchObject({
    path,
    includeCompose: true,
    additionalComposePaths: [],
    profiles: [],
    envMode: 'Default',
  });
  expect(screen.getByRole('heading', { name: 'Advanced' })).toBeVisible();
  await user.type(screen.getByLabelText('Profiles'), 'debug');
  expect(review).toHaveBeenLastCalledWith(null);
  expect(screen.queryByText('db.env')).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
  expect(await files.findByRole('button', allow)).toBeEnabled();
  expect(screen.queryByText('Ready to link')).toBeNull();
  expect(requestReview).toHaveBeenCalledOnce();
  expect(calls[2]).toMatchObject({ profiles: ['debug'] });
  await user.clear(input);
  expect(screen.getByLabelText('Profiles')).toHaveValue('');
  expect(screen.queryByText('db.env')).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Browse shared directories' }));
  expect(screen.getByRole('button', { name: 'Find projects' })).toBeVisible();
});

it('binds a one-use review to the selection and clears it after an edit', async () => {
  const review: { current: LinkReview | null } = { current: null };
  const calls: unknown[] = [];
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-projects', async ({ request }) => {
      const body = await request.json();
      calls.push(body);
      return HttpResponse.json(
        calls.length === 1
          ? { incomplete: false, candidates: [{ directory: 'photos', files: ['compose.yaml'] }] }
          : {
              incomplete: false,
              candidates: [],
              linkReviewId: 'review',
              binds: [{ service: 'web', target: '/data', directory: true, readOnly: false, createHostPath: true }],
            },
      );
    }),
  );
  const { user } = renderCitadel(
    <HostSelectionField
      platformId="local"
      roots={['apps']}
      onReview={(value) => {
        review.current = value;
      }}
    />,
  );
  expect(screen.getByText('apps')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Find projects' }));
  await user.click(await screen.findByRole('button', { name: /photos/ }));
  await user.click(screen.getByRole('button', { name: 'Review selection' }));
  await screen.findByText('Ready to link');
  expect(calls).toEqual([{ rootId: 'apps' }, { rootId: 'apps', selection: { $type: 'Host', ...project } }]);
  expect(screen.getByText('web · /data')).toBeInTheDocument();
  expect(screen.getByText(/Docker can create a directory/)).toBeInTheDocument();
  expect(review.current?.hostReviewId).toBe('review');
  await user.type(screen.getByRole('textbox', { name: 'Working directory' }), '.');
  expect(review.current).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Review selection' }));
  await screen.findByText('Ready to link');
  expect(review.current?.spec.workingDirectory).toBe('.');
  expect(calls[2]).toMatchObject({ selection: { workingDirectory: '.' } });
  await user.type(screen.getByLabelText('Compose project name'), '2');
  expect(review.current).toBeNull();
  expect(screen.queryByText('web · /data')).not.toBeInTheDocument();
  expect(screen.queryByText('Ready to link')).not.toBeInTheDocument();
});

it.each([true, false])(
  'keeps the selection and only routes verified unmanaged projects to import (%s)',
  async (unmanaged) => {
    const onImport = vi.fn();
    server.use(
      http.post('*/api/v1/platforms/local/host-stack-projects', () =>
        HttpResponse.json({ detail: 'Project already in use.' }, { status: 409 }),
      ),
      http.post('*/api/v1/platforms/local/unmanaged-compose-projects/photos/import-draft', () =>
        unmanaged
          ? HttpResponse.json({ previewFingerprint: 'verified', issues: [] })
          : new HttpResponse(null, { status: 409 }),
      ),
    );
    const { user } = renderCitadel(
      <HostSelectionField
        platformId="local"
        roots={['apps']}
        initialSelection={{ ...project, envMode: HostEnvironment.Default }}
        onReview={vi.fn()}
        onImport={onImport}
      />,
    );
    await user.click(screen.getByRole('button', { name: 'Review selection' }));
    if (unmanaged) {
      await user.click(await screen.findByRole('button', { name: 'Import Stack' }));
      expect(onImport).toHaveBeenCalledWith({ $type: 'Host', ...project });
    } else {
      await waitFor(() => expect(screen.getByRole('button', { name: 'Review selection' })).toBeEnabled());
      expect(screen.queryByRole('button', { name: 'Import Stack' })).toBeNull();
    }
  },
);

it('reviews the suggested name and resolves CLI env arguments exactly once from their invocation directory', async () => {
  const review: { current: LinkReview | null } = { current: null };
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-projects', () =>
      HttpResponse.json({ incomplete: false, candidates: [], linkReviewId: 'review', suggestedName: 'holiday' }),
    ),
  );
  const { user } = renderCitadel(
    <HostSelectionField
      platformId="local"
      roots={['apps']}
      onReview={(value) => {
        review.current = value;
      }}
    />,
  );
  await user.type(screen.getByLabelText('Project directory'), 'photos');
  await user.type(screen.getByLabelText('Compose project name'), 'deploy');
  await user.type(screen.getByLabelText(/Compose files in order/), 'deploy/compose.yaml{enter}ops/override.yaml');
  await user.click(screen.getByRole('combobox', { name: 'Project environment' }));
  await user.click(await screen.findByRole('option', { name: 'Selected files' }));
  await user.type(screen.getByLabelText('Directory where you run Compose'), 'ops');
  const files = screen.getByLabelText(/Environment files in order/);
  await user.type(files, '../../outside');
  const submit = screen.getByRole('button', { name: 'Review selection' });
  expect(submit).toBeDisabled();
  await user.clear(files);
  await user.type(files, '../env/prod.env{enter}last.env');
  expect(screen.getByText('env/prod.env')).toBeInTheDocument();
  expect(screen.getByText('ops/last.env')).toBeInTheDocument();
  await user.click(submit);
  await user.click(await screen.findByRole('button', { name: 'Use holiday' }));
  expect(review.current).toBeNull();
  await user.click(submit);
  await screen.findByText('Ready to link');
  expect(review.current?.spec).toMatchObject({
    projectName: 'holiday',
    composePaths: ['deploy/compose.yaml', 'ops/override.yaml'],
    envMode: 'Explicit',
    envFilePaths: ['env/prod.env', 'ops/last.env'],
  });
  expect(review.current?.spec.workingDirectory).toBeUndefined();
});

it('shows source changes separately from deployment and sends a versioned offline removal', async () => {
  const stack = {
    id: 's1',
    name: 'Photos',
    platformName: 'Local',
    rowVersion: 7,
    stackUpdateState: { $type: 'Host', sourceState: 'Changed' },
    capabilities: { canUnmanage: true, canReviewHostSource: true },
  } as StackView;
  const detach = vi.fn();
  const reviews = vi.fn();
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
      reviews(await request.json());
      return HttpResponse.json({
        $type: 'Comparison',
        selection: { ...project, workingDirectory: '.' },
        binds: [],
        changedFiles: ['.env'],
        summary: ['web · environment changed · values hidden'],
        bindChanges: [
          { service: 'web', target: '/data', kind: 'Replaced' },
          { service: 'web', target: '/uploads', kind: 'SourceChanged' },
          { service: 'db', target: '/cache', kind: 'Removed' },
        ],
        bindSourcesChanged: true,
        automaticMembership: false,
        deploymentAuthorized: false,
      });
    }),
    http.post('*/api/v1/stacks/s1/unmanage', async ({ request }) => {
      detach(await request.json());
      return new HttpResponse(null, { status: 204 });
    }),
  );
  const { user, queryClient } = renderCitadel(<HostSourcePanel stack={stack} />);
  const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
  expect(screen.getByText('Changed')).toBeInTheDocument();
  expect(screen.getByText('Strict')).toBeInTheDocument();
  expect(screen.getByText('Off')).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: /deploy/i })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Review changes' }));
  await screen.findByRole('heading', { name: 'Last manual review' });
  expect(reviews).toHaveBeenCalledExactlyOnceWith({ $type: 'Comparison' });
  expect(screen.getByText('.env')).toBeInTheDocument();
  expect(screen.getByText('web · environment changed · values hidden')).toBeInTheDocument();
  expect(invalidate).toHaveBeenCalledWith({ queryKey: ['getStack', { stackId: 's1' }] });
  expect(screen.getByText('Working directory · Project root (.)')).toBeInTheDocument();
  expect(screen.getByText('web · /uploads · Source path changed')).toBeInTheDocument();
  expect(screen.getByText('db · /cache · Bind removed')).toBeInTheDocument();
  expect(screen.getByText('web · /data · Source or parent replaced')).toBeInTheDocument();
  expect(screen.getByText('A bind source or parent was replaced')).toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Stop managing' }));
  const remove = screen.getByRole('button', { name: 'Remove link' });
  expect(remove).toBeDisabled();
  await user.type(screen.getByLabelText('Type the exact Compose project name'), 'photos');
  await user.click(remove);
  await waitFor(() => expect(detach).toHaveBeenCalledWith({ projectName: 'photos', rowVersion: 7 }));
  await waitFor(() => expect(invalidate).toHaveBeenCalledWith({ queryKey: ['listStacks'] }));
});

it('shows only basic Host state without source actions on the linked Platform', () => {
  const stack = {
    id: 's1',
    rowVersion: 7,
    stackUpdateState: { $type: 'Host', sourceState: 'Missing' },
    capabilities: { canRead: true, canReviewHostSource: false, canUnmanage: false },
  } as StackView;
  renderCitadel(<HostSourcePanel stack={stack} />);
  expect(screen.getByText('Missing')).toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Review changes' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: 'Stop managing' })).not.toBeInTheDocument();
});

it.each([false, true])(
  'reviews the exact replacement selection without allowing a project switch (conflict %s)',
  async (conflict) => {
    const stack = {
      id: 's1',
      platformId: 'local',
      rowVersion: 1,
      capabilities: { canReviewHostSource: true, canChangeHostSelection: true, canReadHostFiles: true },
    } as StackView;
    const changes: unknown[] = [];
    let reading: AbortSignal | undefined;
    let finish!: () => void;
    const delayed = new Promise<void>((resolve) => {
      finish = resolve;
    });
    server.use(
      http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
        if (((await request.json()) as { $type: string }).$type === 'Documents') {
          reading = request.signal;
          await delayed;
          return HttpResponse.json({ ...documentsPreview, documents: [{ fileId: 'original', path: 'compose.yaml' }] });
        }
        return HttpResponse.json({
          $type: 'Comparison',
          selection: project,
          fileIds: ['original'],
          changedFiles: [],
          bindChanges: [],
          binds: [],
          selectionChanged: false,
        });
      }),
      http.post('*/api/v1/stacks/s1/host-source/relink', async ({ request }) => {
        const body = await request.json();
        changes.push(body);
        if (conflict && changes.length === 2) return new HttpResponse(null, { status: 409 });
        return HttpResponse.json({
          reviewId: changes.length === 1 ? 'once' : null,
          changedFiles: ['prod.yml'],
          binds: [],
        });
      }),
    );
    const { user, queryClient } = renderCitadel(<HostSourcePanel stack={stack} />);
    await user.click(screen.getByRole('button', { name: 'Review changes' }));
    await screen.findByRole('button', { name: 'Open compose.yaml' });
    await user.click(await screen.findByRole('button', { name: 'Change selection' }));
    await user.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(screen.getByRole('button', { name: 'Open compose.yaml' })).toBeEnabled();
    await user.click(screen.getByRole('button', { name: 'Change selection' }));
    expect(screen.queryByLabelText('Compose project name')).not.toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Auto Update' })).toBeDisabled();
    expect(screen.getByRole('combobox', { name: 'Mode' })).toBeDisabled();
    expect(screen.getByRole('switch', { name: 'Destroy' })).toBeDisabled();
    const files = screen.getByLabelText('Compose files in order, one path per line');
    await user.type(files, '{enter}prod.yml');
    expect(screen.getByRole('button', { name: 'Confirm selection' })).toBeDisabled();
    await user.click(screen.getByRole('button', { name: 'Review selection' }));
    await screen.findByText(/Differences from the linked version/);
    if (conflict) {
      await user.click(screen.getByRole('button', { name: 'Confirm selection' }));
      await waitFor(() => expect(screen.queryByText(/Differences from the linked version/)).not.toBeInTheDocument());
      expect(screen.getByRole('button', { name: 'Confirm selection' })).toBeDisabled();
      expect(screen.getByLabelText('Compose files in order, one path per line')).toHaveValue('compose.yaml\nprod.yml');
      expect(screen.getByRole('button', { name: 'Review selection' })).toBeEnabled();
      return;
    }
    await user.click(screen.getByRole('button', { name: 'Check for interrupted saves' }));
    try {
      await waitFor(() => expect(reading).toBeDefined());
      await user.click(screen.getByRole('button', { name: 'Confirm selection' }));
      await waitFor(() => expect(changes).toHaveLength(2));
      await waitFor(() => expect(reading?.aborted).toBe(true));
    } finally {
      finish();
    }
    expect(screen.getByRole('button', { name: 'Open selected Compose documents' })).toBeEnabled();
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Open compose.yaml' })).not.toBeInTheDocument());
    expect(changes[1]).toEqual({ ...(changes[0] as object), reviewId: 'once' });
    expect(changes[1]).toMatchObject({
      selection: { projectName: 'photos', composePaths: ['compose.yaml', 'prod.yml'] },
    });
    expect(queryClient.getMutationCache().getAll()).toHaveLength(0);
  },
);

it('retains a draft through membership changes and clears it when the document leaves the selection', async () => {
  const view = (canExecute: boolean) => (
    <HostSourcePanel
      stack={
        {
          id: 's1',
          rowVersion: canExecute ? 2 : 1,
          capabilities: { canExecute, canReadHostFiles: true },
        } as StackView
      }
    />
  );
  let fileId = 'original';
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () =>
      HttpResponse.json({ ...documentsPreview, documents: [{ fileId, path: fileId + '.yaml' }] }),
    ),
    http.post('*/api/v1/stacks/s1/host-source/file', () =>
      HttpResponse.json({ contents: 'first', writable: true, guard: 'guard', rowVersion: 1 }),
    ),
  );
  const { user, rerender } = renderCitadel(view(false));
  const click = async (name: string) => user.click(await screen.findByRole('button', { name }));
  await click('Open selected Compose documents');
  await click('Open original.yaml');
  await user.type(await screen.findByLabelText('Compose draft'), ' private edit');
  rerender(view(true));
  expect(screen.getByLabelText('Compose draft')).toHaveValue('first private edit');
  await click('Check for interrupted saves');
  await waitFor(() => expect(screen.getByRole('button', { name: 'Check for interrupted saves' })).toBeEnabled());
  expect(screen.getByLabelText('Compose draft')).toHaveValue('first private edit');
  fileId = 'replacement';
  await click('Check for interrupted saves');
  await screen.findByRole('button', { name: 'Open replacement.yaml' });
  expect(screen.queryByLabelText('Compose draft')).not.toBeInTheDocument();
});

it('keeps an unresolved save after closing the draft and refreshes stale recovery reviews', async () => {
  const stack = { id: 's1', capabilities: { canReadHostFiles: true, canReviewHostSource: true } } as StackView;
  const reviews: (string | undefined)[] = [];
  let operationId = '';
  let writes = 0;
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () =>
      HttpResponse.json({ ...documentsPreview, documents: [{ fileId: 'file', path: 'compose.yaml' }] }),
    ),
    http.post('*/api/v1/stacks/s1/host-source/file', () =>
      HttpResponse.json({ contents: 'original', writable: true, guard: 'guard', rowVersion: 1 }),
    ),
    http.put('*/api/v1/stacks/s1/host-source/file', async ({ request }) => {
      const body = (await request.json()) as { operationId: string; reviewId?: string };
      if (!body.reviewId) {
        operationId = body.operationId;
        return HttpResponse.json({ operationId, status: 'Review', reviewId: 'write', changedFiles: ['compose.yaml'] });
      }
      writes++;
      return HttpResponse.json({ operationId, status: 'Unknown', changedFiles: [] });
    }),
    http.post('*/api/v1/stacks/s1/host-source/saves/:operation/resolve', async ({ request, params }) => {
      if (params.operation !== operationId) return new HttpResponse(null, { status: 404 });
      const { reviewId } = (await request.json()) as { reviewId?: string };
      reviews.push(reviewId);
      if (reviews.length === 2) return new HttpResponse(null, { status: 409 });
      return HttpResponse.json(
        reviewId
          ? { operationId, status: 'Resolved', changedFiles: [] }
          : { operationId, status: 'Review', reviewId: 'review-' + reviews.length, changedFiles: ['compose.yaml'] },
      );
    }),
  );
  const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
  const click = async (name: string) => user.click(await screen.findByRole('button', { name }));
  await click('Open selected Compose documents');
  await click('Open compose.yaml');
  await user.type(await screen.findByLabelText('Compose draft'), ' private draft');
  await click('Review save');
  await click('Confirm save');
  await screen.findByText(/Unknown.*Check the outcome/);
  expect(screen.getByRole('button', { name: 'Review changes' })).toBeDisabled();
  await click('Review save conflict');
  await click('Accept current disk without writing');
  await screen.findByText(/Recovery is not ready/);
  expect(screen.getByLabelText('Compose draft')).toHaveValue('original private draft');
  await click('Close and clear');
  expect(screen.queryByLabelText('Compose draft')).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Open compose.yaml' })).toBeDisabled();
  await click('Review save conflict');
  await click('Accept current disk without writing');
  await waitFor(() => expect(screen.getByRole('button', { name: 'Open compose.yaml' })).toBeEnabled());
  expect(reviews).toEqual([undefined, 'review-1', undefined, 'review-3']);
  expect(writes).toBe(1);
  await click('Open compose.yaml');
  await user.type(await screen.findByLabelText('Compose draft'), ' new edit');
  expect(screen.getByRole('button', { name: 'Review save' })).toBeEnabled();
  expect(screen.queryByText(/review expired/)).not.toBeInTheDocument();
});

it('keeps the draft and requires a fresh comparison after a rejected save', async () => {
  const stack = { id: 's1', capabilities: { canReadHostFiles: true } } as StackView;
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () =>
      HttpResponse.json({ ...documentsPreview, documents: [{ fileId: 'file', path: 'compose.yaml' }] }),
    ),
    http.post('*/api/v1/stacks/s1/host-source/file', () =>
      HttpResponse.json({ contents: 'original', writable: true, guard: 'guard', rowVersion: 1 }),
    ),
    http.put('*/api/v1/stacks/s1/host-source/file', async ({ request }) => {
      const { operationId, reviewId } = (await request.json()) as { operationId: string; reviewId?: string };
      return HttpResponse.json(
        reviewId
          ? { operationId, status: 'Rejected', changedFiles: [] }
          : { operationId, status: 'Review', reviewId: 'write', changedFiles: ['compose.yaml'] },
      );
    }),
  );
  const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
  const click = async (name: string) => user.click(await screen.findByRole('button', { name }));
  await click('Open selected Compose documents');
  await click('Open compose.yaml');
  await user.type(await screen.findByLabelText('Compose draft'), ' private edit');
  await click('Review save');
  await click('Confirm save');
  await screen.findByText(/Save rejected/);
  expect(screen.getByLabelText('Compose draft')).toHaveValue('original private edit');
  expect(screen.getByRole('button', { name: 'Review save' })).toBeDisabled();
  await click('Compare with disk');
  await click('Keep draft and review again');
  expect(screen.getByRole('button', { name: 'Review save' })).toBeEnabled();
});

it('explains unavailable documents and offers to reopen them after a previous save completes', async () => {
  const stack = { id: 's1', capabilities: { canReadHostFiles: true } } as StackView;
  let pendingSave: string | null = null;
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () =>
      HttpResponse.json({ ...documentsPreview, documents: [], pendingSave }),
    ),
    http.get('*/api/v1/stacks/s1/host-source/saves/previous-session', () =>
      HttpResponse.json({ operationId: 'previous-session', status: 'Saved', changedFiles: [] }),
    ),
  );
  const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
  const open = () => screen.getByRole('button', { name: 'Open selected Compose documents' });
  await user.click(open());
  await screen.findByText(/No documents are available/);
  expect(screen.queryByRole('button', { name: 'Check save status' })).not.toBeInTheDocument();
  pendingSave = 'previous-session';
  await user.click(open());
  await user.click(await screen.findByRole('button', { name: 'Check save status' }));
  await screen.findByText(/Saved on the host/);
  expect(open()).toBeEnabled();
  expect(screen.queryByText(/No documents are available/)).not.toBeInTheDocument();
});

it('rechecks the Stack after a missing save receipt without resubmitting the write', async () => {
  const stack = { id: 's1', capabilities: { canReadHostFiles: true } } as StackView;
  let checks = 0;
  const writes = vi.fn();
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () =>
      HttpResponse.json({
        ...documentsPreview,
        documents: [{ fileId: 'file', path: 'compose.yaml' }],
        pendingSave: ++checks <= 2 ? 'previous-session' : null,
      }),
    ),
    http.get('*/api/v1/stacks/s1/host-source/saves/previous-session', () => new HttpResponse(null, { status: 404 })),
    http.put('*/api/v1/stacks/s1/host-source/file', () => {
      writes();
      return new HttpResponse(null, { status: 500 });
    }),
  );
  const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
  await user.click(screen.getByRole('button', { name: 'Open selected Compose documents' }));
  await user.click(await screen.findByRole('button', { name: 'Check save status' }));
  await waitFor(() => expect(checks).toBe(2));
  expect(screen.getByRole('button', { name: 'Open compose.yaml' })).toBeDisabled();
  await user.click(screen.getByRole('button', { name: 'Check save status' }));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Open compose.yaml' })).toBeEnabled());
  expect(checks).toBe(3);
  expect(writes).not.toHaveBeenCalled();
});

it('allows recovery on a restored link without offering the file editor', async () => {
  const stack = {
    id: 's1',
    capabilities: { canReviewHostSource: true, canReadHostFiles: true, canRevokeHostDecisions: true },
  } as StackView;
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
      const { $type } = (await request.json()) as { $type: string };
      return HttpResponse.json(
        $type === 'Documents'
          ? { ...documentsPreview, documents: [{ fileId: 'doc', path: 'compose.yaml' }], pendingSave: 'interrupted' }
          : {
              $type: 'Comparison',
              selection: project,
              requiresReview: true,
              changedFiles: [],
              bindChanges: [],
              binds: [],
            },
      );
    }),
    http.post('*/api/v1/stacks/s1/host-source/saves/interrupted/resolve', () =>
      HttpResponse.json({ operationId: 'interrupted', status: 'Review', reviewId: 'evidence', changedFiles: [] }),
    ),
  );
  const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
  await user.click(screen.getByRole('button', { name: 'Review changes' }));
  await user.click(await screen.findByRole('button', { name: 'Check for interrupted saves' }));
  await user.click(await screen.findByRole('button', { name: 'Review save conflict' }));
  await screen.findByText(/document is missing or no longer selected/);
  expect(screen.queryByRole('button', { name: 'Open compose.yaml' })).not.toBeInTheDocument();
});

it('revokes only the chosen offline decision without a source read', async () => {
  const stack = { id: 's1', rowVersion: 2, capabilities: { canRevokeHostDecisions: true } } as StackView;
  const revoke = vi.fn();
  server.use(
    http.get('*/api/v1/stacks/s1/host-source/approvals', () =>
      HttpResponse.json({ automatic: 'membership', pendingCount: 0, deployment: 'deploy' }),
    ),
    http.delete('*/api/v1/stacks/s1/host-source/deployment-authorization', async ({ request }) => {
      revoke(await request.json());
      return new HttpResponse(null, { status: 204 });
    }),
  );
  const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
  await user.click(screen.getByRole('button', { name: 'Check approvals' }));
  await user.click(await screen.findByRole('button', { name: 'Revoke deployment approval' }));
  await waitFor(() => expect(revoke).toHaveBeenCalledWith({ decisionId: 'deploy' }));
  expect(revoke).toHaveBeenCalledTimes(1);
});

it('drops stale approval handles when the observed deployment approval changes', async () => {
  const state = {
    $type: 'Host',
    sourceState: HostSourceState.Unchanged,
    automaticMembership: false,
    pendingCount: 0,
  } as const;
  const stack = {
    id: 's1',
    capabilities: { canRevokeHostDecisions: true },
    stackUpdateState: { ...state, deploymentAuthorized: true },
  } as StackView;
  server.use(
    http.get('*/api/v1/stacks/s1/host-source/approvals', () =>
      HttpResponse.json({ automatic: null, pendingCount: 0, deployment: 'old' }),
    ),
  );
  const { user, rerender } = renderCitadel(<HostSourcePanel stack={stack} />);
  await user.click(screen.getByRole('button', { name: 'Check approvals' }));
  await screen.findByRole('button', { name: 'Revoke deployment approval' });
  rerender(
    <HostSourcePanel
      stack={{
        ...stack,
        stackUpdateState: { ...state, deploymentAuthorized: false },
      }}
    />,
  );
  expect(screen.queryByRole('button', { name: 'Revoke deployment approval' })).toBeNull();
});

it('uses the Stack confirmation and sends just the approved Stack ID for state changes', async () => {
  const stack = {
    id: 's1',
    name: 'photos',
    stackSource: 'Host',
    platformType: 'Docker',
    status: 'Created',
    capabilities: { canExecute: true, canDelete: false },
  } as StackView;
  const changes = vi.fn();
  server.use(
    http.post('*/api/v1/stacks/restart', async ({ request }) => {
      changes(await request.json());
      return new HttpResponse(null, { status: 204 });
    }),
  );
  const { user } = renderCitadel(
    <>
      <StackActions.restart resource={stack} />
      <StackActions.delete resource={stack} />
      <StackActions.deployToggle resource={stack} />
    </>,
  );
  expect(screen.queryByRole('button', { name: 'Delete' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Review deployment' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Restart' }));
  const dialog = within(await screen.findByRole('dialog'));
  expect(dialog.getByText(/approved container IDs/)).toBeVisible();
  expect(changes).not.toHaveBeenCalled();
  await user.type(dialog.getByRole('textbox'), 'photos');
  await user.click(dialog.getByRole('button', { name: 'Restart' }));
  await waitFor(() => expect(changes).toHaveBeenCalledExactlyOnceWith(['s1']));
});

it('requires a separate deployment acknowledgement and never caches the private review', async () => {
  const stack = {
    id: 's1',
    stackSource: 'Host',
    rowVersion: 2,
    capabilities: { canApply: true },
    stackUpdateState: { $type: 'Host', deploymentAuthorized: true, automaticMembership: false, pendingCount: 0 },
  } as StackView;
  const calls = vi.fn();
  let operationId = '';
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
      const body = (await request.json()) as { operationId: string };
      operationId = body.operationId;
      return HttpResponse.json({
        ...deploymentPreview,
        operationId,
        reviewId: 'handle',
        changes: ['web · private preview'],
        binds: [{ service: 'web', target: '/data', directory: true, readOnly: false, createHostPath: true }],
      });
    }),
    http.post('*/api/v1/stacks/apply', async ({ request }) => {
      calls(await request.json());
      return HttpResponse.json([{ hostDecision: 'Confirmed' }]);
    }),
  );
  const { user, queryClient } = renderCitadel(<StackActions.deployToggle resource={stack} />);
  await user.click(screen.getByRole('button', { name: 'Review deployment' }));
  const confirm = await screen.findByRole('button', { name: 'Confirm deployment' });
  expect(confirm).toBeDisabled();
  expect(screen.getByText(/coordinate CLI and CI changes first/i)).toBeInTheDocument();
  expect(screen.getByText('Keep bind sources and their parents stable')).toBeVisible();
  expect(calls).not.toHaveBeenCalled();
  await user.click(screen.getByRole('checkbox', { name: /I reviewed these effects/i }));
  await user.click(confirm);
  await screen.findByText('Confirmed');
  expect(calls).toHaveBeenCalledExactlyOnceWith({
    id: 's1',
    host: { reviewId: 'handle', operationId, acknowledge: true },
  });
  expect(
    JSON.stringify(
      queryClient
        .getMutationCache()
        .getAll()
        .map((m) => m.state),
    ),
  ).not.toContain('private preview');
});

it('rejects a deployment preview for a different operation', async () => {
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () =>
      HttpResponse.json({ ...deploymentPreview, operationId: 'other', changes: ['wrong preview'] }),
    ),
  );
  const { user } = renderCitadel(<DeploymentControl />);
  await user.click(screen.getByRole('button', { name: 'Review deployment' }));
  await screen.findByText(/Review permissions/);
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.queryByText('wrong preview')).toBeNull();
});

it('finishes a confirmed command after switching tabs and refreshes only the Stack', async () => {
  let release!: () => void;
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  let signal: AbortSignal | undefined;
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
      const { operationId } = (await request.json()) as { operationId: string };
      return HttpResponse.json({ ...deploymentPreview, operationId });
    }),
    http.post('*/api/v1/stacks/apply', async ({ request }) => {
      signal = request.signal;
      await pending;
      return HttpResponse.json([{ hostDecision: 'Confirmed' }]);
    }),
  );
  const { user, rerender, queryClient } = renderCitadel(<DeploymentControl />);
  const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
  await user.click(screen.getByRole('button', { name: 'Review deployment' }));
  await user.click(await screen.findByRole('checkbox', { name: /I reviewed/ }));
  await user.click(screen.getByRole('button', { name: 'Confirm deployment' }));
  try {
    await waitFor(() => expect(signal).toBeDefined());
    rerender(<div />);
    expect(signal?.aborted).toBe(false);
  } finally {
    release();
  }
  await waitFor(() =>
    expect(invalidate).toHaveBeenCalledExactlyOnceWith({ queryKey: ['getStack', { stackId: 's1' }] }),
  );
});

it.each(['deployment', 'rollback'])('checks an ambiguous %s without sending the command twice', async (action) => {
  const releaseId = action === 'rollback' ? 'r1' : undefined;
  const previews = vi.fn();
  const writes = vi.fn();
  const statuses = vi.fn();
  let operationId = '';
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
      const body = (await request.json()) as { $type: string; operationId: string };
      if (body.$type === 'Deployment') {
        previews(body);
        operationId = body.operationId;
        return HttpResponse.json({ ...deploymentPreview, operationId });
      }
      statuses(body);
      if (statuses.mock.calls.length === 1) return new HttpResponse(null, { status: 404 });
      return HttpResponse.json({ ...deploymentPreview, operationId, reviewId: null, outcome: 'Confirmed' });
    }),
    http.post('*/api/v1/stacks/' + (releaseId ? 'rollback' : 'apply'), async ({ request }) => {
      writes(await request.json());
      return new HttpResponse(null, { status: 502 });
    }),
  );
  const { user, rerender } = renderCitadel(<DeploymentControl releaseId={releaseId} />);
  const click = async (name: string) => user.click(await screen.findByRole('button', { name }));
  await click('Review ' + action);
  await user.click(await screen.findByRole('checkbox', { name: /I reviewed these effects/i }));
  rerender(<DeploymentControl releaseId={releaseId} disabled />);
  expect(screen.getByRole('button', { name: 'Confirm ' + action })).toBeDisabled();
  rerender(<DeploymentControl releaseId={releaseId} />);
  await click('Confirm ' + action);
  await screen.findByRole('button', { name: 'Check operation' });
  rerender(<DeploymentControl releaseId={releaseId} disabled />);
  await click('Check operation');
  await waitFor(() => expect(statuses).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Check operation' })).toBeEnabled());
  await click('Check operation');
  await screen.findByText('Confirmed');
  const operation = { operationId, ...(releaseId && { rollbackReleaseId: releaseId }) };
  expect(previews).toHaveBeenCalledExactlyOnceWith({ $type: 'Deployment', ...operation });
  expect(writes).toHaveBeenCalledExactlyOnceWith({
    ...(releaseId ? { stackId: 's1', releaseId } : { id: 's1' }),
    host: { operationId, reviewId: 'approved', acknowledge: true },
  });
  const status = { $type: 'Status', ...operation, reviewId: 'approved' };
  expect(statuses.mock.calls).toEqual([[status], [status]]);
});

it('clears private editor content when a later source review denies access', async () => {
  const stack = { id: 's1', capabilities: { canReviewHostSource: true, canReadHostFiles: true } } as StackView;
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
      const body = (await request.json()) as { $type: string };
      if (body.$type !== 'Documents') return new HttpResponse(null, { status: 403 });
      return HttpResponse.json({ ...documentsPreview, documents: [{ fileId: 'doc', path: 'compose.yaml' }] });
    }),
    http.post('*/api/v1/stacks/s1/host-source/file', () =>
      HttpResponse.json({ contents: 'private-workload', writable: true, guard: 'guard', rowVersion: 1 }),
    ),
  );
  const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
  await user.click(screen.getByRole('button', { name: 'Open selected Compose documents' }));
  await user.click(await screen.findByRole('button', { name: 'Open compose.yaml' }));
  expect(await screen.findByLabelText('Compose draft')).toHaveValue('private-workload');
  await user.click(screen.getByRole('button', { name: 'Review changes' }));
  await waitFor(() => expect(screen.queryByLabelText('Compose draft')).not.toBeInTheDocument());
  expect(screen.queryByText('Open compose.yaml')).not.toBeInTheDocument();
});

it('keeps unconfirmed attempts out of release-based membership review', async () => {
  const stack = {
    id: 's1',
    rowVersion: 2,
    capabilities: { canViewReleases: true, canReviewHostSource: true, canReviewHostMembers: true },
  } as StackView;
  const reads = vi.fn();
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
      reads(await request.json());
      const base = { requestedBy: 'admin', action: 'Apply', claimedAt: 12345, command: 'Succeeded', blocked: false };
      return HttpResponse.json({
        $type: 'History',
        attempts: [
          {
            ...base,
            id: 'a2',
            verification: 'Conflict',
            decision: 'Unconfirmed',
            current: false,
            observedIds: ['observed-container'],
          },
          { ...base, id: 'a1', verification: 'Verified', decision: 'Confirmed', current: true, releaseId: 'r1' },
        ],
      });
    }),
  );
  const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
  await user.click(screen.getByRole('button', { name: 'Check deployment history' }));
  await screen.findByText(/Apply · Unconfirmed/);
  expect(reads).toHaveBeenCalledExactlyOnceWith({ $type: 'History' });
  const summary = screen.getByText('Observed containers (1)');
  expect(screen.queryByText('observed-container')).toBeNull();
  await user.click(summary);
  expect(await screen.findByText('observed-container')).toBeVisible();
  await user.click(summary);
  await waitFor(() => expect(screen.queryByText('observed-container')).toBeNull());
  expect(screen.getAllByRole('button', { name: 'Review current IDs against this release' })).toHaveLength(1);
  expect(screen.queryByRole('button', { name: 'Review deployment approval' })).not.toBeInTheDocument();
});

it('keeps rollback effects outside the release table and requires fresh consent after closing', async () => {
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
      const { operationId } = (await request.json()) as { operationId: string };
      return HttpResponse.json({
        ...deploymentPreview,
        operationId,
        changes: ['web · ' + 'a'.repeat(64), 'directory creation disabled'],
        binds: [{ service: 'web', target: '/data', directory: true, readOnly: false, createHostPath: false }],
      });
    }),
  );
  const { user } = renderCitadel(<DeploymentControl releaseId="r1" />);
  await user.click(screen.getByRole('button', { name: 'Review rollback' }));
  await screen.findByRole('dialog', { name: 'Restore the selected release' });
  expect(screen.getByText(/Creation disabled/)).toBeVisible();
  expect(screen.queryByText('Keep bind sources and their parents stable')).toBeNull();
  expect(screen.getByRole('button', { name: 'Confirm rollback' })).toBeDisabled();
  await user.click(screen.getByRole('checkbox'));
  await user.click(screen.getByRole('button', { name: 'Cancel' }));
  await user.click(screen.getByRole('button', { name: 'Review rollback' }));
  expect(await screen.findByRole('button', { name: 'Confirm rollback' })).toBeDisabled();
});

it('confirms the same Automatic limits without caching an alternate literal or changing deployment consent', async () => {
  const stack = {
    id: 's1',
    rowVersion: 2,
    capabilities: { canReviewHostSource: true, canReviewHostMembers: true, canRevokeHostDecisions: true },
  } as StackView;
  const calls: unknown[] = [];
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () =>
      HttpResponse.json({
        $type: 'Comparison',
        selection: project,
        changedFiles: [],
        bindChanges: [],
        binds: [],
        automaticMembership: false,
        deploymentAuthorized: false,
      }),
    ),
    http.put('*/api/v1/stacks/s1/host-source/ownership', async ({ request }) => {
      calls.push(await request.json());
      return HttpResponse.json({
        reviewId: 'limit-review',
        members: [],
        binds: [],
        services: ['web'],
        effects: ['Verified named storage'],
      });
    }),
  );
  const { user, queryClient } = renderCitadel(<HostSourcePanel stack={stack} />);
  await user.click(screen.getByRole('button', { name: 'Review changes' }));
  await user.click(await screen.findByText('Optional Automatic membership limits'));
  await user.type(screen.getByLabelText('Maximum replicas per service'), '2');
  await user.click(screen.getByRole('checkbox', { name: /Allow a new private default network/ }));
  await user.type(screen.getByLabelText('Service'), 'web');
  expect(screen.getByRole('button', { name: 'Review Automatic membership' })).toBeDisabled();
  await user.type(screen.getByLabelText('Variable'), 'REV');
  await user.type(screen.getByLabelText('Additional value'), 'canary');
  await user.click(screen.getByRole('button', { name: 'Review Automatic membership' }));
  await screen.findByText('Verified named storage');
  await user.click(screen.getByRole('button', { name: 'Confirm Automatic' }));
  await waitFor(() => expect(calls).toHaveLength(2));
  expect(calls[0]).toEqual({
    action: 'Automatic',
    acknowledge: false,
    maxReplicasPerService: 2,
    allowDefaultNetworkReplacement: true,
    allowedLiteral: { service: 'web', name: 'REV', value: 'canary' },
  });
  expect(calls[1]).toEqual({ ...(calls[0] as object), acknowledge: true, reviewId: 'limit-review' });
  expect(queryClient.getMutationCache().getAll()).toHaveLength(0);
  expect(
    JSON.stringify(
      queryClient
        .getQueryCache()
        .getAll()
        .map((q) => q.state.data),
    ),
  ).not.toContain('canary');
});

it('defaults to Strict on import and binds Automatic consent to one root and project', async () => {
  const review: { current: LinkReview | null } = { current: null };
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-projects', () =>
      HttpResponse.json({ incomplete: false, candidates: [{ directory: 'photos', files: ['compose.yaml'] }] }),
    ),
  );
  const { user } = renderCitadel(
    <HostSelectionField
      platformId="local"
      roots={['apps']}
      imageRoots={['apps']}
      importProject="family_photos"
      onReview={(value) => {
        review.current = value;
      }}
    />,
  );
  await user.click(screen.getByRole('button', { name: 'Find projects' }));
  const project = await screen.findByRole('button', { name: /photos/ });
  await user.click(project);
  const automatic = screen.getByRole('checkbox', { name: /Enable Automatic membership on import/ });
  expect(automatic).not.toBeChecked();
  const select = screen.getByRole('button', { name: 'Use selection' });
  await user.click(select);
  expect(review.current?.automaticHostMembership).toBe(false);
  await user.click(automatic);
  expect(review.current).toBeNull();
  await user.click(select);
  expect(review.current?.automaticHostMembership).toBe(true);
  await user.type(screen.getByLabelText('Project directory'), '-archive');
  expect(review.current).toBeNull();
  expect(automatic).not.toBeChecked();
  expect(screen.getByLabelText(/Compose files in order/)).toHaveValue('');
  expect(select).toBeDisabled();
  await user.click(project);
  await user.click(automatic);
  await user.click(project);
  expect(review.current).toBeNull();
  expect(automatic).not.toBeChecked();
});

it('reloads a private path on import without duplicating overrides or reusing the old approval', async () => {
  const review = vi.fn();
  const path = '/opt/photos/compose.yaml';
  const selection = {
    ...project,
    rootId: 'old',
    envMode: HostEnvironment.Explicit,
    envFilePaths: ['site.env'],
    composePaths: ['compose.yaml', 'override.yml'],
    profiles: ['archive'],
  };
  const calls: unknown[] = [];
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-file', async ({ request }) => {
      calls.push(await request.json());
      return HttpResponse.json({
        selection: { ...selection, rootId: 'fresh' },
        services: ['web'],
        files: [{ role: 'configs', path: 'app.conf', present: true, optional: false, readOnly: true }],
        needsName: false,
        canRender: true,
      });
    }),
  );
  const { user } = renderCitadel(
    <HostSelectionField
      platformId="local"
      roots={[]}
      canLoadFile
      initialSelection={selection}
      initialPath={path}
      importProject="photos"
      onReview={review}
    />,
  );
  expect(screen.getByLabelText('Compose file on host')).toHaveValue(path);
  const allow = { name: 'Allow mounts and use selection' };
  expect(screen.queryByRole('button', allow)).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
  await user.click(await screen.findByRole('button', allow));
  expect(calls).toEqual([
    {
      path,
      includeCompose: true,
      projectName: 'photos',
      additionalComposePaths: ['override.yml'],
      envMode: 'Explicit',
      envFilePaths: ['site.env'],
      profiles: ['archive'],
    },
  ]);
  expect(review).toHaveBeenLastCalledWith(
    expect.objectContaining({
      fromFile: true,
      automaticHostMembership: false,
      spec: expect.objectContaining({ rootId: 'fresh' }),
    }),
  );
  expect(JSON.stringify(localStorage)).not.toContain(path);
  const automatic = { name: /Enable Automatic membership on import/ };
  await user.click(screen.getByRole('checkbox', automatic));
  await user.click(screen.getByRole('button', allow));
  expect(review).toHaveBeenLastCalledWith(expect.objectContaining({ automaticHostMembership: true }));
  await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
  expect(await screen.findByRole('checkbox', automatic)).not.toBeChecked();
  expect(review).toHaveBeenLastCalledWith(null);
});

it('previews the reviewed shared documents in order and drops them on a new selection', async () => {
  const review = vi.fn();
  const files = ['compose.yaml', 'override.yaml'].map((path) => ({
    path,
    role: 'compose',
    present: true,
    content: 'services: {} # ' + path,
    readOnly: true,
  }));
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-projects', async ({ request }) => {
      const body = (await request.json()) as { includeCompose: boolean };
      const env = { path: '.env', role: 'project', present: false, optional: true, readOnly: true };
      return HttpResponse.json({
        linkReviewId: 'approved',
        files: body.includeCompose ? [...files, env] : [],
        binds: [],
      });
    }),
  );
  const { user } = renderCitadel(
    <HostSelectionField
      platformId="local"
      roots={['apps']}
      canLoadFile
      initialSelection={{ ...project, envMode: HostEnvironment.Default, composePaths: files.map((f) => f.path) }}
      onReview={review}
    />,
  );
  await user.click(screen.getByRole('button', { name: 'Review selection' }));
  expect(await screen.findByLabelText('Compose draft')).toHaveValue(files[0].content);
  expect(screen.getByText('.env').parentElement).toHaveTextContent('Optional · absent');
  await user.click(screen.getByRole('button', { name: 'override.yaml' }));
  expect(screen.getByLabelText('Compose draft')).toHaveValue(files[1].content);
  expect(JSON.stringify(review.mock.calls)).not.toContain('services:');
  await user.type(screen.getByLabelText('Profiles'), 'debug');
  expect(screen.queryByLabelText('Compose draft')).toBeNull();
});

it.each([200, 403])('clears private text if the reviewed YAML differs or access is lost (%s)', async (status) => {
  const review = vi.fn();
  const file = {
    path: 'compose.yaml',
    role: 'compose',
    present: true,
    readOnly: true,
    content: 'services: {} # original',
  };
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-file', () =>
      HttpResponse.json({ selection: project, services: [], files: [file], needsName: false, canRender: true }),
    ),
    http.post('*/api/v1/platforms/local/host-stack-projects', () =>
      HttpResponse.json(
        { linkReviewId: 'stale', files: [{ ...file, content: 'services: {} # different' }] },
        { status },
      ),
    ),
  );
  const { user } = renderCitadel(<HostSelectionField platformId="local" roots={[]} canLoadFile onReview={review} />);
  await user.type(screen.getByLabelText('Compose file on host'), '/opt/photos/compose.yaml{Enter}');
  expect(await screen.findByLabelText('Compose draft')).toHaveValue(file.content);
  await user.click(screen.getByRole('button', { name: 'Review selection' }));
  await waitFor(() => expect(screen.queryByLabelText('Compose draft')).toBeNull());
  expect(screen.queryByText('Ready to link')).toBeNull();
  expect(review).toHaveBeenLastCalledWith(null);
});

it('shows one required .env when a service also uses the optional project environment', async () => {
  let present = false;
  const read = vi.fn();
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-file', () => {
      const env = { path: '.env', present, readOnly: true };
      const files = [
        { path: 'compose.yaml', role: 'compose', present: true, content: 'services: {web: {env_file: .env}}' },
        { ...env, role: 'project', optional: true },
        { ...env, role: 'env_file', optional: false },
      ];
      return HttpResponse.json({ selection: project, services: ['web'], files, needsName: false, canRender: false });
    }),
    http.post('*/api/v1/platforms/local/host-stack-input', async ({ request }) => {
      read(await request.json());
      return HttpResponse.json({ contents: 'MODE=demo' });
    }),
  );
  const { user } = renderCitadel(<HostSelectionField platformId="local" roots={[]} canLoadFile onReview={vi.fn()} />);
  await user.type(screen.getByLabelText('Compose file on host'), '/opt/photos/compose.yaml{Enter}');
  await screen.findByText('Missing');
  expect(screen.getByText('.env').parentElement).toHaveTextContent('Missing');
  expect(screen.queryByText('Optional · absent')).toBeNull();
  present = true;
  await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
  await user.click(await screen.findByRole('button', { name: '.env' }));
  expect(screen.getByText('Project environment · Service environment')).toBeVisible();
  expect(await screen.findByDisplayValue('MODE=demo')).toHaveAttribute('readonly');
  expect(read).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ path: '.env', role: 'env_file' }));
});

it('requires a fresh preview when an optional project environment appears during review', async () => {
  const review = vi.fn();
  const yaml = { path: 'compose.yaml', role: 'compose', present: true, content: 'services: {}' };
  const env = { path: '.env', role: 'project', present: false, optional: true };
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-file', () =>
      HttpResponse.json({ selection: project, services: [], files: [yaml, env], needsName: false, canRender: false }),
    ),
    http.post('*/api/v1/platforms/local/host-stack-projects', () =>
      HttpResponse.json({ linkReviewId: 'stale', files: [yaml, { ...env, present: true }] }),
    ),
  );
  const { user } = renderCitadel(
    <HostSelectionField platformId="local" roots={['apps']} canLoadFile onReview={review} />,
  );
  await user.type(screen.getByLabelText('Compose file on host'), '/opt/photos/compose.yaml{Enter}');
  expect(await screen.findByText('Optional · absent')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Review selection' }));
  expect(await screen.findByRole('alert')).toHaveTextContent(/load.*again/i);
  expect(screen.queryByText('Ready to link')).toBeNull();
  expect(review).toHaveBeenLastCalledWith(null);
});

it.each(['path', 'credential'])(
  'clears the preview and approval when the %s changes without a keystroke',
  async (changed) => {
    const review = vi.fn();
    const files = [{ path: 'compose.yaml', role: 'compose', present: true, content: 'services: {}' }];
    server.use(
      http.post('*/api/v1/platforms/local/host-stack-file', () =>
        HttpResponse.json({ selection: project, services: [], files, needsName: false, canRender: false }),
      ),
      http.post('*/api/v1/platforms/local/host-stack-projects', () =>
        HttpResponse.json({ linkReviewId: 'old', files }),
      ),
    );
    function Selection({ hostPath, accessToken }: { hostPath: string; accessToken: string }) {
      const session = useAuthContext();
      return (
        <AuthContext.Provider value={{ ...session, accessToken }}>
          <HostSelectionField platformId="local" roots={[]} canLoadFile hostPath={hostPath} onReview={review} />
        </AuthContext.Provider>
      );
    }
    const path = '/opt/photos/compose.yaml';
    const { user, rerender } = renderCitadel(<Selection hostPath={path} accessToken="first" />);
    await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
    await user.click(await screen.findByRole('button', { name: 'Review selection' }));
    await screen.findByText('Ready to link');
    const nextPath = changed === 'path' ? '/opt/music/compose.yaml' : path;
    rerender(<Selection hostPath={nextPath} accessToken={changed === 'credential' ? 'second' : 'first'} />);
    expect(screen.getByLabelText('Compose file on host')).toHaveValue(nextPath);
    expect(screen.queryByLabelText('Compose draft')).toBeNull();
    expect(screen.queryByText('Ready to link')).toBeNull();
    expect(review).toHaveBeenLastCalledWith(null);
  },
);

it('keeps the active document usable if another tab cannot open', async () => {
  const stack = { id: 's1', capabilities: { canReadHostFiles: true } } as StackView;
  const documents = ['first', 'second'].map((fileId) => ({ fileId, path: fileId + '.yaml' }));
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () => HttpResponse.json({ ...documentsPreview, documents })),
    http.post('*/api/v1/stacks/s1/host-source/file', async ({ request }) => {
      const { fileId } = (await request.json()) as { fileId: string };
      return fileId === 'first'
        ? HttpResponse.json({ contents: fileId, guard: fileId, writable: true, rowVersion: 1 })
        : new HttpResponse(null, { status: 409 });
    }),
  );
  const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
  const click = async (name: string) => user.click(await screen.findByRole('button', { name }));
  await click('Open selected Compose documents');
  await click('Open first.yaml');
  await screen.findByLabelText('Compose draft');
  await click('Open second.yaml');
  await waitFor(() => expect(screen.getByRole('button', { name: 'Compare with disk' })).toBeEnabled());
  expect(screen.queryByText(/Your draft is still here/)).toBeNull();
  expect(screen.getByRole('button', { name: 'Open second.yaml' })).toBeEnabled();
  await user.type(screen.getByLabelText('Compose draft'), ' edit');
  expect(screen.getByLabelText('Compose draft')).toHaveValue('first edit');
  expect(screen.getByRole('button', { name: 'Review save' })).toBeEnabled();
});

it('switches linked documents without comparing different files or overwriting an unsaved draft', async () => {
  const stack = { id: 's1', capabilities: { canReadHostFiles: true } } as StackView;
  const documents = ['first', 'second'].map((fileId) => ({ fileId, path: fileId + '.yaml' }));
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () => HttpResponse.json({ ...documentsPreview, documents })),
    http.post('*/api/v1/stacks/s1/host-source/file', async ({ request }) => {
      const { fileId } = (await request.json()) as { fileId: string };
      return HttpResponse.json({ contents: fileId, guard: fileId, writable: true, rowVersion: 1 });
    }),
  );
  const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
  const click = async (name: string) => user.click(await screen.findByRole('button', { name }));
  await click('Open selected Compose documents');
  await click('Open first.yaml');
  expect(await screen.findByLabelText('Compose draft')).toHaveValue('first');
  await click('Open second.yaml');
  await waitFor(() => expect(screen.getByLabelText('Compose draft')).toHaveValue('second'));
  await user.type(screen.getByLabelText('Compose draft'), ' edit');
  expect(screen.getByRole('button', { name: 'Open first.yaml' })).toBeDisabled();
  expect(screen.getByLabelText('Compose draft')).toHaveValue('second edit');
  await click('Close and clear');
  expect(screen.queryByLabelText('Compose draft')).toBeNull();
  expect(screen.getByRole('button', { name: 'Open first.yaml' })).toBeEnabled();
});

it('opens only the selected environment or config, keeps labels hidden and never opens secret mounts', async () => {
  const calls: unknown[] = [];
  const onReview = vi.fn();
  const files = [
    { path: 'compose.yaml', role: 'compose', present: true, content: 'services: {}' },
    { path: '.env', role: 'project', present: true, content: 'never-render-from-bulk' },
    { path: 'app.json', role: 'configs', present: true, readOnly: true },
    { path: 'site.labels', role: 'label_file', present: true },
    { path: 'settings/production', role: 'project', present: true, readOnly: true },
    { path: 'fixture.key', role: 'configs', present: true, readOnly: true },
    { path: 'fixture.key', role: 'secrets', present: true, readOnly: true },
    { path: 'data', role: 'bind', present: true },
  ];
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-file', () =>
      HttpResponse.json({ selection: project, files, services: [], canRender: true, needsName: false }),
    ),
    http.post('*/api/v1/platforms/local/host-stack-input', async ({ request }) => {
      const body = (await request.json()) as { path: string };
      calls.push(body);
      return HttpResponse.json({ contents: body.path === '.env' ? 'PRIVATE=env-canary' : '{"value":"config-canary"}' });
    }),
  );
  const { user, queryClient } = renderCitadel(
    <HostSelectionField
      platformId="local"
      roots={[]}
      canLoadFile
      hostPath="/opt/photos/compose.yaml"
      onReview={onReview}
    />,
  );
  const click = async (name: string) => user.click(await screen.findByRole('button', { name }));
  await click('Load Compose file');
  await screen.findByRole('button', { name: '.env' });
  expect(calls).toHaveLength(0);
  await click('.env');
  const env = await screen.findByDisplayValue('PRIVATE=env-canary');
  expect(env).toHaveAttribute('readonly');
  expect(env).toHaveAttribute('data-language', 'key_value');
  await click('Hide');
  expect(screen.queryByLabelText('Compose draft')).toBeNull();
  expect(screen.getByRole('button', { name: 'Reveal' })).toBeVisible();
  await click('app.json');
  const config = await screen.findByDisplayValue('{"value":"config-canary"}');
  expect(config).toHaveAttribute('readonly');
  expect(config).toHaveAttribute('data-language', 'json');
  await click('site.labels');
  expect(screen.queryByLabelText('Compose draft')).toBeNull();
  expect(screen.getByRole('button', { name: 'Reveal' })).toBeVisible();
  await click('settings/production');
  expect(screen.getByText(/opened after linking/)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Reveal' })).toBeNull();
  await click('fixture.key');
  expect(screen.queryByLabelText('Compose draft')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Reveal' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'data' })).toBeNull();
  await click('.env');
  expect(await screen.findByDisplayValue('PRIVATE=env-canary')).toHaveAttribute('readonly');
  expect(calls).toEqual([
    { selection: { ...project, $type: 'Host' }, path: '.env', role: 'project' },
    { selection: { ...project, $type: 'Host' }, path: 'app.json', role: 'configs' },
    { selection: { ...project, $type: 'Host' }, path: '.env', role: 'project' },
  ]);
  expect(
    JSON.stringify([
      onReview.mock.calls,
      localStorage,
      sessionStorage,
      queryClient
        .getQueryCache()
        .getAll()
        .map((q) => q.state),
      queryClient
        .getMutationCache()
        .getAll()
        .map((m) => m.state),
    ]),
  ).not.toContain('canary');
});

it('links dependency reads to the existing stack, protects dirty drafts and discards access on denial', async () => {
  const stack = { id: 's1', platformId: 'local', capabilities: { canReadHostFiles: true } } as StackView;
  const calls: unknown[] = [];
  const reads = vi.fn();
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
      reads(await request.json());
      return HttpResponse.json({
        ...documentsPreview,
        documents: [{ fileId: 'file', path: 'compose.yaml' }],
        inputs: [{ path: 'app.env', role: 'env_file', present: true }],
      });
    }),
    http.post('*/api/v1/stacks/s1/host-source/file', () =>
      HttpResponse.json({ contents: 'original', writable: true, guard: 'guard', rowVersion: 1 }),
    ),
    http.post('*/api/v1/platforms/local/host-stack-input', async ({ request }) => {
      calls.push(await request.json());
      return calls.length === 1
        ? HttpResponse.json({ contents: 'DB=private' })
        : new HttpResponse(null, { status: 403 });
    }),
  );
  const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
  const click = async (name: string) => user.click(await screen.findByRole('button', { name }));
  await click('Open selected Compose documents');
  await click('Open compose.yaml');
  expect(reads).toHaveBeenCalledExactlyOnceWith({ $type: 'Documents' });
  await user.type(await screen.findByDisplayValue('original'), ' change');
  expect(screen.getByRole('button', { name: 'app.env' })).toBeDisabled();
  await click('Close and clear');
  expect(calls).toHaveLength(0);
  await click('app.env');
  expect(await screen.findByDisplayValue('DB=private')).toHaveAttribute('readonly');
  expect(calls).toEqual([{ stackId: 's1', path: 'app.env', role: 'env_file' }]);
  expect(screen.queryByRole('button', { name: 'Review save' })).toBeNull();
  await click('Close and clear');
  expect(screen.queryByLabelText('Compose draft')).toBeNull();
  await click('app.env');
  await waitFor(() => expect(screen.queryByRole('button', { name: 'app.env' })).toBeNull());
  expect(calls).toHaveLength(2);
});

it('cancels a pending private read on Hide and ignores late replies', async () => {
  let pending: AbortSignal | undefined;
  let release!: () => void;
  const wait = new Promise<void>((done) => {
    release = done;
  });
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-file', () =>
      HttpResponse.json({
        selection: project,
        services: [],
        canRender: true,
        needsName: false,
        files: [
          { path: 'compose.yaml', role: 'compose', present: true, content: 'services: {}' },
          { path: 'app.env', role: 'env_file', present: true },
        ],
      }),
    ),
    http.post('*/api/v1/platforms/local/host-stack-input', async ({ request }) => {
      pending = request.signal;
      await wait;
      return HttpResponse.json({ contents: 'LATE=private' });
    }),
  );
  const { user } = renderCitadel(
    <HostSelectionField
      platformId="local"
      roots={[]}
      canLoadFile
      hostPath="/opt/photos/compose.yaml"
      onReview={vi.fn()}
    />,
  );
  const click = async (name: string) => user.click(await screen.findByRole('button', { name }));
  await click('Load Compose file');
  await click('app.env');
  await waitFor(() => expect(pending).toBeDefined());
  await click('Hide');
  release();
  await waitFor(() => expect(pending?.aborted).toBe(true));
  expect(screen.queryByLabelText('Compose draft')).toBeNull();
  expect(screen.getByRole('button', { name: 'Reveal' })).toBeVisible();
});

it('keeps the approved selection and other tabs usable when a config cannot be previewed as text', async () => {
  const review = vi.fn();
  const files = [
    { path: 'compose.yaml', role: 'compose', present: true, content: 'services: {}' },
    { path: 'binary.dat', role: 'configs', present: true, readOnly: true },
  ];
  server.use(
    http.post('*/api/v1/platforms/local/host-stack-file', () =>
      HttpResponse.json({
        selection: project,
        services: [],
        canRender: true,
        needsName: false,
        files,
      }),
    ),
    http.post('*/api/v1/platforms/local/host-stack-projects', () =>
      HttpResponse.json({ linkReviewId: 'review', files }),
    ),
    http.post('*/api/v1/platforms/local/host-stack-input', () =>
      HttpResponse.json({ detail: 'Preview requires UTF-8 text.' }, { status: 400 }),
    ),
  );
  const { user } = renderCitadel(
    <HostSelectionField
      platformId="local"
      roots={[]}
      canLoadFile
      hostPath="/opt/photos/compose.yaml"
      onReview={review}
    />,
  );
  const click = async (name: string) => user.click(await screen.findByRole('button', { name }));
  await click('Load Compose file');
  await click('Allow mounts and review');
  await screen.findByText('Ready to link');
  await click('binary.dat');
  expect(await screen.findByText('Preview requires UTF-8 text.')).toBeVisible();
  expect(screen.getByText('Ready to link')).toBeVisible();
  await click('compose.yaml');
  expect(screen.getByLabelText('Compose draft')).toHaveValue('services: {}');
  expect(review).toHaveBeenLastCalledWith(expect.objectContaining({ hostReviewId: 'review' }));
});

it.each(['compose.yaml', 'app.json'])(
  'clears private tabs on denial opening %s even during a document refresh',
  async (path) => {
    const stack = { id: 's1', platformId: 'local', capabilities: { canReadHostFiles: true } } as StackView;
    let refresh: AbortSignal | undefined;
    let release!: () => void;
    const wait = new Promise<void>((done) => {
      release = done;
    });
    let calls = 0;
    server.use(
      http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
        if (++calls > 1) {
          refresh = request.signal;
          await wait;
        }
        return HttpResponse.json({
          ...documentsPreview,
          documents: [{ fileId: 'file', path: 'compose.yaml' }],
          inputs: [{ path: 'app.json', role: 'configs', present: true }],
        });
      }),
      http.post('*/api/v1/stacks/s1/host-source/file', () => new HttpResponse(null, { status: 403 })),
      http.post('*/api/v1/platforms/local/host-stack-input', () => new HttpResponse(null, { status: 403 })),
    );
    const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
    const click = async (name: string) => user.click(await screen.findByRole('button', { name }));
    await click('Open selected Compose documents');
    await click('Check for interrupted saves');
    await waitFor(() => expect(refresh).toBeDefined());
    await click(path === 'compose.yaml' ? 'Open compose.yaml' : path);
    try {
      await waitFor(() => expect(refresh?.aborted).toBe(true));
    } finally {
      release();
    }
    expect(await screen.findByRole('button', { name: 'Open selected Compose documents' })).toBeEnabled();
    expect(screen.queryByRole('group', { name: 'Project files' })).toBeNull();
  },
);
