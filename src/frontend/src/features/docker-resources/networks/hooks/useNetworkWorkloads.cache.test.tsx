import { screen } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { useNetworkWorkloads } from './useNetworkWorkloads';

vi.mock('@/features/platforms/hooks/useDockerDaemonGroup', () => ({ useDockerDaemonGroup: () => {} }));

function Explorer({ picker }: { picker: boolean }) {
  const { networking, catalog } = useNetworkWorkloads('p', picker ? undefined : 'c', picker);
  return (
    <span>{picker ? catalog.data?.data.containers[0].containerName : networking.data?.data.endpoints[0].name}</span>
  );
}

it.each([false, true])('reopens the requested explorer with current data (picker %s)', async (picker) => {
  let name = 'before';
  const reads = vi.fn();
  server.use(
    http.get('http://localhost/api/v1/containers/c/networking', () => {
      reads('endpoint');
      return HttpResponse.json({ endpoints: [{ name }] });
    }),
    http.get('http://localhost/api/v1/platforms/p/network-containers', () => {
      reads('picker');
      return HttpResponse.json({ containers: [{ containerName: name }] });
    }),
  );
  const { rerender } = renderCitadel(<Explorer picker={picker} />);
  await screen.findByText('before');
  rerender(<div />);
  name = 'after';
  rerender(<Explorer picker={picker} />);
  expect(screen.queryByText('before')).not.toBeInTheDocument();
  expect(await screen.findByText('after')).toBeVisible();
  const target = picker ? 'picker' : 'endpoint';
  expect(reads.mock.calls).toEqual([[target], [target]]);
});
