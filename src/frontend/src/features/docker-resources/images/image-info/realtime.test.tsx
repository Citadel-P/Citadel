import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { ImageUsage } from '../image-usage';
import { ImageInfoComponents } from './index';
import type { RealtimeConnection } from '@/lib/realtime-connection';
import type { useRealtimeGroup } from '@/hooks/useRealtimeGroup';

vi.mock('@/lib/context/app-context', () => ({ usePlatformContext: () => ({ currentPlatform: { id: 'platform-1' } }) }));
vi.mock('@/features/platforms/hooks/useDockerDaemonGroup', () => ({ useDockerDaemonGroup: () => {} }));

const realtime = vi.hoisted(() => ({ options: undefined as Parameters<typeof useRealtimeGroup>[0] | undefined }));
vi.mock('@/hooks/useRealtimeGroup', () => ({
  useRealtimeGroup: (options: Parameters<typeof useRealtimeGroup>[0]) => {
    realtime.options = options;
  },
}));

it('reloads image inspection when a scheduled check or pull invalidates images', async () => {
  let status = 'UpdateAvailable';
  const requests = vi.fn();
  server.use(
    http.get('http://localhost/api/v1/images/platform-1/image-1', () => {
      requests();
      return HttpResponse.json({ id: 'image-1', updates: [{ reference: 'nginx:17', status }] });
    }),
  );
  function Inspection() {
    const useImage = ImageInfoComponents.useData;
    const { resource } = useImage('platform-1', 'image-1');
    return <span>{resource?.updates?.[0]?.status ?? 'Loading'}</span>;
  }
  renderCitadel(<Inspection />);
  expect(await screen.findByText('UpdateAvailable')).toBeVisible();
  expect(realtime.options?.groupName).toBe('images:platform-1');
  const on = vi.fn();
  const off = vi.fn();
  const connection = { on, off } as unknown as RealtimeConnection;
  realtime.options!.setupEventListeners(connection);
  const [event, refresh] = on.mock.calls[0];
  expect(event).toBe('ImagesInfoUpdated');
  status = 'UpToDate';
  await act(async () => refresh({ platformId: 'platform-1' }));
  expect(await screen.findByText('UpToDate')).toBeVisible();
  await waitFor(() => expect(requests).toHaveBeenCalledTimes(2));
  realtime.options!.removeEventListeners!(connection);
  expect(off).toHaveBeenCalledWith('ImagesInfoUpdated', refresh);
});

it('updates saved workload names for the inspected image and node only', async () => {
  let name = 'before';
  const requests = vi.fn();
  server.use(
    http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
    http.get('http://localhost/api/v1/images/platform-1/short', () =>
      HttpResponse.json({ id: 'full', dockerNodeId: 'worker' }),
    ),
    http.get('http://localhost/api/v1/images/platform-1/full/usage', ({ request }) => {
      requests(new URL(request.url).searchParams.get('dockerNodeId'));
      return HttpResponse.json({
        entries: [
          {
            workloadKind: 'Stack',
            workloadName: name,
            workloadId: 'stack',
            relationship: 'SavedTag',
            reference: 'nginx:latest',
          },
        ],
        nextOffset: null,
        coverageComplete: true,
      });
    }),
  );
  function Inspection() {
    const useImage = ImageInfoComponents.useData;
    const { resource } = useImage('platform-1', 'short');
    return resource ? <ImageUsage imageId={resource.id} dockerNodeId={resource.dockerNodeId} managedOnly /> : null;
  }
  const { queryClient } = renderCitadel(<Inspection />, { route: '/?dockerNodeId=worker' });
  const workload = await screen.findByRole('link', { name: 'before' });
  expect(workload).toBeVisible();
  workload.focus();
  const sibling = [
    'getImageUsage',
    { platformId: 'platform-1', imageId: 'full', query: { dockerNodeId: 'sibling', offset: 0 } },
  ];
  queryClient.setQueryData(sibling, { data: {} });
  const on = vi.fn();
  realtime.options!.setupEventListeners({ on } as unknown as RealtimeConnection);
  const refresh = on.mock.calls[0][1];
  name = 'after';
  await act(async () => refresh({ platformId: 'other' }));
  expect(requests).toHaveBeenCalledTimes(1);
  await act(async () => refresh({ platformId: 'platform-1' }));
  expect(await screen.findByRole('link', { name: 'after' })).toBeVisible();
  expect(workload).toHaveFocus();
  expect(requests.mock.calls).toEqual([['worker'], ['worker']]);
  expect(queryClient.getQueryState(sibling)?.isInvalidated).toBe(false);
});
