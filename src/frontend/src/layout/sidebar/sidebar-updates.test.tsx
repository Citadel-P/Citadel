import { act, screen } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { resourceQueryKey } from '@/api/dispatch';
import { SidebarProvider } from '@/components/ui/sidebar';
import { useRead } from '@/lib/hooks';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { SidebarUtilities } from './sidebar-utilities';

function Shell({ open }: { open: boolean }) {
  useRead('getApplicationInfo', undefined, { staleTime: Infinity });
  return (
    <SidebarProvider defaultOpen={open}>
      <SidebarUtilities />
    </SidebarProvider>
  );
}

it.each([true, false])('shows Agent updates without starting any live inspections (expanded: %s)', async (open) => {
  const realtime = new FakeRealtimeConnection();
  let count = 1;
  const summary = vi.fn(() => HttpResponse.json({ availableAgentUpdates: count }));
  const inspection = vi.fn(() => HttpResponse.json({ targets: [] }));
  server.use(
    http.get('*/api/v1/profile', () => HttpResponse.json({ authorization: { isAdministrator: true } })),
    http.get('*/api/v1/application/info', summary),
    http.get('*/api/v1/updates', inspection),
    http.get('*/api/v1/updates/agents', inspection),
  );
  const { user, queryClient } = renderCitadel(<Shell open={open} />, {
    groups: { connectionFactory: () => realtime, startConnection: (connection) => connection.start() },
  });

  const admin = await screen.findByRole('button', { name: 'Administration, Updates available for 1 Agent' });
  await user.hover(admin);
  expect(await screen.findByRole('tooltip')).toHaveTextContent('Updates available for 1 Agent');
  await user.click(admin);
  expect(screen.getByRole('menuitem', { name: /Updates available for 1 Agent/ })).toHaveAttribute('href', '/updates');
  await user.keyboard('{Escape}');
  expect(summary).toHaveBeenCalledOnce();

  act(() => {
    queryClient.setQueryData(resourceQueryKey('getAgentUpdates'), {
      data: {
        targets: ['Current', 'Offline', 'ManualRequired', 'Unknown', 'Incompatible'].map((status) => ({ status })),
      },
    });
  });
  await screen.findByRole('button', { name: 'Administration' });

  count = 2;
  act(() => realtime.emit('ApplicationInfoChanged'));
  await screen.findByRole('button', { name: 'Administration, Updates available for 2 Agents' });
  count = 0;
  act(() => realtime.emit('ApplicationInfoChanged'));
  await screen.findByRole('button', { name: 'Administration' });
  expect(inspection).not.toHaveBeenCalled();
});

it('combines available components and clears the dot when live status is current', async () => {
  server.use(
    http.get('*/api/v1/profile', () => HttpResponse.json({ authorization: { isAdministrator: true } })),
    http.get('*/api/v1/application/info', () =>
      HttpResponse.json({
        availableUpdate: { version: '1.1.0' },
        availableDatabaseUpdate: '19.1',
        availableAgentUpdates: 2,
      }),
    ),
  );
  const { queryClient } = renderCitadel(<Shell open />);
  await screen.findByRole('button', {
    name: 'Administration, Updates available for Citadel Core, PostgreSQL, and 2 Agents',
  });
  act(() => {
    queryClient.setQueryData(resourceQueryKey('getAgentUpdates'), { data: { targets: [] } });
    queryClient.setQueryData(resourceQueryKey('getInstanceUpdates'), {
      data: { databaseManaged: true, databaseAvailable: '19.1' },
    });
  });
  await screen.findByRole('button', { name: 'Administration, Updates available for PostgreSQL' });
  act(() => {
    queryClient.setQueryData(resourceQueryKey('getInstanceUpdates'), { data: { databaseManaged: false } });
  });
  await screen.findByRole('button', { name: 'Administration' });
});
