import { act, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { useConfigsGroup, useConfigInfoGroup } from '../configs/hooks/useConfigsGroup';
import { useSecretsGroup, useSecretInfoGroup } from '../secrets/hooks/useSecretsGroup';
import { ConfigGroupActions } from '../configs/actions';
import { SecretGroupActions } from '../secrets/actions';

vi.mock('@/lib/context/app-context', async (original) => ({
  ...(await original<typeof import('@/lib/context/app-context')>()),
  usePlatformContext: () => ({ currentPlatform: { id: 'p' } }),
}));

function Configs() {
  const { items } = useConfigsGroup('p');
  const { resource } = useConfigInfoGroup('p', 'a');
  const Delete = ConfigGroupActions.delete;
  return items.length ? (
    <>
      <Delete resources={items} />
      <span>Detail write: {String(resource?.capabilities?.canWrite)}</span>
    </>
  ) : null;
}
function Secrets() {
  const { items } = useSecretsGroup('p');
  const { resource } = useSecretInfoGroup('p', 'a');
  const Delete = SecretGroupActions.delete;
  return items.length ? (
    <>
      <Delete resources={items} />
      <span>Detail write: {String(resource?.capabilities?.canWrite)}</span>
    </>
  ) : null;
}

it.each(['configs', 'secrets'])('respects actor permissions when a %s snapshot beats HTTP', async (kind) => {
  const fake = new FakeRealtimeConnection();
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  const item = { id: 'a', name: 'test', inUse: false, isStale: false, capabilities: null };
  server.use(
    http.get('http://localhost/api/v1/platforms/p/swarm/' + kind + '/a', async () => {
      await gate;
      return HttpResponse.json({ ...item, capabilities: { canWrite: true } });
    }),
    http.get('http://localhost/api/v1/platforms/p/swarm/' + kind, async () => {
      await gate;
      return HttpResponse.json({ items: [], capabilities: { canWrite: true } });
    }),
  );
  const { queryClient } = renderCitadel(kind === 'configs' ? <Configs /> : <Secrets />, {
    groups: { connectionFactory: () => fake.asRealtimeConnection(), startConnection: (c) => c.start() },
  });
  await waitFor(() => expect(fake.listenerCount('SwarmInventoryUpdated')).toBe(2));
  const emit = (canWrite: boolean) =>
    fake.emit('SwarmInventoryUpdated', {
      platformId: 'p',
      overview: { capabilities: { canWrite, canRead: true, canExecute: false } },
      [kind]: { items: [item] },
    });
  await act(async () => {
    emit(false);
    release();
    await gate;
  });
  expect(await screen.findByRole('button', { name: 'Delete' })).toBeDisabled();
  expect(await screen.findByText('Detail write: false')).toBeVisible();
  const key = [kind === 'configs' ? 'listSwarmConfigs' : 'listSwarmSecrets', { platformId: 'p' }];
  expect(queryClient.getQueryData(key)).toMatchObject({ data: { capabilities: { canWrite: false } } });
  act(() => emit(true));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Delete' })).toBeEnabled());
  expect(await screen.findByText('Detail write: true')).toBeVisible();
  act(() => emit(false));
  await waitFor(() => expect(screen.getByRole('button', { name: 'Delete' })).toBeDisabled());
});
