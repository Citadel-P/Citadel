import { screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { HostEnvironment, type StackView } from '@/api/generated/api.types';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { HostSourcePanel } from './host-source';
import { StackActions } from './actions';
import { HostSelectionField, type LinkReview } from './host-selection';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: ({
    value,
    readOnly,
    onValueChange,
  }: {
    value: string;
    readOnly: boolean;
    onValueChange: (text: string) => void;
  }) => (
    <textarea
      aria-label="Compose draft"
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

it('requires complete inputs and explicit mount approval on the loaded path and invalidates on edits', async () => {
  const review = vi.fn();
  const calls: unknown[] = [];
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
          { role: 'compose', path: 'compose.yaml', present: true, optional: false, readOnly: true },
          { role: 'env_file', path: 'db.env', present, optional: false, readOnly: true },
          { role: 'project', path: '.env', present: false, optional: true, readOnly: true },
          { role: 'label_file', path: 'site.labels', present: true, optional: true, readOnly: true },
          { role: 'configs', path: 'app.conf', present: true, optional: false, readOnly: true },
          { role: 'secrets', path: 'fixture.key', present: true, optional: false, readOnly: true },
          { role: 'bind', path: 'data', present: true, optional: false, readOnly: false },
        ],
      });
    }),
    http.post('*/api/v1/platforms/local/host-stack-projects', () =>
      HttpResponse.json({ linkReviewId: 'ok', incomplete: false, candidates: [], binds: [] }),
    ),
  );
  const { user } = renderCitadel(
    <HostSelectionField platformId="local" roots={['apps']} canLoadFile onReview={review} />,
  );
  const input = screen.getByLabelText('Compose file on host');
  const path = '/opt/photos/compose.yaml';
  await user.type(input, path + '{Enter}');
  expect(await screen.findByText('Missing')).toBeVisible();
  expect(screen.getByText('Protected')).toBeVisible();
  expect(screen.getByText('Service labels · Optional')).toBeVisible();
  expect(screen.getByText('Optional · absent')).toBeVisible();
  expect(screen.getByText('2 services')).toBeVisible();
  expect(screen.getByText('app.conf')).toBeVisible();
  const submit = () => screen.getByRole('button', { name: 'Review selection' });
  expect(screen.queryByRole('button', { name: 'Review selection' })).toBeNull();
  present = true;
  await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
  const approval = await screen.findByRole('checkbox', { name: /Allow the listed mounts/ });
  expect(submit()).toBeDisabled();
  await user.click(approval);
  await user.click(submit());
  await screen.findByText('Ready to link');
  expect(review).toHaveBeenCalledWith(expect.objectContaining({ hostReviewId: 'ok', fromFile: true }));
  expect(calls[0]).toMatchObject({ path, additionalComposePaths: [], profiles: [], envMode: 'Default' });
  expect(screen.getByRole('heading', { name: 'Advanced' })).toBeVisible();
  await user.type(screen.getByLabelText('Profiles'), 'debug');
  expect(review).toHaveBeenLastCalledWith(null);
  expect(screen.queryByText('db.env')).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
  expect(await screen.findByRole('checkbox', { name: /Allow the listed mounts/ })).not.toBeChecked();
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
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () =>
      HttpResponse.json({
        selection: { ...project, workingDirectory: '.' },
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
      }),
    ),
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

