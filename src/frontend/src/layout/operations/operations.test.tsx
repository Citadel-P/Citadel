import { useContext } from 'react';
import { WorkflowRunAnchor } from '@/components/custom/sheet-link-actions';
import { Operations } from '@/lib/operations';
import { act, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { renderCitadel } from '@/test/render-citadel';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { server } from '@/test/server';
import * as editor from '@/components/custom/workload-file-editor';
import type { OperationLogPage } from '@/api/generated/api.types';
import { useTaskSheet } from '@/lib/atoms';
import { PlatformContext, PlatformInventoryContext } from '@/lib/context/app-context';
import { RealtimeContext } from '@/lib/context/realtime-context';
import { LiveTask } from '@/components/custom/task-sheet';
import { clearOperations, operationsKey, OperationScope } from '@/lib/operations';
import { description, loadRows, saveRows, updateRow, type Row } from './model';
import { OperationsProvider } from './provider';
import { OperationsPanel } from './panel';

vi.mock('@/lib/monaco', () => ({ MonacoDiff: () => null, MonacoEditor: () => null }));
const platformId = '019ffb55-f35e-7178-91f2-281696860dc8';
const id = 'pull-019ffb55-f35e-7178-91f2-281696860dc7';
const receipt = {
  id,
  platformId,
  targetId: platformId,
  platformName: 'Local',
  name: 'private/demo',
  kind: 'Pull',
  startedAt: '2026-12-31T00:00:00Z',
  status: 'Running',
};
const token = 'header.' + btoa(JSON.stringify({ sub: 'demo' })) + '.signature';
const api = 'http://localhost/api/v1';
const actor = JSON.stringify(['http://localhost', undefined, 'demo']);
const row: Row = { key: 'one', kind: 'pull', id, started: 1, status: 'Running' };

function Start() {
  const tracker = useContext(Operations);
  const { open } = useTaskSheet('Image');
  const deploy = useTaskSheet('Deployment');
  const script = useTaskSheet('Script');
  return (
    <>
      <input aria-label="Draft description" />
      <WorkflowRunAnchor runId={platformId}>Past run</WorkflowRunAnchor>
      <button onClick={() => tracker!.track('build', id.slice(5), platformId)}>Start build</button>
      <button onClick={() => tracker!.track('workflow', platformId, platformId)}>Start workflow</button>
      <button
        onClick={() =>
          deploy.open({ kind: 'deploy', payload: { id: platformId, name: 'storefront', recreate: false } })
        }>
        Start deployment
      </button>
      <button
        onClick={() =>
          script.open({ kind: 'scriptRun', payload: { id: platformId, name: 'Export', mode: 'run', argsJson: '{}' } })
        }>
        Start script
      </button>
      <button onClick={() => open({ kind: 'pull', payload: { imageTag: 'private/demo', platformId } })}>
        Start pull
      </button>
    </>
  );
}
function renderPanel(connectionFactory?: () => FakeRealtimeConnection, route = '/') {
  const panel = (
    <PlatformContext.Provider value={{ isLoading: false, currentPlatform: undefined }}>
      <PlatformInventoryContext.Provider value={{ isLoading: false, platforms: [], platformsLive: false }}>
        <OperationsProvider>
          <Start />
          <OperationsPanel />
        </OperationsProvider>
      </PlatformInventoryContext.Provider>
    </PlatformContext.Provider>
  );
  return renderCitadel(
    connectionFactory ? (
      panel
    ) : (
      <RealtimeContext.Provider value={{ liveConnectionState: 'disconnected', retryConnection: async () => {} }}>
        {panel}
      </RealtimeContext.Provider>
    ),
    {
      route,
      auth: { accessToken: token },
      reactStrictMode: true,
      groups: connectionFactory
        ? { connectionFactory, startConnection: (connection) => connection.start() }
        : undefined,
    },
  );
}
beforeEach(() => {
  server.use(
    http.get(api + '/operations', () => HttpResponse.json({ items: [], totalCount: 0 })),
    http.get(api + '/profile/preferences', () => HttpResponse.json({})),
  );
});
afterEach(clearOperations);

it('keeps the idle Operations button available without showing a count', async () => {
  const { user } = renderPanel();
  const button = screen.getByRole('button', { name: 'Operations, 0 active, 0 failed' });
  expect(button).toHaveTextContent(/^$/);
  await user.click(button);
  const feed = within(await screen.findByRole('region', { name: 'Operations' }));
  expect(feed.getByRole('heading', { name: 'Operations' })).toBeVisible();
  expect(feed.getByText('Recent runs in this tab')).toBeVisible();
  expect(feed.getByText('No operations yet')).toBeVisible();
  expect(screen.getByRole('link', { name: 'View all operations' })).toHaveAttribute(
    'href',
    '/activities?view=operations',
  );
});

it('shows the deployment and outcome without repeating the result or reading logs', async () => {
  const operation = 'deployment-' + platformId + '-42';
  saveRows(actor, [{ ...row, kind: 'deploy', id: operation }]);
  const logs = vi.fn(() => HttpResponse.json({ id: operation, entries: [], hasMore: false }));
  server.use(
    http.get(api + '/operations/:id', () =>
      HttpResponse.json({
        ...receipt,
        id: operation,
        name: 'sops-deployment-test',
        kind: 'Deployment',
        platformName: 'p-01',
        status: 'Succeeded',
        finishedAt: receipt.startedAt,
      }),
    ),
    http.get(api + '/operations/:id/logs', logs),
  );
  const { user } = renderPanel();
  await user.click(await screen.findByRole('button', { name: 'Operations, 0 active, 0 failed' }));
  const feed = within(await screen.findByRole('region', { name: 'Operations' }));
  const action = await feed.findByRole('button', { name: 'Apply Deployment · sops-deployment-test' });
  expect(action).toHaveTextContent('Apply Deployment');
  expect(feed.queryByText('Deployment applied successfully.')).toBeNull();
  expect(action).toHaveAccessibleDescription(/Succeeded.*sops-deployment-test/);
  expect(feed.getByText('Succeeded')).toBeVisible();
  expect(feed.getByText('sops-deployment-test')).toBeVisible();
  expect(feed.queryByText('p-01')).toBeNull();
  expect(logs).not.toHaveBeenCalled();
});

it('opens a focused Deployment sheet with authorized metadata and no duplicate success banner', async () => {
  const operation = 'deployment-' + platformId + '-42';
  saveRows(actor, [{ ...row, kind: 'deploy', id: operation }]);
  const attempt = {
    ...receipt,
    id: operation,
    name: 'edge-api',
    kind: 'Deployment',
    status: 'Succeeded',
    finishedAt: receipt.startedAt,
  };
  const lookup = vi.fn(({ request }) => {
    expect(new URL(request.url).searchParams.get('id')).toBe(operation);
    return HttpResponse.json({
      items: [
        {
          ...attempt,
          actorName: 'Morgan',
          resourceType: 'Deployment',
          resourceName: attempt.name,
          resourceId: platformId,
        },
      ],
      totalCount: 1,
    });
  });
  server.use(
    http.get(api + '/operations', lookup),
    http.get(api + '/operations/:id', () => HttpResponse.json(attempt)),
    http.get(api + '/operations/:id/logs', () =>
      HttpResponse.json({
        id: operation,
        hasMore: false,
        entries: [
          {
            sequence: 1,
            kind: 'terminal',
            severity: 'success',
            createdAt: receipt.startedAt,
            message: 'Deployment is now running.',
          },
        ],
      }),
    ),
  );
  const { user } = renderPanel();
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  const action = await screen.findByRole('button', { name: 'Apply Deployment · edge-api' });
  expect(lookup).not.toHaveBeenCalled();
  await user.click(action);
  const sheet = await screen.findByRole('dialog', { name: 'edge-api' });
  expect(sheet).toHaveClass('top-0', 'rounded-b-md');
  const view = within(sheet);
  expect(await view.findByText('Morgan')).toBeVisible();
  expect(view.getByText('Succeeded')).toBeVisible();
  expect(view.queryByRole('navigation')).toBeNull();
  expect(view.getByRole('link', { name: 'Open resource' })).toHaveAttribute('href', '/deployments/edit/' + platformId);
  expect(await view.findAllByText('Deployment is now running.')).toHaveLength(1);
  expect(view.getByText('UTC')).toBeVisible();
  expect(sessionStorage.getItem(operationsKey)).not.toContain('Morgan');
});

it('keeps the header menu closed after dismissing a saved operation and lets the user reopen it', async () => {
  saveRows(actor, [row]);
  server.use(
    http.get(api + '/operations/:id', () => HttpResponse.json({ ...receipt, status: 'Succeeded' })),
    http.get(api + '/operations/:id/logs', () => HttpResponse.json({ id, entries: [], hasMore: false })),
  );
  const { user } = renderPanel();
  const trigger = await screen.findByRole('button', { name: 'Operations, 0 active, 0 failed' });
  await user.click(trigger);
  await user.click(await screen.findByRole('button', { name: 'Pull image · private/demo' }));
  const sheet = within(await screen.findByRole('dialog'));
  await user.click(sheet.getByRole('button', { name: 'Close' }));
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(trigger).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByRole('region', { name: 'Operations' })).toBeNull();
  await user.click(trigger);
  expect(await screen.findByRole('button', { name: 'Pull image · private/demo' })).toBeVisible();
});

