import { screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import type { PlatformView } from '@/api/generated/api.types';
import { PlatformInventoryContext } from '@/lib/context/app-context';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { ImportFromHost } from './import-from-host';

const discovery = '*/api/v1/platforms/p/host-stack-files';
const review = '*/api/v1/platforms/p/host-stack-imports/review';
const submit = '*/api/v1/stacks/import-host';

function setup(allowed = true) {
  const scans = vi.fn();
  const previews = vi.fn();
  server.use(
    http.get('*/api/v1/profile', () =>
      HttpResponse.json({
        id: 'actor',
        authorization: { isAdministrator: false, canCreateHostStack: true },
        authentication: { isSharedAccount: false },
      }),
    ),
    http.get('*/api/v1/platforms', () =>
      HttpResponse.json({
        platforms: [
          { id: 'p', name: 'Homelab', type: 'Docker', capabilities: { canManageHostStackFiles: allowed } },
          { id: 'other', name: 'Swarm', type: 'DockerSwarm', capabilities: { canManageHostStackFiles: true } },
        ],
      }),
    ),
    http.post(discovery, () => {
      scans();
      return HttpResponse.json({
        projects: ['/srv/a/compose.override.yml', '/srv/a/compose.yaml', '/srv/b/compose.yaml'],
        projectDirectories: ['/srv'],
        discoveryConfigured: true,
      });
    }),
    http.post(review, async ({ request }) => {
      const body = (await request.json()) as { directory: string };
      previews(body);
      return HttpResponse.json(
        body.directory === '/srv/a'
          ? {
              project: 'photos',
              status: 'Ready',
              services: 1,
              containers: ['running'],
              revision: 'rev',
              previewFingerprint: 'fp',
            }
          : { project: 'tools', status: 'Files only', services: 2, containers: [], revision: 'other' },
      );
    }),
  );
  return { ...renderCitadel(<ImportFromHost />), scans, previews };
}

it('retains a review across unrelated inventory changes and clears it on loss of access', async () => {
  const { user, rerender, scans } = setup();
  const current = {
    id: 'p',
    name: 'Homelab',
    type: 'Docker',
    capabilities: { canManageHostStackFiles: true },
  } as PlatformView;
  const other = { ...current, id: 'p2', name: 'Lab' };
  const inventory = (platforms: PlatformView[], platformsLive = true) => (
    <PlatformInventoryContext.Provider value={{ platforms, platformsLive, isLoading: false }}>
      <ImportFromHost />
    </PlatformInventoryContext.Provider>
  );
  rerender(inventory([], false));
  await user.click(await screen.findByRole('button', { name: 'Import from host' }));
  await screen.findByText('Files only');
  await user.click(await screen.findByRole('checkbox', { name: 'Select photos' }));
  rerender(inventory([current, other]));
  expect(screen.getByRole('checkbox', { name: 'Select photos' })).toBeChecked();
  expect(scans).toHaveBeenCalledOnce();
  rerender(inventory([other]));
  expect(screen.queryByText('photos')).not.toBeInTheDocument();
  expect(await screen.findByRole('button', { name: 'Import from host' })).toBeEnabled();
});

it('imports reviewed identities once in the background and retries only a confirmed failure', async () => {
  const { user, scans, previews } = setup();
  const submitted = vi.fn();
  let resolve!: () => void;
  const pending = new Promise<void>((r) => {
    resolve = r;
  });
  server.use(
    http.post(submit, async ({ request }) => {
      submitted(await request.json());
      if (submitted.mock.calls.length > 1) return HttpResponse.json([{ index: 0, status: 'Imported', stackId: 'two' }]);
      await pending;
      return HttpResponse.json([
        { index: 0, status: 'Importing' },
        { index: 0, status: 'Imported', stackId: 'one' },
        { index: 1, status: 'Failed', detail: 'Offline', retryable: true },
      ]);
    }),
  );
  const trigger = await screen.findByRole('button', { name: 'Import from host' });
  expect(scans).not.toHaveBeenCalled();
  await user.click(trigger);
  await screen.findByText('Files only');
  await screen.findByText('Ready');
  expect(previews).toHaveBeenCalledWith({
    directory: '/srv/a',
    composePaths: ['compose.yaml', 'compose.override.yml'],
  });
  await user.click(screen.getByRole('checkbox', { name: /Select all eligible/ }));
  await user.click(screen.getByRole('button', { name: 'Import 2 Stacks' }));
  await user.click(await screen.findByRole('button', { name: 'Run in background' }));
  resolve();
  await user.click(await screen.findByRole('button', { name: 'Import results' }));
  expect(screen.getByRole('link', { name: 'photos' })).toHaveAttribute('href', '/stacks/edit/one/');
  expect(submitted).toHaveBeenCalledOnce();
  const tools = { directory: '/srv/b', composePaths: ['compose.yaml'], project: 'tools', revision: 'other' };
  expect(submitted).toHaveBeenCalledWith({
    platformId: 'p',
    projects: [
      {
        directory: '/srv/a',
        composePaths: ['compose.yaml', 'compose.override.yml'],
        project: 'photos',
        revision: 'rev',
        previewFingerprint: 'fp',
      },
      tools,
    ],
  });
  await user.click(screen.getByRole('button', { name: 'Retry failed' }));
  expect(await screen.findByRole('link', { name: 'tools' })).toHaveAttribute('href', '/stacks/edit/two/');
  expect(submitted).toHaveBeenLastCalledWith({ platformId: 'p', projects: [tools] });
  expect(scans).toHaveBeenCalledOnce();
});

it('does not retry unknown outcomes when a stream ends early', async () => {
  const { user } = setup();
  server.use(http.post(submit, () => HttpResponse.json([{ index: 0, status: 'Importing' }])));
  await user.click(await screen.findByRole('button', { name: 'Import from host' }));
  await screen.findByText('Ready');
  await screen.findByText('Files only');
  await user.click(screen.getByRole('checkbox', { name: 'Select photos' }));
  await user.click(screen.getByRole('button', { name: 'Import 1 Stack' }));
  await screen.findByText('Unconfirmed');
  expect(screen.getByText('0 imported · 0 failed · 1 unconfirmed')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Details for photos' }));
  expect(screen.getByText(/Result unconfirmed/)).toBeVisible();
  expect(screen.queryByRole('button', { name: /Retry/ })).not.toBeInTheDocument();
});

it('blocks duplicate Compose project names in different directories', async () => {
  const { user } = setup();
  server.use(
    http.post(review, () =>
      HttpResponse.json({ project: 'photos', status: 'Files only', services: 1, containers: [], revision: 'same' }),
    ),
  );
  await user.click(await screen.findByRole('button', { name: 'Import from host' }));
  expect(await screen.findAllByText('Conflict')).toHaveLength(2);
  for (const checkbox of screen.getAllByRole('checkbox', { name: 'Select photos' })) expect(checkbox).toBeDisabled();
});

it('hides the action without Host management on any eligible Platform', async () => {
  const { queryClient, scans } = setup(false);
  await waitFor(() =>
    expect(
      queryClient
        .getQueryCache()
        .getAll()
        .filter((q) => q.state.status === 'success'),
    ).toHaveLength(2),
  );
  expect(screen.queryByRole('button', { name: 'Import from host' })).not.toBeInTheDocument();
  expect(scans).not.toHaveBeenCalled();
});

it('explains missing directories to delegated users without starting reviews', async () => {
  const { user, previews } = setup();
  server.use(http.post(discovery, () => HttpResponse.json({ projects: [], discoveryConfigured: false })));
  await user.click(await screen.findByRole('button', { name: 'Import from host' }));
  expect(await screen.findByText(/Ask an administrator to configure Host directories/)).toBeVisible();
  expect(previews).not.toHaveBeenCalled();
  expect(screen.getByRole('button', { name: 'Import Stacks' })).toBeDisabled();
});

it('keeps scan failures distinct from invalid files and skips ambiguous groups', async () => {
  const { user } = setup();
  const checked = vi.fn();
  server.use(
    http.post(discovery, () =>
      HttpResponse.json({
        projects: ['/srv/a/compose.yaml', '/srv/a/compose.yml', '/srv/b/compose.yaml', '/srv/c/compose.yaml'],
        problem: 'Some projects may be missing.',
      }),
    ),
    http.post(review, async ({ request }) => {
      const { directory } = (await request.json()) as { directory: string };
      checked(directory);
      return directory === '/srv/b'
        ? HttpResponse.json({ status: 'Invalid file', project: 'b', detail: 'Invalid YAML.' })
        : new HttpResponse(null, { status: 503 });
    }),
  );
  await user.click(await screen.findByRole('button', { name: 'Import from host' }));
  await screen.findByText('Check failed');
  expect(await screen.findByText('Invalid file')).toBeVisible();
  expect(screen.getByText('Some projects may be missing.')).toBeVisible();
  expect(screen.getByText('Conflict')).toBeVisible();
  expect(checked).not.toHaveBeenCalledWith('/srv/a');
  expect(screen.getByRole('button', { name: 'Import Stacks' })).toBeDisabled();
});

it('distinguishes rejection before admission from losing a running stream', async () => {
  const { user } = setup();
  server.use(http.post(submit, () => HttpResponse.json({ detail: 'Too many Stack operations.' }, { status: 409 })));
  await user.click(await screen.findByRole('button', { name: 'Import from host' }));
  await screen.findByText('Ready');
  await screen.findByText('Files only');
  await user.click(screen.getByRole('checkbox', { name: 'Select photos' }));
  await user.click(screen.getByRole('button', { name: 'Import 1 Stack' }));
  expect(await screen.findByText('Too many Stack operations.')).toBeVisible();
  expect(screen.getByText('0 imported · 1 failed')).toBeVisible();
  expect(screen.queryByText('Unconfirmed')).not.toBeInTheDocument();
});

it.each(['Conflict', 'Review files'])('keeps %s rows visible and out of bulk import', async (status) => {
  const { user } = setup();
  server.use(
    http.post(review, () =>
      HttpResponse.json({
        project: 'web',
        status,
        services: 2,
        containers: [],
        detail: 'Different project directory',
      }),
    ),
  );
  await user.click(await screen.findByRole('button', { name: 'Import from host' }));
  await waitFor(() => expect(screen.getAllByText(status)).toHaveLength(2));
  expect(screen.getAllByText('Unknown')).toHaveLength(2);
  expect(screen.getAllByText('web')).toHaveLength(2);
  expect(screen.getByRole('button', { name: 'Import Stacks' })).toBeDisabled();
});