it('reviews the exact replacement selection without allowing a project switch', async () => {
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
      if (((await request.json()) as { documents?: boolean }).documents) {
        reading = request.signal;
        await delayed;
        return HttpResponse.json({ documents: [{ fileId: 'original', path: 'compose.yaml' }] });
      }
      return HttpResponse.json({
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
});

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
      HttpResponse.json({ documents: [{ fileId, path: fileId + '.yaml' }] }),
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
  const stack = { id: 's1', capabilities: { canReadHostFiles: true } } as StackView;
  const reviews: (string | undefined)[] = [];
  let operationId = '';
  let writes = 0;
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () =>
      HttpResponse.json({ documents: [{ fileId: 'file', path: 'compose.yaml' }] }),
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
      HttpResponse.json({ documents: [{ fileId: 'file', path: 'compose.yaml' }] }),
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

it('rechecks the Stack after a missing save receipt without resubmitting the write', async () => {
  const stack = { id: 's1', capabilities: { canReadHostFiles: true } } as StackView;
  let checks = 0;
  const writes = vi.fn();
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () =>
      HttpResponse.json({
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
      const { documents } = (await request.json()) as { documents?: boolean };
      return HttpResponse.json(
        documents
          ? { documents: [{ fileId: 'doc', path: 'compose.yaml' }], pendingSave: 'interrupted' }
          : { selection: project, requiresReview: true, changedFiles: [], bindChanges: [] },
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
    http.get('*/api/v1/stacks/s1/host-source/ownership', () =>
      HttpResponse.json({ automatic: 'membership', pendingCount: 0 }),
    ),
    http.get('*/api/v1/stacks/s1/host-source/deployment-authorization', () =>
      HttpResponse.json({ deployment: 'deploy' }),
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
      return HttpResponse.json({ operationId, reviewId: 'handle', changes: ['web · private preview'], outcome: null });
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

it.each(['deployment', 'rollback'])('checks an ambiguous %s without sending the command twice', async (action) => {
  const { HostDeployment } = await import('./host-source');
  const releaseId = action === 'rollback' ? 'r1' : undefined;
  const writes = vi.fn();
  const statuses = vi.fn();
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
      const body = (await request.json()) as { statusReviewId?: string };
      if (!body.statusReviewId)
        return HttpResponse.json({ operationId: 'op', reviewId: 'approved', changes: [], outcome: null });
      statuses(body);
      if (statuses.mock.calls.length === 1) return new HttpResponse(null, { status: 404 });
      return HttpResponse.json({ operationId: 'op', outcome: 'Confirmed' });
    }),
    http.post('*/api/v1/stacks/' + (releaseId ? 'rollback' : 'apply'), () => {
      writes();
      return new HttpResponse(null, { status: 502 });
    }),
  );
  const { user } = renderCitadel(<HostDeployment stackId="s1" releaseId={releaseId} />);
  const click = async (name: string) => user.click(await screen.findByRole('button', { name }));
  await click('Review ' + action);
  await user.click(await screen.findByRole('checkbox', { name: /I reviewed these effects/i }));
  await click('Confirm ' + action);
  await click('Check operation');
  await waitFor(() => expect(statuses).toHaveBeenCalledTimes(1));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Check operation' })).toBeEnabled());
  await click('Check operation');
  await screen.findByText('Confirmed');
  expect(writes).toHaveBeenCalledTimes(1);
  expect(statuses).toHaveBeenCalledTimes(2);
  expect(statuses).toHaveBeenLastCalledWith({
    operationId: 'op',
    statusReviewId: 'approved',
    ...(releaseId && { rollbackReleaseId: releaseId }),
  });
});

it('clears private editor content when a later source review denies access', async () => {
  const stack = { id: 's1', capabilities: { canReviewHostSource: true, canReadHostFiles: true } } as StackView;
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', async ({ request }) => {
      const body = (await request.json()) as { documents?: boolean };
      if (!body.documents) return new HttpResponse(null, { status: 403 });
      return HttpResponse.json({ documents: [{ fileId: 'doc', path: 'compose.yaml' }] });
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
        attempts: [
          { ...base, id: 'a2', verification: 'Conflict', decision: 'Unconfirmed', current: false },
          { ...base, id: 'a1', verification: 'Verified', decision: 'Confirmed', current: true, releaseId: 'r1' },
        ],
      });
    }),
  );
  const { user } = renderCitadel(<HostSourcePanel stack={stack} />);
  await user.click(screen.getByRole('button', { name: 'Check deployment history' }));
  await screen.findByText(/Apply · Unconfirmed/);
  expect(reads).toHaveBeenCalledExactlyOnceWith({ history: true });
  expect(screen.getAllByRole('button', { name: 'Review current IDs against this release' })).toHaveLength(1);
  expect(screen.queryByRole('button', { name: 'Review deployment approval' })).not.toBeInTheDocument();
});

it('keeps rollback effects outside the release table and requires fresh consent after closing', async () => {
  const { HostDeployment } = await import('./host-source');
  server.use(
    http.post('*/api/v1/stacks/s1/host-source/review', () =>
      HttpResponse.json({
        operationId: 'op',
        reviewId: 'review',
        changes: ['web · ' + 'a'.repeat(64)],
        outcome: null,
      }),
    ),
  );
  const { user } = renderCitadel(<HostDeployment stackId="s1" releaseId="r1" />);
  await user.click(screen.getByRole('button', { name: 'Review rollback' }));
  await screen.findByRole('dialog', { name: 'Restore the selected release' });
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
        files: [],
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
  expect(screen.queryByRole('button', { name: 'Use selection' })).toBeNull();
  await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
  await user.click(await screen.findByRole('button', { name: 'Use selection' }));
  expect(calls).toEqual([
    {
      path,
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
  await user.click(screen.getByRole('button', { name: 'Use selection' }));
  expect(review).toHaveBeenLastCalledWith(expect.objectContaining({ automaticHostMembership: true }));
  await user.click(screen.getByRole('button', { name: 'Load Compose file' }));
  expect(await screen.findByRole('checkbox', automatic)).not.toBeChecked();
  expect(review).toHaveBeenLastCalledWith(null);
});