it('prioritizes cancellation and final results over earlier progress in the status label', () => {
  const pulling = { ...row, stage: 'pull' };
  expect(description(pulling)).toBe('Downloading');
  expect(description({ ...pulling, cancellation: 'unknown' })).toBe('Cancellation unconfirmed');
  expect(description({ ...pulling, status: 'Unconfirmed' })).toBe('Unconfirmed');
  expect(description({ ...pulling, status: 'Succeeded', warning: true })).toBe('Completed with warnings');
  expect(description({ ...pulling, status: 'Succeeded' })).toBe('Succeeded');
  expect(description({ ...pulling, status: 'Failed', error: 'private output' })).toBe('Failed');
});

async function startLivePull() {
  let stream!: ReadableStreamDefaultController<Uint8Array>;
  let done = false;
  const submit = vi.fn(
    () =>
      new HttpResponse(
        new ReadableStream<Uint8Array>({
          start(controller) {
            stream = controller;
            stream.enqueue(new TextEncoder().encode('[{"status":"Pulling"}'));
          },
        }),
        { headers: { 'x-citadel-operation-id': id } },
      ),
  );
  const read = vi.fn(() =>
    HttpResponse.json(done ? { ...receipt, status: 'Succeeded', finishedAt: new Date().toISOString() } : receipt),
  );
  server.use(http.post(api + '/images/pull', submit), http.get(api + '/operations/:id', read));
  const { user, queryClient } = renderPanel();
  await user.click(screen.getByText('Start pull'));
  await waitFor(() => expect(read).toHaveBeenCalled());
  const finish = async () => {
    done = true;
    await act(async () => {
      stream.enqueue(new TextEncoder().encode(',{"dockerImageId":"registered"}]'));
      stream.close();
    });
  };
  return { user, queryClient, read, submit, finish };
}

it('keeps a cancelled queued Script neutral without marking execution as started', async () => {
  const report = vi.fn();
  server.use(
    http.post(api + '/scripts/' + platformId + '/run', () =>
      HttpResponse.json([
        { runId: platformId, status: 'Queued', progressMessage: 'Waiting for host' },
        { runId: platformId, status: 'Cancelled', progressMessage: 'Run cancelled by user' },
      ]),
    ),
  );
  renderCitadel(
    <OperationScope.Provider value={{ selected: true, report, minimize: vi.fn(), close: vi.fn() }}>
      <LiveTask
        type="Script"
        task={{ kind: 'scriptRun', payload: { id: platformId, name: 'Export', mode: 'run', argsJson: '{}' } }}
      />
    </OperationScope.Provider>,
  );
  expect(await screen.findByText('Cancelled')).toBeVisible();
  const steps = screen.getByRole('navigation', { name: 'Script stages' });
  expect(steps).toHaveTextContent('Queue — cancelled');
  expect(steps).toHaveTextContent('Execute — upcoming');
  expect(steps.querySelector('[aria-current]')).toBeNull();
  expect(screen.queryByText('Failed')).toBeNull();
  expect(report).toHaveBeenCalledWith(expect.objectContaining({ status: 'Cancelled' }));
});

it('keeps progress and one set of log controls in the launch sheet through completion', async () => {
  const { user, finish, submit } = await startLivePull();
  const sheet = within(await screen.findByRole('dialog'));
  expect(sheet.getByRole('heading', { name: 'private/demo' })).toBeVisible();
  expect(sheet.getByText('Running')).toBeVisible();
  const stages = sheet.getByRole('navigation', { name: 'Image pull stages' });
  expect(stages).toHaveTextContent('Pull — current step');
  const controls = within(await sheet.findByRole('group', { name: 'Log controls' }));
  const wrap = controls.getByRole('button', { name: 'Wrap Lines', pressed: true });
  await user.click(wrap);
  expect(wrap).toHaveAttribute('aria-pressed', 'false');
  expect(controls.queryByRole('button', { name: 'Timestamps' })).toBeNull();
  expect(controls.getByRole('button', { name: 'Copy logs' })).toBeEnabled();
  expect(controls.getByRole('button', { name: 'Download logs' })).toBeEnabled();
  const search = controls.getByRole('button', { name: 'Search logs' });
  await user.click(search);
  expect(sheet.getByRole('textbox', { name: 'Search logs' })).toHaveFocus();
  await user.keyboard('{Escape}');
  expect(search).toHaveFocus();
  await finish();
  expect(await sheet.findByText('Succeeded')).toBeVisible();
  expect(stages).toHaveTextContent('Register — completed');
  const logs = within(sheet.getByRole('region', { name: 'Operation logs' }));
  expect(await logs.findByText(/Image downloaded/)).toBeVisible();
  expect(sheet.getAllByText(/Image downloaded/)).toHaveLength(1);
  expect(submit).toHaveBeenCalledOnce();
});

it('minimizes and restores the same live sheet and hides the card without cancelling', async () => {
  const { user, read, submit, finish } = await startLivePull();
  const reads = read.mock.calls.length;
  expect(await screen.findByRole('dialog')).toHaveClass('bottom-0', 'rounded-t-md');
  await user.click(await screen.findByRole('button', { name: 'Minimize operation' }));
  const tray = within(await screen.findByLabelText('Minimized operations'));
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.queryByRole('region', { name: 'Operations' })).toBeNull();
  await user.click(tray.getByRole('button', { name: 'Restore Pull image · private/demo' }));
  expect(await screen.findByRole('dialog')).toHaveClass('bottom-0');
  await user.click(screen.getByRole('button', { name: 'Minimize operation' }));
  await user.click(await screen.findByRole('button', { name: 'Hide minimized operation' }));
  expect(screen.queryByLabelText('Minimized operations')).toBeNull();
  expect(read).toHaveBeenCalledTimes(reads);
  await finish();
  await screen.findByRole('button', { name: 'Operations, 0 active, 0 failed' });
  expect(loadRows(actor)[0]?.id).toBe(id);
  expect(submit).toHaveBeenCalledOnce();
});

it('stacks minimized attempts across reload and restores or hides only the chosen card', async () => {
  const secondId = id.slice(0, -1) + '9';
  saveRows(actor, [row, { ...row, key: 'second', id: secondId }]);
  const logs = vi.fn(({ params }) => HttpResponse.json({ id: params.id, entries: [], hasMore: false }));
  let finished = false;
  server.use(
    http.get(api + '/operations/:id', ({ params }) =>
      HttpResponse.json({
        ...receipt,
        id: params.id,
        name: params.id === id ? 'first' : 'second',
        status: finished && params.id === id ? 'Succeeded' : 'Running',
      }),
    ),
    http.get(api + '/operations/:id/logs', logs),
  );
  const { user, unmount } = renderPanel();
  for (const name of ['first', 'second']) {
    await user.click(screen.getByRole('button', { name: /Operations,/ }));
    await user.click(await screen.findByRole('button', { name: 'Pull image · ' + name }));
    await user.click(await screen.findByRole('button', { name: 'Minimize operation' }));
  }
  expect(screen.getAllByRole('button', { name: /Restore Pull image/ })).toHaveLength(2);
  expect(sessionStorage.getItem(operationsKey)).not.toContain('first');
  unmount();
  expect(document.body.style.getPropertyValue('--operation-tray-height')).toBe('');
  finished = true;
  logs.mockClear();
  const reloaded = renderPanel();
  const tray = within(await screen.findByLabelText('Minimized operations'));
  expect(await tray.findByText('Succeeded')).toBeVisible();
  expect(await tray.findByText('Running')).toBeVisible();
  expect(logs).not.toHaveBeenCalled();
  await reloaded.user.click(tray.getByRole('button', { name: 'Restore Pull image · first' }));
  expect(
    loadRows(actor)
      .filter((item) => item.minimized)
      .map((item) => item.id),
  ).toEqual([secondId]);
  await reloaded.user.click(await screen.findByRole('button', { name: 'Minimize operation' }));
  await reloaded.user.click(tray.getByRole('button', { name: 'Hide minimized operation', description: /second/ }));
  expect(tray.getByRole('button', { name: 'Restore Pull image · first' })).toBeVisible();
  expect(
    loadRows(actor)
      .filter((item) => item.minimized)
      .map((item) => item.id),
  ).toEqual([id]);
  expect(loadRows(actor)).toHaveLength(2);
});

