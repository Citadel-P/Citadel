import { screen, within } from '@testing-library/react';
import { Route, Routes } from 'react-router';
import { renderCitadel } from '@/test/render-citadel';
import { ResourceInfoView } from '@/pages/resource-info';
import type { NetworkView } from '@/api/generated/api.types';
import { NetworkInfoComponents } from '.';

describe('network details', () => {
  it('shows driver options even when the network has no attached containers', () => {
    const resource: NetworkView = {
      id: 'network-id',
      capabilities: null,
      inUse: false,
      isStale: false,
      nodeHostname: null,
      staleReason: null,
      name: 'empty-network',
      driver: 'bridge',
      scope: 'local',
      attachable: false,
      internal: false,
      ingress: false,
      containers: {},
      options: { 'com.docker.network.driver.mtu': '1450' },
      labels: {},
      ipam: null,
      created: '2026-09-27T00:00:00Z',
      enableIPv4: true,
      enableIPv6: false,
      configOnly: false,
      configFrom: null,
      peers: [],
      isSystem: false,
      dockerNodeId: null,
    };

    renderCitadel(
      <Routes>
        <Route
          path="/platforms/:platformId/networks/:resourceId"
          element={
            <ResourceInfoView
              Components={{
                ...NetworkInfoComponents,
                Header: { ...NetworkInfoComponents.Header, ActionButtons: () => null },
                useData: () => ({ resource, isLoading: false }),
              }}
              type="Network"
              showHeaderId={false}
            />
          }
        />
      </Routes>,
      { route: '/platforms/platform-a/networks/network-id#inspect' },
    );

    expect(screen.queryByRole('tablist')).not.toBeInTheDocument();
    const attachments = screen.getByRole('heading', { name: 'Visible attachments (0)' }).closest('section')!;
    expect(within(attachments).getByRole('button', { name: 'View connections' })).toBeVisible();

    expect(screen.getByRole('heading', { name: 'Driver options' })).toBeVisible();
    expect(screen.getByText('com.docker.network.driver.mtu')).toBeVisible();
    expect(screen.getByText('1450')).toBeVisible();
    expect(screen.getByText('No visible attachments were returned.')).toBeVisible();
    expect(screen.queryByRole('heading', { name: 'IP address management' })).not.toBeInTheDocument();
  });
});
