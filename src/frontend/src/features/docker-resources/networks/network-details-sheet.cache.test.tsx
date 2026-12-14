import { MemoryRouter } from 'react-router';
import { QueryClientProvider } from '@tanstack/react-query';
import { render, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { ApiClientContext } from '@/api/api-client-context';
import { createApiClient } from '@/api/api-client-provider';
import type { NetworkView } from '@/api/generated/api.types';
import { createQueryClient } from '@/query-client-wrapper';
import { server } from '@/test/server';
import { NetworkDetailsSheet } from './network-details-sheet';

vi.mock('@/features/platforms/hooks/useDockerDaemonGroup', () => ({ useDockerDaemonGroup: () => {} }));
vi.mock('./map/network-map', () => ({
  default: ({ network }: { network: NetworkView }) => (
    <span>
      {network.usage?.entries.length} · {network.driver}
    </span>
  ),
}));

it('refreshes a reopened inspection only when saved usage differs from the fresh cache', async () => {
  const client = createQueryClient();
  const apiClient = createApiClient('http://localhost');
  const inspect = vi.spyOn(apiClient.api, 'inspectNetwork');
  const initial = {
    id: 'target',
    name: 'backend',
    scope: 'local',
    driver: 'summary',
    canRemoveOrphan: false,
    usage: {
      entries: [{ relationship: 'SavedReference', workloadKind: 'Stack', workloadId: 'owner', reference: 'db' }],
    },
  } as NetworkView;
  const updated = { ...initial, usage: { entries: [], isPartial: true, truncated: false } };
  let current = initial;
  server.use(
    http.get('http://localhost/api/v1/networks/p/target', () =>
      HttpResponse.json({ ...current, driver: 'inspection' }),
    ),
  );
  const open = () =>
    render(
      <QueryClientProvider client={client}>
        <ApiClientContext.Provider value={{ apiClient }}>
          <MemoryRouter>
            <NetworkDetailsSheet network={current} networks={[current]} platformId="p" onClose={vi.fn()} />
          </MemoryRouter>
        </ApiClientContext.Provider>
      </QueryClientProvider>,
    );

  const first = open();
  expect(await screen.findByText('1 · inspection')).toBeVisible();
  first.unmount();

  const unchanged = open();
  expect(screen.getByText('1 · inspection')).toBeVisible();
  expect(inspect).toHaveBeenCalledTimes(1);
  unchanged.unmount();

  current = updated;
  const reopened = open();
  expect(screen.getByText('0 · summary')).toBeVisible();
  await waitFor(() => expect(screen.getByText('0 · inspection')).toBeVisible());
  expect(inspect).toHaveBeenCalledTimes(2);
  reopened.unmount();
  client.clear();
});