it('keeps the original output when an operation finishes while minimized', async () => {
  const { user, queryClient, submit, finish } = await startLivePull();
  await user.click(await screen.findByRole('button', { name: 'Minimize operation' }));
  await finish();
  const tray = within(await screen.findByLabelText('Minimized operations'));
  expect(await tray.findByText('Succeeded')).toBeVisible();
  await waitFor(() =>
    expect(queryClient.getQueryData(['getOperationReceipt', { id }])).toMatchObject({ data: { status: 'Succeeded' } }),
  );
  await user.click(tray.getByRole('button', { name: 'Restore Pull image · private/demo' }));
  const detail = within(await screen.findByRole('dialog'));
  expect(await detail.findByText(/Image downloaded/)).toBeVisible();
  await user.click(detail.getByRole('button', { name: 'Close' }));
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.queryByRole('region', { name: 'Operations' })).toBeNull();
  expect(submit).toHaveBeenCalledOnce();
});

it('inspects an active pull from the header using the original stream and restores that view', async () => {
  const { user, submit, finish } = await startLivePull();
  await user.keyboard('{Escape}');
  await user.click(screen.getByRole('button', { name: /Operations,/ }));
  await user.click(await screen.findByRole('button', { name: 'Pull image · private/demo' }));
  const sheet = await screen.findByRole('dialog', { name: 'private/demo' });
  expect(sheet).toHaveClass('top-0');
  const detail = within(sheet);
  expect(detail.getByRole('region', { name: 'Operation logs' })).toBeVisible();
  expect(detail.queryByRole('navigation')).toBeNull();
  await user.click(detail.getByRole('button', { name: 'Minimize operation' }));
  await finish();
  await user.click(await screen.findByRole('button', { name: 'Restore Pull image · private/demo' }));
  expect(await screen.findByRole('dialog', { name: 'private/demo' })).toHaveClass('top-0');
  expect(await screen.findByText('Succeeded')).toBeVisible();
  expect(submit).toHaveBeenCalledOnce();
});

it('keeps strict-mode submissions independent and never resubmits when a detail is reopened', async () => {
  const streams: ReadableStreamDefaultController<Uint8Array>[] = [];
  const pulls = vi.fn(
    () =>
      new HttpResponse(
        new ReadableStream<Uint8Array>({
          start(controller) {
            streams.push(controller);
            controller.enqueue(new TextEncoder().encode('[{"status":"Pulling"}'));
          },
        }),
        { headers: { 'x-citadel-operation-id': streams.length === 1 ? id : id.slice(0, -1) + '8' } },
      ),
  );
  server.use(
    http.post(api + '/images/pull', pulls),
    http.get(api + '/operations/:id', ({ params }) => HttpResponse.json({ ...receipt, id: params.id })),
  );
  const { user } = renderPanel();
  await user.click(screen.getByText('Start pull'));
  await waitFor(() => expect(pulls).toHaveBeenCalledTimes(1));
  await user.keyboard('{Escape}');
  await user.click(screen.getByRole('button', { name: /Operations,/ }));
  const list = await screen.findByRole('region', { name: 'Operations' });
  await user.click(within(list).getByRole('button', { name: /^Pull image/ }));
  await screen.findByRole('dialog');
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('dialog')).toBeNull();
  expect(screen.queryByRole('region', { name: 'Operations' })).toBeNull();
  await user.click(screen.getByText('Start pull'));
  await waitFor(() => expect(pulls).toHaveBeenCalledTimes(2));
  await user.keyboard('{Escape}');
  await screen.findByRole('button', { name: 'Operations, 2 active, 0 failed' });
  await waitFor(() => expect(loadRows(actor).map((item) => item.id)).toEqual([id.slice(0, -1) + '8', id]));
  expect(sessionStorage.getItem(operationsKey)).not.toContain('private/demo');
  expect(screen.queryByRole('dialog')).toBeNull();
  await act(async () => {
    for (const stream of streams) {
      stream.enqueue(new TextEncoder().encode(',{"dockerImageId":"registered"}]'));
      stream.close();
    }
  });
  expect(pulls).toHaveBeenCalledTimes(2);
});

it('recovers exact attempts on refresh and keeps failures until acknowledged', async () => {
  saveRows(actor, [row, { ...row, key: 'second', id: id.slice(0, -1) + '9' }]);
  server.use(
    http.get(api + '/operations/:id', ({ params }) =>
      HttpResponse.json({ ...receipt, id: params.id, status: params.id === id ? 'Failed' : 'Succeeded' }),
    ),
  );
  const { user } = renderPanel();
  await user.click(await screen.findByRole('button', { name: 'Operations, 0 active, 1 failed' }));
  await user.click(screen.getByRole('button', { name: 'Clear completed' }));
  expect(screen.getByText('Failed')).toBeVisible();
  expect(loadRows(actor).map((item) => item.id)).toEqual([id]);
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('region')).toBeNull();
  await user.keyboard('{Enter}');
  await user.click(await screen.findByRole('button', { name: /Acknowledge/ }));
  expect(loadRows(actor)).toEqual([]);
});

it('drops private state on access denial and never restores a different account', async () => {
  saveRows(actor, [{ ...row, minimized: true }]);
  expect(loadRows('someone else')).toEqual([]);
  server.use(http.get(api + '/operations/:id', () => new HttpResponse(null, { status: 403 })));
  renderPanel();
  await waitFor(() => expect(loadRows(actor)).toEqual([]));
  expect(screen.queryByText(/private/)).toBeNull();
});

it('lets a confirmed result win over a late or lost cancellation response', () => {
  const pending = updateRow(row, { cancellation: 'requested' }, false, 2);
  const completed = updateRow(pending, { status: 'Succeeded' }, false, 3);
  expect(updateRow(completed, { cancellation: 'unknown' }, false, 4)).toEqual({
    ...row,
    status: 'Succeeded',
    finished: 3,
  });
});

it.each(['accepted', 'lost', 'denied'])(
  'requires confirmation and reconciles copy cancellation (%s)',
  async (outcome) => {
    const copyId = platformId;
    saveRows(actor, [{ ...row, id: copyId, kind: 'copy' }]);
    const progress = { id: copyId, platformId, restores: [], name: 'Staging', status: 'Restoring' };
    const cancel = vi.fn(() => {
      if (outcome === 'denied') return new HttpResponse(null, { status: 403 });
      if (outcome === 'lost') return HttpResponse.error();
      return HttpResponse.json({ ...progress, status: 'Cancelling' });
    });
    server.use(
      http.get(api + '/resource-copies/:id', () => HttpResponse.json(progress)),
      http.post(api + '/resource-copies/:id/cancel', cancel),
    );
    const { user } = renderPanel();
    await user.click(await screen.findByRole('button', { name: /Operations,/ }));
    await user.click(await screen.findByRole('button', { name: /^Copy · Staging/ }));
    await user.click(await screen.findByRole('button', { name: 'Cancel' }));
    expect(await screen.findByText(/destination volumes may remain/)).toBeVisible();
    expect(cancel).not.toHaveBeenCalled();
    await user.click(screen.getByRole('button', { name: 'Cancel copy' }));
    if (outcome === 'accepted') {
      expect(await screen.findByRole('button', { name: 'Cancellation requested' })).toBeDisabled();
      expect(loadRows(actor)[0].cancellation).toBe('requested');
    } else {
      await screen.findByText(outcome === 'lost' ? /No response/ : /Cancellation was declined/);
    }
    await user.keyboard('{Escape}');
    await user.click(screen.getByRole('button', { name: /Operations,/ }));
    await screen.findByRole('region', { name: 'Operations' });
    progress.status = 'Succeeded';
    await user.click(screen.getByRole('button', { name: /^Copy · Staging/ }));
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Cancel' })).toBeNull());
    await user.keyboard('{Escape}');
    await user.click(screen.getByRole('button', { name: /Operations,/ }));
    expect(await screen.findByText('Succeeded')).toBeVisible();
    expect(cancel).toHaveBeenCalledTimes(1);
  },
);

