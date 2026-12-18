import { screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { TaskSheet } from './task-sheet';

const mocks = vi.hoisted(() => ({
  payload: { platformId: 'platform-1', sourceImageId: 'source-image', imageTag: 'nginx:17' },
}));
vi.mock('@/lib/atoms', () => ({
  useTaskSheet: () => ({ state: { open: true, task: { kind: 'pull', payload: mocks.payload } }, close: vi.fn() }),
  useResourceFilter: () => [{ item: { id: 'unrelated-registry' } }],
}));
vi.mock('@/lib/context/app-context', () => ({
  usePlatformContext: () => ({ currentPlatform: { id: 'platform-1', capabilities: { canRead: true, canPull: true } } }),
}));
vi.mock('@/lib/monaco', () => ({ MonacoDiff: () => null, MonacoEditor: () => null }));
vi.mock('@/components/custom/log-viewer', () => ({
  LogViewer: ({ logs }: { logs: unknown }) => <pre>{JSON.stringify(logs)}</pre>,
}));
vi.mock('@/components/custom/common', () => ({
  ActorCell: () => null,
  TargetCell: () => null,
  ResourceSelectorField: ({
    id,
    onSelect,
  }: {
    id?: string;
    onSelect: (value: { id: string; name: string }) => void;
  }) => (
    <button
      id={id}
      role="combobox"
      aria-expanded="false"
      aria-controls="mock-options"
      onClick={() => onSelect({ id: 'matching-registry', name: 'Matching Registry' })}>
      Choose Registry
    </button>
  ),
}));

it.each(['access-denied', 'ambiguous'])(
  'does not inherit an unrelated Registry filter and retries %s only after explicit credential selection',
  async (failure) => {
    const requests: unknown[] = [];
    server.use(
      http.post('http://localhost/api/v1/images/pull', async ({ request }) => {
        requests.push(await request.json());
        if (requests.length === 1 && failure === 'ambiguous') {
          return HttpResponse.json(
            { title: 'Conflict', status: 409, detail: 'Multiple authorized Registries match this image.' },
            { status: 409 },
          );
        }
        return HttpResponse.json(
          requests.length === 1
            ? [{ errorMessage: 'Registry access denied. Configure credentials.' }]
            : [{ dockerImageId: 'pulled-image' }],
        );
      }),
    );
    const { user } = renderCitadel(<TaskSheet type="Image" />);
    expect(await screen.findByRole('button', { name: 'Retry pull' })).toBeDisabled();
    expect(screen.getByRole('heading', { name: 'Retry with container registry credentials' })).toBeVisible();
    expect(screen.getByText('Only images published to a container registry can be pulled.')).toBeVisible();
    expect(requests).toEqual([mocks.payload]);
    expect(screen.queryByRole('link', { name: 'Review workload usage' })).not.toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Manage Container Registries' })).toHaveAttribute('href', '/registries');
    await user.click(screen.getByRole('combobox', { name: 'Container Registry' }));
    expect(requests).toHaveLength(1);
    await user.click(screen.getByRole('button', { name: 'Retry pull' }));
    await waitFor(() =>
      expect(requests).toEqual([mocks.payload, { ...mocks.payload, registryId: 'matching-registry' }]),
    );
    await waitFor(() => expect(screen.queryByRole('button', { name: 'Retry pull' })).not.toBeInTheDocument());
    expect(screen.queryByRole('link', { name: 'Review workload usage' })).not.toBeInTheDocument();
  },
);

it('samples measured layers, keeps phase logs compact and waits for the persisted image', async () => {
  let stream!: ReadableStreamDefaultController<Uint8Array>;
  const encoder = new TextEncoder();
  const frames = [
    { id: 'cached', status: 'Already exists' },
    ...[1, 2, 3].map((current) => ({
      id: 'layer1',
      status: 'Downloading',
      progress: { current, total: 4 },
      progressMessage: '[====>]',
    })),
    { id: 'layer2', status: 'Extracting', progress: { current: 12, total: 0 } },
  ];
  const pull = vi.fn(
    () =>
      new HttpResponse(
        new ReadableStream<Uint8Array>({
          start(controller) {
            stream = controller;
            controller.enqueue(encoder.encode(JSON.stringify(frames).slice(0, -1)));
          },
        }),
      ),
  );
  server.use(http.post('http://localhost/api/v1/images/pull', pull));
  const { user } = renderCitadel(<TaskSheet type="Image" />);
  expect(await screen.findByRole('progressbar', { name: 'Downloading · layer1' })).toHaveAttribute(
    'aria-valuenow',
    '75',
  );
  expect(screen.getByRole('progressbar', { name: 'Extracting · layer2' })).not.toHaveAttribute('aria-valuenow');
  const stages = screen.getByRole('navigation', { name: 'Image pull stages' });
  expect(stages.querySelector('[aria-current]')).toHaveTextContent('Pull');
  expect(screen.getByText('1 of 3 known layers ready')).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Cancel' })).not.toBeInTheDocument();
  await user.click(screen.getByRole('button', { name: 'Technical logs' }));
  expect((await screen.findByText(/layer1: Downloading/)).textContent?.match(/layer1: Downloading/g)).toHaveLength(1);
  expect(screen.queryByText(/====>/)).not.toBeInTheDocument();
  stream.enqueue(encoder.encode(',{"id":"layer1","status":"Pull complete"},{"id":"layer2","status":"Pull complete"}'));
  expect(await screen.findByRole('progressbar', { name: 'Finishing image pull' })).toBeVisible();
  stream.enqueue(
    encoder.encode(',{"status":"Registering","progressMessage":"Checking the image in Docker inventory..."}'),
  );
  expect(await screen.findByRole('progressbar', { name: /Checking the image/ })).toBeVisible();
  expect(stages.querySelector('[aria-current]')).toHaveTextContent('Register');
  expect(screen.queryByText(/Image downloaded/)).not.toBeInTheDocument();
  stream.enqueue(encoder.encode(',{"dockerImageId":"image"}]'));
  stream.close();
  expect(await screen.findByText(/Image downloaded/)).toAppearBefore(stages);
  expect(screen.getByRole('button', { name: 'Technical logs' })).toHaveAttribute('aria-expanded', 'true');
  expect(screen.queryByRole('progressbar')).not.toBeInTheDocument();
  expect(pull).toHaveBeenCalledOnce();
});

it('does not report success when the stream ends with only a completed layer', async () => {
  server.use(
    http.post('http://localhost/api/v1/images/pull', () =>
      HttpResponse.json([{ id: 'layer', status: 'Pull complete' }]),
    ),
  );
  renderCitadel(<TaskSheet type="Image" />);
  expect((await screen.findAllByText(/Refresh Images before retrying/))[0]).toBeVisible();
  expect(screen.queryByRole('navigation', { name: 'Image pull stages' })).not.toBeInTheDocument();
  expect(screen.queryByText(/Image downloaded/)).not.toBeInTheDocument();
});
