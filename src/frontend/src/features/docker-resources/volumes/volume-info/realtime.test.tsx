import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { VolumeInfoComponents } from './index';

function Inspection() {
  const useVolume = VolumeInfoComponents.useData;
  const { resource } = useVolume('platform', 'data');
  return <span>{resource && String(resource.inUse)}</span>;
}

it.each([undefined, 'worker'])('refreshes only the open volume on node %s and coalesces updates', async (node) => {
  const fake = new FakeRealtimeConnection();
  let inUse = false;
  const reads = vi.fn();
  server.use(
    http.get('http://localhost/api/v1/volumes/platform/data', ({ request }) => {
      reads(new URL(request.url).searchParams.get('dockerNodeId'));
      return HttpResponse.json({ id: 'data', inUse });
    }),
  );
  const { unmount } = renderCitadel(<Inspection />, {
    route: node ? '/?dockerNodeId=worker' : '/',
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  await screen.findByText('false');
  await waitFor(() => expect(fake.listenerCount('VolumesUpdated')).toBe(1));
  const emit = (scope: string, id = 'data', platformId = 'platform') =>
    fake.emit('VolumesUpdated', { platformId, scope, id, volumes: [{ id, dockerNodeId: node, inUse }] });
  vi.useFakeTimers();
  try {
    act(() => {
      emit('all', 'data', 'other');
      emit('one', 'other');
      emit(node ? 'manager' : 'nodes');
      if (node) emit('one');
      vi.advanceTimersByTime(300);
    });
    expect(reads).toHaveBeenCalledTimes(1);
    inUse = true;
    await act(async () => {
      for (let i = 0; i < 5; i++) emit(node ? 'nodes' : 'one');
      await vi.advanceTimersByTimeAsync(300);
    });
    expect(reads.mock.calls).toEqual([[node ?? null], [node ?? null]]);
    expect(screen.getByText('true')).toBeVisible();
    act(() => emit('all'));
    unmount();
    act(() => vi.advanceTimersByTime(300));
    expect(reads).toHaveBeenCalledTimes(2);
  } finally {
    vi.useRealTimers();
  }
});

it('refreshes once after an attachment changes during the initial inspection', async () => {
  const fake = new FakeRealtimeConnection();
  let release!: () => void;
  const initial = new Promise<void>((resolve) => {
    release = resolve;
  });
  let reads = 0;
  server.use(
    http.get('http://localhost/api/v1/volumes/platform/data', async () => {
      const first = ++reads === 1;
      if (first) await initial;
      return HttpResponse.json({ id: 'data', inUse: !first });
    }),
  );
  renderCitadel(<Inspection />, {
    groups: {
      connectionFactory: () => fake.asRealtimeConnection(),
      startConnection: (connection) => connection.start(),
    },
  });
  await waitFor(() => {
    expect(fake.listenerCount('VolumesUpdated')).toBe(1);
    expect(reads).toBe(1);
  });
  const attach = () =>
    fake.emit('VolumesUpdated', {
      platformId: 'platform',
      scope: 'one',
      id: 'data',
      volumes: [{ id: 'data', inUse: true }],
    });
  vi.useFakeTimers();
  try {
    await act(async () => {
      attach();
      await vi.advanceTimersByTimeAsync(300);
      attach();
      await vi.advanceTimersByTimeAsync(300);
    });
    expect(reads).toBe(1);
  } finally {
    vi.useRealTimers();
    release();
  }
  expect(await screen.findByText('true')).toBeVisible();
  expect(reads).toBe(2);
});