it('reconciles an interrupted response with the same receipt and never repeats the pull', async () => {
  const pull = vi.fn(() => HttpResponse.json([{ status: 'Pulling' }], { headers: { 'x-citadel-operation-id': id } }));
  const read = vi.fn(() => HttpResponse.json({ ...receipt, status: 'Succeeded' }));
  server.use(
    http.post(api + '/images/pull', pull),
    http.get(api + '/operations/' + id, read),
    http.get(api + '/operations/:id/logs', () => HttpResponse.json({ id, entries: [], hasMore: false })),
  );
  const { user } = renderPanel();
  await user.click(screen.getByText('Start pull'));
  expect(await screen.findByText('Succeeded')).toBeVisible();
  expect(screen.getByText('Pull image')).toBeVisible();
  expect(screen.getByText('Local')).toBeVisible();
  expect(await screen.findByText('No saved output for this operation.')).toBeVisible();
  expect(read).toHaveBeenCalled();
  expect(pull).toHaveBeenCalledOnce();
});

it('loads minimized Script summaries without fetching logs', async () => {
  saveRows(actor, [{ ...row, kind: 'scriptRun', id: platformId, ownerId: platformId, minimized: true }]);
  const run = {
    id: platformId,
    scriptId: platformId,
    scriptName: 'Export',
    queuedAt: receipt.startedAt,
    status: 'Interrupted',
    finishedAt: receipt.startedAt,
  };
  const logs = vi.fn(() => HttpResponse.json({ runId: platformId, logs: 'private output' }));
  server.use(
    http.get(api + '/scripts/:id/runs/:runId', ({ request }) => {
      expect(new URL(request.url).searchParams.get('summary')).toBe('true');
      return HttpResponse.json(run);
    }),
    http.get(api + '/scripts/:id/runs/:runId/logs', logs),
  );
  const { user } = renderPanel();
  expect(await screen.findByRole('button', { name: 'Restore Run Script · Export' })).toHaveAccessibleDescription(
    /Interrupted/,
  );
  await user.click(await screen.findByRole('button', { name: 'Operations, 0 active, 1 failed' }));
  expect(await screen.findByRole('button', { name: 'Run Script · Export' })).toHaveTextContent('Run Script');
  expect(screen.getByText('Export')).toBeVisible();
  expect(logs).not.toHaveBeenCalled();
  expect(sessionStorage.getItem(operationsKey)).not.toContain('Export');
  await user.click(screen.getByRole('button', { name: 'Run Script · Export' }));
  const sheet = await screen.findByRole('dialog', { name: 'Export' });
  expect(sheet).toHaveClass('top-0', 'rounded-b-md');
  const detail = within(sheet);
  expect(await detail.findByText('private output')).toBeVisible();
  expect(detail.getByText('Interrupted')).toBeVisible();
  expect(detail.getByRole('button', { name: 'Download logs' })).toBeVisible();
  expect(detail.getByRole('button', { name: 'Minimize operation' })).toBeVisible();
});

it('opens live Build progress without loading the project run list', async () => {
  const runId = id.slice(5);
  const list = vi.fn(() => HttpResponse.json({ runs: [] }));
  server.use(
    http.get(api + '/buildRuns', list),
    http.get(api + '/buildRuns/:id', () =>
      HttpResponse.json({
        id: runId,
        buildProjectId: platformId,
        projectNameSnapshot: 'Builder',
        status: 'Running',
        trigger: 'Manual',
        queuedAt: receipt.startedAt,
      }),
    ),
    http.get(api + '/buildProjects/:id', () => HttpResponse.json({ id: platformId, capabilities: { canApply: true } })),
    http.get(api + '/buildRuns/:id/logs', () => HttpResponse.json({ runId, logs: [] })),
  );
  const { user } = renderPanel(() => new FakeRealtimeConnection());
  await user.click(screen.getByRole('button', { name: 'Start build' }));
  const dialog = await screen.findByRole('dialog', { name: 'Builder' });
  expect(dialog).toHaveClass('bottom-0');
  const sheet = within(dialog);
  expect(await sheet.findByRole('button', { name: 'Cancel' })).toBeEnabled();
  expect(sheet.getByRole('navigation', { name: 'Build stages' })).toBeVisible();
  expect(sheet.getByRole('button', { name: 'Minimize operation' })).toBeVisible();
  expect(list).not.toHaveBeenCalled();
});

it('follows a Build log with the same inspector and respects execution capabilities', async () => {
  const runId = id.slice(5);
  saveRows(actor, [{ ...row, kind: 'build', id: runId, ownerId: platformId }]);
  const run = {
    id: runId,
    buildProjectId: platformId,
    projectNameSnapshot: 'Builder',
    platformSnapshot: { name: 'Local' },
    queuedAt: receipt.startedAt,
    status: 'Running',
    trigger: 'Webhook',
  };
  server.use(
    http.get(api + '/buildRuns/:id', () => HttpResponse.json(run)),
    http.get(api + '/buildProjects/:id', () =>
      HttpResponse.json({ id: platformId, capabilities: { canExecute: true, canApply: false } }),
    ),
    http.get(api + '/buildRuns/:id/logs', () => HttpResponse.json({ runId, logs: [] })),
  );
  let fake!: FakeRealtimeConnection;
  const { user } = renderPanel(() => (fake = new FakeRealtimeConnection()));
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  await user.click(await screen.findByRole('button', { name: 'Build · Builder' }));
  const detail = within(await screen.findByRole('dialog', { name: 'Builder' }));
  await waitFor(() => expect(fake.listenerCount('BuildRunLogsAppended')).toBe(1));
  act(() =>
    fake.emit('BuildRunLogsAppended', runId, [
      { id: 'one', message: 'Building layer', stream: 'stdout', createdAt: receipt.startedAt },
    ]),
  );
  expect(await detail.findByText(/Building layer/)).toBeVisible();
  expect(detail.getByText('Webhook')).toBeVisible();
  expect(detail.queryByRole('progressbar')).toBeNull();
  expect(detail.queryByRole('button', { name: 'Cancel' })).toBeNull();
});

it.each(['backupRun', 'backupRestoreRun'] as const)('opens saved %s output without progress steps', async (kind) => {
  const runId = id.slice(5);
  saveRows(actor, [{ ...row, kind, id: runId, ownerId: platformId }]);
  const path = api + (kind === 'backupRun' ? '/backupRuns/' : '/backupRestoreRuns/') + runId;
  const run = {
    id: runId,
    status: 'Succeeded',
    queuedAt: receipt.startedAt,
    completedAt: receipt.startedAt,
    ...(kind === 'backupRun'
      ? { policyNameSnapshot: 'Nightly', backupPolicyId: platformId, trigger: 'Manual', sourceSnapshot: {} }
      : { backupRunId: platformId, targetVolumeName: 'data' }),
  };
  server.use(
    http.get(path, () => HttpResponse.json(run)),
    http.get(path + '/logs', () => HttpResponse.json({ runId, logs: 'Processed 100 files' })),
  );
  const { user } = renderPanel();
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  await user.click(
    await screen.findByRole('button', { name: kind === 'backupRun' ? 'Backup · Nightly' : 'Restore · data' }),
  );
  const sheet = await screen.findByRole('dialog');
  expect(sheet).toHaveClass('top-0', 'rounded-b-md');
  expect(await within(sheet).findByText('Processed 100 files')).toBeVisible();
  expect(within(sheet).queryByRole('navigation')).toBeNull();
});

it('drops corrupt, duplicate and cross-kind references without losing valid attempts', () => {
  sessionStorage.setItem(
    operationsKey,
    JSON.stringify({
      actor,
      refs: [
        null,
        { ...row, kind: 'scriptRun', ownerId: platformId },
        { ...row, kind: 'swarmService', id: platformId },
        row,
        row,
      ],
    }),
  );
  expect(loadRows(actor).map((item) => item.id)).toEqual([id]);
  expect(updateRow(row, { id: platformId, stage: 'Wrong attempt' }, false, 42)).toBe(row);
});

it('keeps ongoing and unacknowledged attempts ahead of completed history at the storage limit', () => {
  const completed = Array.from({ length: 101 }, (_, index) => ({
    ...row,
    status: 'Succeeded',
    id: id.slice(0, -6) + index.toString().padStart(6, '0'),
  }));
  saveRows(actor, [...completed, row, { ...row, status: 'Failed', id: id.slice(0, -1) + '9' }]);
  const restored = loadRows(actor);
  expect(restored).toHaveLength(100);
  expect(restored.slice(0, 2).map((item) => item.id)).toEqual([id, id.slice(0, -1) + '9']);
});

it('follows copy snapshots without fetching each event or accepting an older GET', async () => {
  let fake!: FakeRealtimeConnection;
  saveRows(actor, [{ ...row, kind: 'copy', id: platformId }]);
  const progress = { id: platformId, platformId, restores: [], name: 'Staging', status: 'Restoring' };
  const read = vi.fn(() => HttpResponse.json(progress));
  server.use(http.get(api + '/resource-copies/:id', read));
  const { queryClient } = renderPanel(() => (fake = new FakeRealtimeConnection()));
  await waitFor(() => expect(fake.listenerCount('ResourceCopyInfoUpdated')).toBe(1));
  const count = read.mock.calls.length;
  const queryKey = ['getResourceCopy', { id: platformId }];
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  server.use(
    http.get(api + '/resource-copies/:id', async () => {
      await gate;
      return HttpResponse.json(progress);
    }),
  );
  const stale = queryClient.refetchQueries({ queryKey, exact: true });
  await waitFor(() => expect(queryClient.isFetching({ queryKey })).toBe(1));
  act(() => {
    fake.emit('ResourceCopyInfoUpdated', { ...progress, id: 'unrelated', status: 'Failed' });
    fake.emit('ResourceCopyInfoUpdated', { ...progress, status: 'Cancelling' });
    fake.emit('ResourceCopyInfoUpdated', { ...progress, status: 'Succeeded' });
    fake.emit('ResourceCopyInfoUpdated', progress);
  });
  release();
  await stale;
  await screen.findByRole('button', { name: 'Operations, 0 active, 0 failed' });
  expect(queryClient.getQueryData(queryKey)).toMatchObject({ data: { status: 'Succeeded' } });
  expect(read).toHaveBeenCalledTimes(count);
  await waitFor(() => expect(fake.listenerCount('ResourceCopyInfoUpdated')).toBe(0));
});

it.each(['pull', 'deploy', 'stack', 'stackRollback'] as const)(
  'updates %s from receipt snapshots without a GET when opening Operations',
  async (kind) => {
    let fake!: FakeRealtimeConnection;
    const key = kind === 'pull' ? id : (kind === 'deploy' ? 'deployment-' : 'stack-') + platformId + '-42';
    saveRows(actor, [{ ...row, kind, id: key }]);
    const attempt = { ...receipt, id: key, startedAt: new Date().toISOString() };
    const read = vi.fn(() => HttpResponse.json(attempt));
    server.use(http.get(api + '/operations/:id', read));
    const { user, queryClient } = renderPanel(() => (fake = new FakeRealtimeConnection()));
    await waitFor(() => expect(fake.listenerCount('OperationReceiptUpdated')).toBe(1));
    expect(fake.invoke.mock.calls.flat()).toContain('operation:' + key);
    const count = read.mock.calls.length;
    const button = screen.getByRole('button', { name: 'Operations, 1 active, 0 failed' });
    expect(button).toHaveTextContent(/^1$/);
    await user.click(button);
    await screen.findByText('Running');
    await user.keyboard('{Escape}');
    await user.click(button);
    await screen.findByText('Running');
    await user.keyboard('{Escape}');
    expect(read).toHaveBeenCalledTimes(count);
    act(() => {
      fake.emit('OperationReceiptUpdated', { ...attempt, id: 'unrelated', status: 'Failed' });
    });
    expect(queryClient.getQueryData(['getOperationReceipt', { id: key }])).toMatchObject({
      data: { status: 'Running' },
    });
    act(() => {
      fake.emit('OperationReceiptUpdated', { ...attempt, status: 'Succeeded', finishedAt: new Date().toISOString() });
      fake.emit('OperationReceiptUpdated', attempt);
    });
    await user.click(await screen.findByRole('button', { name: 'Operations, 0 active, 0 failed' }));
    expect(await screen.findByText('Succeeded')).toBeVisible();
    expect(read).toHaveBeenCalledTimes(count);
    expect(fake.listenerCount('OperationReceiptUpdated')).toBe(0);
  },
);

it('removes a previously visible receipt when read access is revoked', async () => {
  saveRows(actor, [row]);
  let allowed = true;
  server.use(
    http.get(api + '/operations/:id', () =>
      allowed ? HttpResponse.json(receipt) : new HttpResponse(null, { status: 404 }),
    ),
  );
  let fake!: FakeRealtimeConnection;
  const { user, queryClient } = renderPanel(() => (fake = new FakeRealtimeConnection()));
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  expect(await screen.findByRole('button', { name: 'Pull image · private/demo' })).toBeVisible();
  expect(screen.getByText('private/demo')).toBeVisible();
  await user.keyboard('{Escape}');
  act(() => fake.reconnecting());
  allowed = false;
  act(() => fake.reconnected());
  await user.click(screen.getByRole('button', { name: /Operations,/ }));
  await waitFor(() => expect(loadRows(actor)).toEqual([]));
  expect(screen.queryByText(/private\/demo/)).toBeNull();
  expect(queryClient.getQueryData(['getOperationReceipt', { id }])).toBeUndefined();
});

it('prefers a committed pull result over an ambiguous error in the open stream', async () => {
  const pull = vi.fn(() =>
    HttpResponse.json([{ errorMessage: 'Registration timed out' }], { headers: { 'x-citadel-operation-id': id } }),
  );
  server.use(
    http.post(api + '/images/pull', pull),
    http.get(api + '/operations/:id/logs', () => HttpResponse.json({ id, entries: [], hasMore: false })),
    http.get(api + '/operations/:id', () => HttpResponse.json({ ...receipt, status: 'Succeeded' })),
  );
  const { user } = renderPanel();
  await user.click(screen.getByText('Start pull'));
  expect(await screen.findByText('Succeeded')).toBeVisible();
  expect(screen.getByText('Pull image')).toBeVisible();
  expect(screen.getByText('Local')).toBeVisible();
  expect(await screen.findByText('No saved output for this operation.')).toBeVisible();
  expect(screen.queryByText('Registration timed out')).toBeNull();
  expect(pull).toHaveBeenCalledOnce();
});

it('retains the admitted Script ID before any frames and rejects progress for a different run', async () => {
  let stream!: ReadableStreamDefaultController<Uint8Array>;
  const submit = vi.fn(
    () =>
      new HttpResponse(
        new ReadableStream<Uint8Array>({
          start(controller) {
            stream = controller;
          },
        }),
        { headers: { 'x-citadel-operation-id': platformId } },
      ),
  );
  const read = vi.fn(() =>
    HttpResponse.json({
      id: platformId,
      scriptId: platformId,
      scriptName: 'Export',
      queuedAt: receipt.startedAt,
      status: 'Running',
    }),
  );
  server.use(http.post(api + '/scripts/:id/run', submit), http.get(api + '/scripts/:id/runs/:runId', read));
  const { user } = renderPanel();
  await user.click(screen.getByText('Start script'));
  await waitFor(() => expect(loadRows(actor)[0]?.id).toBe(platformId));
  await user.keyboard('{Escape}');
  await user.click(screen.getByRole('button', { name: /Operations,/ }));
  await act(async () =>
    stream.enqueue(new TextEncoder().encode(JSON.stringify([{ runId: id.slice(5), status: 'Succeeded' }]))),
  );
  await screen.findByText('Running');
  expect(loadRows(actor)[0]?.id).toBe(platformId);
  expect(read).toHaveBeenCalled();
  expect(submit).toHaveBeenCalledOnce();
});

it('separates completed attempts, failures and uncertain outcomes and keeps two pins independent', async () => {
  const attempts = ['Succeeded', 'Failed', 'Unconfirmed', 'Running'].map((status, index) => ({
    ...row,
    key: String(index),
    id: id.slice(0, -1) + index,
    status,
  }));
  saveRows(actor, attempts);
  server.use(
    http.get(api + '/operations/:id', ({ params }) => {
      const attempt = attempts.find((item) => item.id === params.id)!;
      return HttpResponse.json({ ...receipt, id: params.id, status: attempt.status, name: 'demo-' + attempt.key });
    }),
  );
  const { user } = renderPanel();
  const trigger = await screen.findByRole('button', { name: 'Operations, 1 active, 1 failed, 1 unconfirmed' });
  await user.click(trigger);
  const region = within(await screen.findByRole('region', { name: 'Operations' }));
  expect(region.getByText('1 unconfirmed')).toBeVisible();
  expect(region.getByText('1 failed')).toBeVisible();
  expect(region.getByRole('heading', { name: 'Completed (1)' })).toBeVisible();
  expect(region.getAllByRole('button', { name: /^Pull image/ }).at(-1)).toHaveAccessibleName('Pull image · demo-0');
  expect(region.getByText('demo-0')).toBeVisible();
  await user.click(region.getByRole('button', { name: 'Pin Pull image · demo-1' }));
  await user.click(region.getByRole('button', { name: 'Pin Pull image · demo-3' }));
  expect(region.getByRole('button', { name: 'Pin Pull image · demo-2' })).toBeDisabled();
  await user.keyboard('{Escape}');
  const pinned = within(await screen.findByLabelText('Pinned operations'));
  expect(pinned.getAllByRole('button', { name: /^Unpin/ })).toHaveLength(2);
  await user.click(pinned.getByRole('button', { name: 'Unpin Pull image · demo-3' }));
  expect(pinned.getByRole('button', { name: 'Pull image · demo-1' })).toHaveAccessibleDescription(/Failed.*Local/);
  expect(
    loadRows(actor)
      .filter((item) => item.pinned)
      .map((item) => item.id),
  ).toEqual([attempts[1].id]);
  expect(loadRows(actor)).toHaveLength(4);
});

it('preserves the release reference when a completed rollback has no saved output or activity', async () => {
  const operation = 'stack-' + platformId + '-43';
  saveRows(actor, [{ ...row, kind: 'stackRollback', id: operation }]);
  server.use(
    http.get(api + '/operations/:id', () =>
      HttpResponse.json({
        ...receipt,
        id: operation,
        kind: 'Rollback',
        name: 'storefront',
        status: 'Succeeded',
        releaseId: platformId,
        finishedAt: receipt.startedAt,
      }),
    ),
    http.get(api + '/operations/:id/logs', () => HttpResponse.json({ id: operation, entries: [], hasMore: false })),
  );
  const { user } = renderPanel();
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  await user.click(await screen.findByRole('button', { name: 'Roll back Stack · storefront' }));
  expect(await screen.findByText('No saved output for this operation.')).toBeVisible();
  expect(screen.getByText('Release ' + platformId)).toBeVisible();
  expect(screen.queryByRole('navigation', { name: 'Rollback stages' })).toBeNull();
  expect(screen.getByText('Roll back Stack')).toBeVisible();
  expect(screen.getByRole('button', { name: 'Copy operation link' })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'View activity' })).toBeNull();
});

it('opens saved Stack output first, loads earlier entries on demand and keeps activity secondary', async () => {
  const operation = 'stack-' + platformId + '-42';
  saveRows(actor, [{ ...row, kind: 'stack', id: operation }]);
  const activity = vi.fn(() => new HttpResponse(null, { status: 404 }));
  const output = vi.fn(({ request }: { request: Request }) => {
    const before = new URL(request.url).searchParams.get('before');
    if (before) expect(before).toBe('2');
    return HttpResponse.json({
      id: operation,
      hasMore: !before,
      entries: [
        {
          createdAt: receipt.startedAt,
          sequence: before ? 1 : 2,
          message: before ? 'Resolving variables' : 'Starting service',
          severity: 'info',
          stage: before ? 'prepare' : 'apply',
        },
      ],
    });
  });
  server.use(
    http.get(api + '/operations/:id', () =>
      HttpResponse.json({
        ...receipt,
        id: operation,
        kind: 'Stack',
        name: 'storefront',
        activityId: platformId,
        finishedAt: receipt.startedAt,
        status: 'Succeeded',
      }),
    ),
    http.get(api + '/operations/:id/logs', output),
    http.get(api + '/activities/:id', activity),
  );
  const { user } = renderPanel();
  await user.click(await screen.findByRole('button', { name: 'Operations, 0 active, 0 failed' }));
  expect(output).not.toHaveBeenCalled();
  await user.click(await screen.findByRole('button', { name: 'Deploy Stack · storefront' }));
  expect(await screen.findByText('Starting service')).toBeVisible();
  expect(screen.queryByRole('navigation', { name: 'Stack stages' })).toBeNull();
  expect(screen.getByText('Succeeded')).toBeVisible();
  const copy = screen.getByRole('button', { name: 'Copy operation link' });
  const view = screen.getByRole('button', { name: 'View activity' });
  expect(copy.closest('[data-slot="sheet-header"]')).toContainElement(view);
  expect(copy.parentElement).toBe(view.parentElement);
  expect(view.querySelector('svg')).toBeInTheDocument();
  await user.click(copy);
  expect(await navigator.clipboard.readText()).toBe(
    window.location.origin + '/activities?view=operations&operation=' + operation,
  );
  expect(await screen.findByRole('button', { name: 'operation link copied' })).toBeVisible();
  await user.click(await screen.findByRole('button', { name: 'Load earlier' }));
  expect(await screen.findByText('Resolving variables')).toBeVisible();
  expect(screen.getByText('Starting service')).toBeVisible();
  await user.click(screen.getByRole('button', { name: 'Search logs' }));
  await user.type(await screen.findByRole('textbox', { name: 'Search logs' }), 'variables');
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('textbox', { name: 'Search logs' })).toBeNull();
  expect(screen.getByRole('dialog')).toBeVisible();
  expect(activity).not.toHaveBeenCalled();
  await user.click(view);
  await waitFor(() => expect(activity).toHaveBeenCalled());
  expect(screen.getByRole('dialog')).toHaveClass('top-0');
  await user.click(screen.getByRole('button', { name: 'Back to logs' }));
  expect(screen.getByRole('dialog')).toHaveClass('top-0');
  expect(await screen.findByText('Resolving variables')).toBeVisible();
  expect(sessionStorage.getItem(operationsKey)).not.toContain('Starting service');
});

it('merges ordered realtime log snapshots only while reading the matching operation', async () => {
  saveRows(actor, [row]);
  let fake!: FakeRealtimeConnection;
  const entry = {
    createdAt: receipt.startedAt,
    sequence: 1,
    severity: 'info',
    message: 'Pulling image',
    stage: 'pull',
  };
  const output = vi.fn(() => HttpResponse.json({ id, hasMore: false, entries: [entry] }));
  server.use(
    http.get(api + '/operations/:id', () => HttpResponse.json(receipt)),
    http.get(api + '/operations/:id/logs', output),
  );
  const { user, queryClient } = renderPanel(() => (fake = new FakeRealtimeConnection()));
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  expect(fake.listenerCount('OperationLogsUpdated')).toBe(0);
  await user.click(await screen.findByRole('button', { name: 'Pull image · private/demo' }));
  await waitFor(() => expect(fake.listenerCount('OperationLogsUpdated')).toBe(1));
  await waitFor(() =>
    expect(queryClient.getQueryData(['getOperationLogs', { id }])).toMatchObject({ data: { entries: [entry] } }),
  );
  const reads = output.mock.calls.length;
  const second = { ...entry, sequence: 2, message: 'Extracting layers' };
  act(() => {
    fake.emit('OperationLogsUpdated', { id: 'wrong', entries: [{ ...entry, message: 'private' }] });
    fake.emit('OperationLogsUpdated', { id, hasMore: false, entries: [entry, second] });
    fake.emit('OperationLogsUpdated', { id, hasMore: false, entries: [entry] });
  });
  await waitFor(() =>
    expect(queryClient.getQueryData(['getOperationLogs', { id }])).toMatchObject({
      data: { entries: [entry, second] },
    }),
  );
  expect(output).toHaveBeenCalledTimes(reads);
  await user.click(screen.getByRole('button', { name: 'Minimize operation' }));
  await waitFor(() => expect(fake.listenerCount('OperationLogsUpdated')).toBe(0));
});

it('evicts the attempt when the log read loses authorization', async () => {
  saveRows(actor, [row]);
  server.use(
    http.get(api + '/operations/:id', () => HttpResponse.json(receipt)),
    http.get(api + '/operations/:id/logs', () => new HttpResponse(null, { status: 403 })),
  );
  const { user, queryClient } = renderPanel();
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  await user.click(await screen.findByRole('button', { name: 'Pull image · private/demo' }));
  await waitFor(() => expect(loadRows(actor)).toEqual([]));
  expect(queryClient.getQueryData(['getOperationLogs', { id }])).toBeUndefined();
  expect(screen.queryByText(/private\/demo/)).toBeNull();
});

it('keeps already-loaded earlier log rows on a disconnected fallback tick', async () => {
  saveRows(actor, [row]);
  const entries = Array.from({ length: 65 }, (_, index) => ({
    sequence: index + 1,
    createdAt: receipt.startedAt,
    message: 'Log ' + (index + 1),
    severity: 'info',
  }));
  const output = vi.fn(({ request }: { request: Request }) => {
    const earlier = new URL(request.url).searchParams.has('before');
    return HttpResponse.json({ id, hasMore: !earlier, entries: earlier ? entries.slice(0, 1) : entries.slice(1) });
  });
  server.use(
    http.get(api + '/operations/:id', () => HttpResponse.json(receipt)),
    http.get(api + '/operations/:id/logs', output),
  );
  const { user, queryClient } = renderPanel();
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  await user.click(await screen.findByRole('button', { name: 'Pull image · private/demo' }));
  await user.click(await screen.findByRole('button', { name: 'Load earlier' }));
  const count = () =>
    queryClient.getQueryData<{ data: OperationLogPage }>(['getOperationLogs', { id }])?.data.entries.length;
  await waitFor(() => expect(count()).toBe(65));
  const reads = output.mock.calls.length;
  act(() => window.dispatchEvent(new Event('online')));
  await waitFor(() => expect(output.mock.calls.length).toBeGreaterThan(reads));
  await waitFor(() => expect(queryClient.isFetching()).toBe(0));
  expect(count()).toBe(65);
});

it('follows still-running receipt after a Deployment stream reports pending recovery', async () => {
  let fake!: FakeRealtimeConnection;
  const attempt = { ...receipt, kind: 'Deployment', name: 'storefront', id: 'deployment-' + platformId + '-42' };
  const read = vi.fn(() => HttpResponse.json(attempt));
  server.use(
    http.post(api + '/deployments/apply', () =>
      HttpResponse.json(
        [
          {
            errorMessage:
              'Container is running, but saving the deployment result failed. Recovery will check the running container.',
          },
        ],
        { headers: { 'x-citadel-operation-id': attempt.id } },
      ),
    ),
    http.get(api + '/operations/:id', read),
    http.get(api + '/operations/:id/logs', () => HttpResponse.json({ id: attempt.id, entries: [], hasMore: false })),
  );
  const { user, queryClient } = renderPanel(() => (fake = new FakeRealtimeConnection()));
  await user.click(screen.getByText('Start deployment'));
  await waitFor(() =>
    expect(queryClient.getQueryData(['getOperationReceipt', { id: attempt.id }])).toMatchObject({
      data: { status: 'Running' },
    }),
  );
  await user.click(await screen.findByRole('button', { name: 'Close' }));
  await waitFor(() => expect(queryClient.isFetching()).toBe(0));
  await waitFor(() => expect(fake.listenerCount('OperationReceiptUpdated')).toBe(1));
  act(() =>
    fake.emit('OperationReceiptUpdated', { ...attempt, status: 'Succeeded', finishedAt: new Date().toISOString() }),
  );
  await screen.findByRole('button', { name: 'Operations, 0 active, 0 failed' });
});

it('fetches the terminal log entry that is committed after the final receipt', async () => {
  saveRows(actor, [row]);
  let done = false;
  let committed = false;
  const output = vi.fn(() =>
    HttpResponse.json({
      id,
      hasMore: false,
      entries: [
        { createdAt: receipt.startedAt, sequence: 1, severity: 'info', message: 'Pulling image' },
        ...(committed
          ? [
              {
                createdAt: receipt.startedAt,
                sequence: 2,
                kind: 'terminal',
                severity: 'success',
                message: 'Image registered.',
              },
            ]
          : []),
      ],
    }),
  );
  server.use(
    http.get(api + '/operations/:id', () =>
      HttpResponse.json(done ? { ...receipt, status: 'Succeeded', finishedAt: new Date().toISOString() } : receipt),
    ),
    http.get(api + '/operations/:id/logs', output),
  );
  const { user, queryClient } = renderPanel();
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  await user.click(await screen.findByRole('button', { name: 'Pull image · private/demo' }));
  const count = () =>
    queryClient.getQueryData<{ data: OperationLogPage }>(['getOperationLogs', { id }])?.data.entries.length;
  await waitFor(() => expect(count()).toBe(1));
  done = true;
  act(() => window.dispatchEvent(new Event('online')));
  await screen.findByText('Succeeded');
  await waitFor(() => expect(queryClient.isFetching()).toBe(0));
  committed = true;
  await waitFor(() => expect(count()).toBe(2), { timeout: 3500 });
});

it.each(['Search', 'Download'] as const)('%s fetches all retained logs only on demand', async (action) => {
  const download = vi.spyOn(editor, 'downloadText').mockImplementation(() => {});
  saveRows(actor, [row]);
  const entries = ['Oldest output', 'Latest output'].map((message, i) => ({
    message,
    createdAt: receipt.startedAt,
    sequence: i + 1,
    severity: 'info',
    kind: 'output',
  }));
  const output = vi.fn(({ request }: { request: Request }) => {
    const all = new URL(request.url).searchParams.get('all') === 'true';
    return HttpResponse.json({ id, hasMore: !all, entries: all ? entries : entries.slice(1) });
  });
  server.use(
    http.get(api + '/operations/:id', () => HttpResponse.json(receipt)),
    http.get(api + '/operations/:id/logs', output),
  );
  const { user } = renderPanel();
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  await user.click(await screen.findByRole('button', { name: 'Pull image · private/demo' }));
  await within(await screen.findByRole('region', { name: 'Operation logs' })).findByText('Latest output');
  expect(screen.queryByText('Oldest output')).toBeNull();
  await user.click(await screen.findByRole('button', { name: action + ' logs' }));
  if (action === 'Search') {
    await user.type(await screen.findByRole('textbox', { name: 'Search logs' }), 'Oldest');
    await screen.findByText('1 of 1');
  } else {
    await waitFor(() =>
      expect(download).toHaveBeenCalledWith(
        'operation.log',
        expect.stringMatching(/Oldest output[\s\S]*Latest output/),
      ),
    );
  }
  expect(screen.queryByRole('button', { name: 'Load earlier' })).toBeNull();
  download.mockRestore();
});

it('separates saved policy findings and intermediate errors from the final diagnostic', async () => {
  const key = 'deployment-' + platformId + '-42';
  saveRows(actor, [{ ...row, id: key, kind: 'deploy' }]);
  const entries = [
    {
      sequence: 1,
      createdAt: receipt.startedAt,
      message: 'Use a read-only filesystem',
      severity: 'warning',
      kind: 'policy',
      stage: 'configure',
    },
    {
      sequence: 2,
      createdAt: receipt.startedAt,
      message: 'Transient issue',
      severity: 'error',
      kind: 'output',
      stage: 'apply',
    },
    {
      sequence: 3,
      createdAt: receipt.startedAt,
      message: 'Container failed to start',
      severity: 'error',
      kind: 'terminal',
      stage: 'apply',
      truncated: true,
    },
  ];
  server.use(
    http.get(api + '/operations/:id', () =>
      HttpResponse.json({
        ...receipt,
        id: key,
        name: 'storefront',
        kind: 'Deployment',
        status: 'Failed',
        finishedAt: receipt.startedAt,
      }),
    ),
    http.get(api + '/operations/:id/logs', () => HttpResponse.json({ id: key, hasMore: false, entries })),
  );
  const { user } = renderPanel();
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  await user.click(await screen.findByRole('button', { name: 'Apply Deployment · storefront' }));
  await screen.findByText('1 policy finding');
  expect(screen.getByRole('alert')).toHaveTextContent('Container failed to start');
  expect(screen.getByText(/Logs truncated/)).toBeVisible();
  expect(screen.queryByRole('navigation', { name: 'Deployment stages' })).toBeNull();
  expect(screen.getByText('Failed')).toBeVisible();
});

it('distinguishes expiry from an empty receipt', async () => {
  saveRows(actor, [row]);
  server.use(
    http.get(api + '/operations/:id', () =>
      HttpResponse.json({ ...receipt, status: 'Succeeded', finishedAt: receipt.startedAt }),
    ),
    http.get(api + '/operations/:id/logs', () => HttpResponse.json({ id, expired: true, entries: [], hasMore: false })),
  );
  const { user } = renderPanel();
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  await user.click(await screen.findByRole('button', { name: 'Pull image · private/demo' }));
  expect(await screen.findByText('Logs expired after 30 days.')).toBeVisible();
});

it('switches a long stream to retained output without replaying the mutation', async () => {
  const key = 'deployment-' + platformId + '-55';
  const deploy = vi.fn(() =>
    HttpResponse.json(
      [
        ...Array.from({ length: 2005 }, (_, i) => ({ progressMessage: 'stream ' + i })),
        { status: 'Completed', progressMessage: 'Done' },
      ],
      { headers: { 'x-citadel-operation-id': key } },
    ),
  );
  server.use(
    http.post(api + '/deployments/apply', deploy),
    http.get(api + '/operations/:id', () =>
      HttpResponse.json({
        ...receipt,
        id: key,
        name: 'storefront',
        kind: 'Deployment',
        status: 'Succeeded',
        finishedAt: receipt.startedAt,
      }),
    ),
    http.get(api + '/operations/:id/logs', () =>
      HttpResponse.json({
        id: key,
        hasMore: false,
        entries: [
          {
            sequence: 1,
            kind: 'output',
            message: 'Earlier retained message',
            severity: 'info',
            createdAt: receipt.startedAt,
          },
          { sequence: 2, kind: 'terminal', message: 'Done', severity: 'success', createdAt: receipt.startedAt },
        ],
      }),
    ),
  );
  const { user } = renderPanel();
  await user.click(screen.getByText('Start deployment'));
  expect(await screen.findByText('Earlier retained message')).toBeVisible();
  expect(deploy).toHaveBeenCalledOnce();
});

it('fills a missed realtime page without discarding the history before the gap', async () => {
  saveRows(actor, [row]);
  let fake!: FakeRealtimeConnection;
  const entries = Array.from({ length: 68 }, (_, i) => ({
    sequence: i + 1,
    message: 'row ' + (i + 1),
    severity: 'info',
    kind: 'output',
    createdAt: receipt.startedAt,
  }));
  const full = vi.fn(() => HttpResponse.json({ id, hasMore: false, entries }));
  server.use(
    http.get(api + '/operations/:id', () => HttpResponse.json(receipt)),
    http.get(api + '/operations/:id/logs', ({ request }) =>
      new URL(request.url).searchParams.has('all')
        ? full()
        : HttpResponse.json({ id, hasMore: false, entries: entries.slice(0, 2) }),
    ),
  );
  const { user, queryClient } = renderPanel(() => (fake = new FakeRealtimeConnection()));
  await user.click(await screen.findByRole('button', { name: /Operations,/ }));
  await user.click(await screen.findByRole('button', { name: 'Pull image · private/demo' }));
  const logs = () => queryClient.getQueryData<{ data: OperationLogPage }>(['getOperationLogs', { id }])?.data.entries;
  await waitFor(() => expect(logs()).toHaveLength(2));
  act(() => fake.emit('OperationLogsUpdated', { id, hasMore: true, entries: entries.slice(4) }));
  await waitFor(() => expect(logs()).toEqual(entries));
  expect(full).toHaveBeenCalledOnce();
});

it('restores a minimized workflow by reference, follows its result and drops it on access loss', async () => {
  const startedAt = new Date().toISOString();
  const running = {
    id: platformId,
    status: 'Running',
    step: 'Delay',
    cursor: 0,
    startedAt,
    snapshotIds: [],
    cancelRequested: false,
    definition: { id: platformId, name: 'Private workflow', nodes: [{ kind: 'Delay', seconds: 10 }], version: 1 },
    steps: [{ id: 'delay', status: 'Running', startedAt }],
  };
  let revoked = false;
  const cancel = vi.fn();
  server.use(
    http.get(api + '/workflows/definitions/:id', () => HttpResponse.json(running.definition)),
    http.get(api + '/workflows/runs', ({ request }) => {
      expect(new URL(request.url).searchParams.get('runId')).toBe(platformId);
      return HttpResponse.json(revoked ? [] : [running]);
    }),
    http.post(api + '/workflows/runs/:id/cancel', () => {
      cancel();
      return HttpResponse.json({ ...running, cancelRequested: true });
    }),
  );
  let fake!: FakeRealtimeConnection;
  const first = renderPanel(() => (fake = new FakeRealtimeConnection()));
  await first.user.click(screen.getByText('Start workflow'));
  expect(await screen.findByRole('button', { name: 'Copy run link' })).toBeVisible();
  expect(screen.getByRole('dialog')).toHaveClass('top-0');
  await first.user.click(screen.getByRole('button', { name: 'Maximize run' }));
  expect(screen.getByRole('dialog')).toHaveClass('h-dvh');
  await first.user.click(screen.getByRole('button', { name: 'Restore sheet size' }));
  await first.user.click(screen.getByRole('button', { name: 'Minimize operation' }));
  await screen.findByLabelText('Minimized operations');
  expect(sessionStorage.getItem(operationsKey)).not.toContain('Private workflow');
  expect(loadRows(actor)[0]).toMatchObject({ kind: 'workflow', minimized: true, id: platformId });
  first.unmount();
  const viewing = renderPanel(() => (fake = new FakeRealtimeConnection()), '/workflows?run=' + platformId + '&step=1');
  await viewing.user.click(screen.getByRole('button', { name: /Operations/ }));
  expect(await screen.findByText('Private workflow')).toBeVisible();
  await viewing.user.keyboard('{Escape}');
  await waitFor(() => expect(screen.queryByText('Private workflow')).not.toBeInTheDocument());
  expect(screen.queryByLabelText('Minimized operations')).not.toBeInTheDocument();
  expect(loadRows(actor)[0].minimized).toBe(true);
  viewing.unmount();
  const second = renderPanel(() => (fake = new FakeRealtimeConnection()), '/workflows?run=another-run');
  await second.user.click(await screen.findByRole('button', { name: 'Restore Run workflow · Private workflow' }));
  await screen.findByRole('button', { name: 'Cancel run' });
  await waitFor(() => expect(fake.listenerCount('WorkflowRunUpdated')).toBe(1));
  expect(screen.getByRole('dialog')).toHaveClass('top-0');
  act(() =>
    fake.emit('WorkflowRunUpdated', {
      ...running,
      status: 'Failed',
      finishedAt: startedAt,
      reason: 'Stopped before dispatch.',
      steps: [{ id: 'delay', status: 'Failed', reason: 'Stopped before dispatch.', startedAt, finishedAt: startedAt }],
    }),
  );
  expect(await screen.findByText('Stopped before dispatch.')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Cancel run' })).toBeNull();
  revoked = true;
  act(() => fake.emit('WorkflowRunsChanged', 'WorkflowRun'));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(cancel).not.toHaveBeenCalled();
});

it('inspects a past workflow in place without replacing an unsaved draft or starting another run', async () => {
  const startedAt = new Date().toISOString();
  const definition = { id: platformId, name: 'Saved workflow', version: 1, nodes: [{ kind: 'Delay', seconds: 10 }] };
  const started = vi.fn();
  server.use(
    http.post(api + '/workflows/runs', () => {
      started();
      return new HttpResponse(null, { status: 409 });
    }),
    http.get(api + '/workflows/definitions/:id', () => HttpResponse.json(definition)),
    http.get(api + '/workflows/runs', () =>
      HttpResponse.json([
        {
          id: platformId,
          definition,
          startedAt,
          finishedAt: startedAt,
          step: 'Delay',
          status: 'Succeeded',
          snapshotIds: [],
          cancelRequested: false,
          steps: [{ id: 'delay', status: 'Succeeded', startedAt, finishedAt: startedAt }],
        },
      ]),
    ),
  );
  const { user } = renderPanel(() => new FakeRealtimeConnection(), '/workflows/edit/' + platformId + '/#config');
  const draft = screen.getByRole('textbox', { name: 'Draft description' });
  await user.type(draft, 'Unsaved');
  const link = screen.getByRole('link', { name: 'Past run' });
  expect(link).toHaveAttribute('href', '/workflows?run=' + platformId);
  await user.click(link);
  expect(await screen.findByRole('tab', { name: 'Execution' })).toHaveAttribute('aria-selected', 'true');
  expect(screen.getByRole('dialog')).toHaveClass('top-0');
  await user.click(screen.getByRole('button', { name: 'Close' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(screen.getByRole('textbox', { name: 'Draft description' })).toBe(draft);
  expect(draft).toHaveValue('Unsaved');
  expect(started).not.toHaveBeenCalled();
});
