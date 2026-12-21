import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { Provider, createStore } from 'jotai';
import { MemoryRouter, Route, Routes, useLocation } from 'react-router';
import { NetworkView, PlatformType, NetworkRelationship, NetworkWorkloadKind } from '@/api/generated/api.types';
import { NetworksTable } from './table';
import { NetworkColumnsButton, networkColumnsAtom } from './table-columns';
import { canDeleteNetwork, filterNetworks, networkUsageLabel, networkMapParams } from './network-presentation';
import { ResourceHeader, resourceAddAction } from '@/pages/resource-header';
import { NetworkComponents } from '.';

const { selected, platform, inspection } = vi.hoisted(() => ({
  selected: vi.fn(),
  inspection: {
    data: undefined as { data: NetworkView } | undefined,
    error: undefined as unknown,
    isLoading: false,
    refetch: vi.fn(),
  },
  platform: { id: 'platform-a', type: 'Docker' },
}));
vi.mock('./map/canvas', () => ({ default: () => <div data-testid="canvas">Connections diagram</div> }));
vi.mock('./hooks/useNetworkInspection', () => ({ useNetworkInspection: () => inspection }));
vi.mock('@/lib/context/app-context', () => ({ usePlatformContext: () => ({ currentPlatform: platform }) }));
vi.mock('@/lib/atoms', () => ({ useSetSelectedResources: () => selected }));
vi.mock('@/components/custom/dropdown-with-dialog', () => ({ RowActionMenu: () => null }));
vi.mock('@/lib/use-profile-date-time', () => ({ useProfileDateTimeFormatter: () => String }));

const network = (overrides: Partial<NetworkView> = {}): NetworkView => ({
  id: 'network-id',
  name: 'application',
  driver: 'bridge',
  scope: 'local',
  created: '',
  enableIPv4: true,
  enableIPv6: true,
  internal: false,
  attachable: true,
  ingress: false,
  configOnly: false,
  inUse: false,
  configFrom: null,
  options: {},
  labels: {},
  containers: {},
  peers: [],
  isSystem: false,
  dockerNodeId: null,
  nodeHostname: null,
  isStale: false,
  staleReason: null,
  capabilities: null,
  ipam: {
    driver: 'default',
    options: {},
    config: [
      { subnet: '172.21.0.0/24', gateway: null, ipRange: null },
      { subnet: 'fd00:21::/64', gateway: null, ipRange: null },
      { subnet: '172.22.0.0/24', gateway: null, ipRange: null },
    ],
  },
  ...overrides,
});

function CurrentQuery() {
  const location = useLocation();
  return <output aria-label="Current query">{location.search}</output>;
}

function renderTable(items = [network()], initialEntry = '/platforms/platform-a/networks') {
  const store = createStore();
  store.set(networkColumnsAtom, []);
  const result = render(
    <Provider store={store}>
      <MemoryRouter initialEntries={[initialEntry]}>
        <Routes>
          <Route
            path="/platforms/:platformId/networks"
            element={
              <>
                <CurrentQuery />
                <NetworkColumnsButton />
                <NetworksTable items={items} actions={{}} isLoading={false} />
              </>
            }
          />
        </Routes>
      </MemoryRouter>
    </Provider>,
  );
  return { ...result, store };
}

beforeEach(() => {
  selected.mockClear();
  localStorage.removeItem('networks-view');
  inspection.data = undefined;
  inspection.error = undefined;
  platform.type = PlatformType.Docker;
});

describe('network list', () => {
  it('keeps search and creation available alongside Columns', () => {
    render(
      <Provider>
        <MemoryRouter>
          <ResourceHeader
            {...NetworkComponents.header}
            type="Network"
            add={resourceAddAction('Network', NetworkComponents.header!, false, vi.fn())}
            onSearch={vi.fn()}
          />
        </MemoryRouter>
      </Provider>,
    );
    expect(screen.getByPlaceholderText('Search networks…')).toBeVisible();
    expect(screen.getByRole('button', { name: 'Add Network' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Columns' })).toBeVisible();
  });

  it('shows every subnet without a gateway and hides optional columns initially', () => {
    renderTable();
    expect(screen.getByText('172.21.0.0/24')).toBeVisible();
    expect(screen.getByText('fd00:21::/64')).toBeVisible();
    expect(screen.getByText('172.22.0.0/24')).toBeVisible();
    expect(screen.getByRole('columnheader', { name: 'Driver / scope' })).toBeVisible();
    expect(screen.getByRole('columnheader', { name: 'Used by' })).toBeVisible();
    expect(screen.queryByRole('columnheader', { name: 'Gateway' })).not.toBeInTheDocument();
    expect(screen.queryByRole('columnheader', { name: 'Network ID' })).not.toBeInTheDocument();
    expect(screen.queryByRole('columnheader', { name: 'Node' })).not.toBeInTheDocument();
  });

  it('toggles optional columns through the shared menu and persists the selection locally', async () => {
    const user = userEvent.setup();
    renderTable();
    await user.click(screen.getByRole('button', { name: 'Columns' }));
    await user.click(screen.getByRole('menuitemcheckbox', { name: 'Gateway' }));
    expect(screen.getByRole('menuitemcheckbox', { name: 'Gateway' })).toBeChecked();
    await user.keyboard('{Escape}');
    expect(screen.getByRole('columnheader', { name: 'Gateway' })).toBeVisible();
    expect(JSON.parse(localStorage.getItem('networks-optional-columns')!)).toEqual(['gateway']);
    await user.click(screen.getByRole('button', { name: 'Columns' }));
    await user.click(screen.getByRole('menuitemcheckbox', { name: 'Gateway' }));
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('columnheader', { name: 'Gateway' })).not.toBeInTheDocument();
  });

  it('keeps same-ID networks on different Swarm nodes distinct during selection', async () => {
    platform.type = PlatformType.DockerSwarm;
    const first = network({ name: 'first', dockerNodeId: 'node-a', nodeHostname: 'node-a' });
    const second = network({ name: 'second', dockerNodeId: 'node-b', nodeHostname: 'node-b' });
    renderTable([first, second]);
    expect(screen.getByRole('columnheader', { name: 'Node' })).toBeVisible();
    fireEvent.click(screen.getAllByRole('checkbox', { name: 'Select network' })[0]);
    await waitFor(() => expect(selected).toHaveBeenLastCalledWith([first]));
  });

  it('opens a keyboard-accessible panel and preserves node scope in the inspection link', async () => {
    const user = userEvent.setup();
    renderTable([network({ dockerNodeId: 'node-a', isStale: true, staleReason: 'Node is unavailable.' })]);
    const trigger = screen.getByRole('button', { name: 'Show network details for application' });
    trigger.focus();
    await user.keyboard('{Enter}');
    const panel = screen.getByRole('dialog');
    expect(await within(panel).findByText('Node is unavailable.')).toBeVisible();
    expect(within(panel).getByRole('link', { name: 'Open network details' })).toHaveAttribute(
      'href',
      '/platforms/platform-a/networks/network-id/?dockerNodeId=node-a',
    );
    expect(within(panel).getByText(/not the whole Swarm/)).toBeVisible();
    await user.keyboard('{Escape}');
    await waitFor(() => expect(trigger).toHaveFocus());
  });

  it('shows the map in the sheet, preserves filters, and restores size before closing on Escape', async () => {
    const user = userEvent.setup();
    renderTable([network({ dockerNodeId: 'node-b' })], '/platforms/platform-a/networks?driver=bridge&usage=in-use');
    const trigger = screen.getByRole('button', { name: 'Show network details for application' });
    await user.click(trigger);
    expect(await screen.findByTestId('canvas')).toBeVisible();
    expect(screen.queryByRole('button', { name: 'View on map' })).not.toBeInTheDocument();
    const query = new URLSearchParams(screen.getByLabelText('Current query').textContent!);
    expect(query.get('network')).toBe('network-id');
    expect(query.get('networkPlatform')).toBe('platform-a');
    expect(query.get('dockerNodeId')).toBe('node-b');
    expect(query.get('driver')).toBe('bridge');
    expect(query.get('usage')).toBe('in-use');
    await user.click(screen.getByRole('button', { name: 'Maximize network sheet' }));
    expect(screen.getByRole('button', { name: 'Restore network sheet' })).toHaveAttribute('aria-pressed', 'true');
    await user.keyboard('{Escape}');
    expect(screen.getByRole('dialog')).toBeVisible();
    expect(screen.getByRole('button', { name: 'Maximize network sheet' })).toBeVisible();
    await user.keyboard('{Escape}');
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    expect(trigger).toHaveFocus();
    expect(screen.getByLabelText('Current query')).toHaveTextContent('?driver=bridge&usage=in-use');
  });

  it('opens the correct Swarm node directly from the URL and refuses another platform selection', async () => {
    renderTable(
      [network({ name: 'first', dockerNodeId: 'node-a' }), network({ name: 'second', dockerNodeId: 'node-b' })],
      '/platforms/platform-a/networks?networkPlatform=platform-a&network=network-id&dockerNodeId=node-b',
    );
    expect(screen.getByRole('dialog', { name: 'second' })).toBeVisible();
    expect(await screen.findByTestId('canvas')).toBeVisible();
  });

  it('clears old node scope when focusing a manager network without mutating existing params', () => {
    const before = new URLSearchParams('dockerNodeId=old-node&networkPlatform=old-platform&scope=swarm');
    const after = networkMapParams(before, 'new-platform', network());
    expect(after.has('dockerNodeId')).toBe(false);
    expect(after.get('networkPlatform')).toBe('new-platform');
    expect(after.get('scope')).toBe('swarm');
    expect(before.get('dockerNodeId')).toBe('old-node');
  });

  it('shows the map for readers while keeping inspection links restricted', async () => {
    renderTable([network({ capabilities: { canRead: true, canWrite: false, canExecute: false, canInspect: false } })]);
    await userEvent.click(screen.getByRole('button', { name: 'Show network details for application' }));
    expect(screen.queryByRole('link', { name: 'Open network details' })).not.toBeInTheDocument();
    expect(await screen.findByTestId('canvas')).toBeVisible();
  });

  it('separates live attachments from saved references and uses authorized resource links', async () => {
    inspection.data = {
      data: network({
        usage: {
          isPartial: true,
          truncated: false,
          entries: [
            {
              isStale: false,
              workloadProcessing: false,
              relationship: NetworkRelationship.Attachment,
              containerId: 'container-uuid',
              dockerContainerId: 'docker-id',
              dockerNodeId: 'node-a',
              containerName: 'web-1',
              workloadId: 'deployment-uuid',
              workloadName: 'Application',
              workloadKind: NetworkWorkloadKind.Deployment,
              reference: null,
            },
            {
              isStale: false,
              workloadProcessing: false,
              relationship: NetworkRelationship.SavedReference,
              containerId: null,
              dockerContainerId: null,
              dockerNodeId: null,
              containerName: null,
              workloadId: 'stack-uuid',
              workloadName: 'Saved Stack',
              workloadKind: NetworkWorkloadKind.Stack,
              reference: 'application',
            },
          ],
        },
        containers: {},
      }),
    };
    renderTable();
    await userEvent.click(screen.getByRole('button', { name: 'Show network details for application' }));
    const panel = screen.getByRole('dialog');
    expect(await within(panel).findByRole('link', { name: 'web-1' })).toHaveAttribute(
      'href',
      '/platforms/platform-a/containers/container-uuid',
    );
    expect(within(panel).getByRole('link', { name: 'Application' })).toHaveAttribute(
      'href',
      '/deployments/edit/deployment-uuid/#config',
    );
    expect(within(panel).getByRole('link', { name: 'Saved Stack' })).toHaveAttribute(
      'href',
      '/stacks/edit/stack-uuid/#config',
    );
    expect(within(panel).getByRole('heading', { name: 'Connected to network' })).toBeVisible();
    expect(within(panel).getByRole('heading', { name: 'Configured workloads' })).toBeVisible();
  });

  it('hides cached inspection data after access is revoked', async () => {
    inspection.data = { data: network({ inUse: true }) };
    inspection.error = { status: 403 };
    renderTable();
    await userEvent.click(screen.getByRole('button', { name: 'Show network details for application' }));
    const panel = screen.getByRole('dialog');
    expect(within(panel).getByRole('alert')).toHaveTextContent('You do not have permission');
    expect(within(panel).queryByRole('img', { name: 'In use' })).not.toBeInTheDocument();
    expect(within(panel).queryByTitle('In use')).not.toBeInTheDocument();
    expect(within(panel).queryByRole('heading', { name: 'Connected to network' })).not.toBeInTheDocument();
    expect(within(panel).queryByRole('button', { name: 'View on map' })).not.toBeInTheDocument();
  });

  it('searches subnets without gateways, driver and scope', () => {
    const value = network();
    for (const term of [' FD00:21 ', '172.22', 'bridge', 'local', 'network-id']) {
      expect(filterNetworks([value], term)).toEqual([value]);
    }
    expect(filterNetworks([value], 'other-network')).toEqual([]);
  });

  it('requires server confirmation for a local Compose network without a Citadel owner', async () => {
    const entry = {
      relationship: NetworkRelationship.SavedReference,
      workloadKind: NetworkWorkloadKind.Stack,
      workloadId: 'stack-id',
      workloadName: 'counter',
      workloadProcessing: false,
      isStale: false,
      reference: null,
    };
    const usage = { isPartial: true, truncated: false, entries: [entry] };
    const value = network({
      name: 'counter_default',
      labels: { 'com.docker.compose.project': 'counter', 'com.docker.compose.network': 'default' },
      usage,
      canRemoveOrphan: true,
    });
    for (const canRemoveOrphan of [false, undefined]) {
      const blocked = { ...value, canRemoveOrphan };
      expect(canDeleteNetwork(blocked)).toBe(false);
      expect(canDeleteNetwork({ ...blocked, usage: { ...usage, entries: [] } })).toBe(false);
      expect(networkUsageLabel(blocked)).toBe('Protected Compose network');
    }
    renderTable([{ ...value, canRemoveOrphan: false }]);
    await userEvent.click(screen.getByRole('button', { name: 'Show network details for counter_default' }));
    const panel = within(screen.getByRole('dialog'));
    expect(panel.getByText(/could not verify that this network is safe to remove/)).toBeVisible();
    expect(panel.getByRole('heading', { name: 'Matching Compose projects' })).toBeVisible();
    expect(canDeleteNetwork(value)).toBe(true);
    expect(networkUsageLabel(value)).toBe('Compose project only');
    for (const overrides of [
      { reference: value.name },
      { workloadProcessing: true },
      { isStale: true },
      { workloadKind: NetworkWorkloadKind.Deployment },
      { relationship: NetworkRelationship.ServiceNetwork },
      { relationship: NetworkRelationship.Attachment },
    ]) {
      const entries = [entry, { ...entry, ...overrides }];
      expect(canDeleteNetwork({ ...value, usage: { ...usage, entries } })).toBe(false);
    }
    expect(canDeleteNetwork({ ...value, usage: { ...usage, truncated: true } })).toBe(false);
    expect(canDeleteNetwork({ ...value, scope: 'swarm' })).toBe(false);
    expect(canDeleteNetwork({ ...value, labels: {} })).toBe(false);
    expect(canDeleteNetwork({ ...value, inUse: true })).toBe(false);
  });

  it('identifies the owning stack even when the default network is implicit', async () => {
    const value = network({
      name: 'counter_default',
      labels: {
        'com.citadel.stack-id': 'stack-id',
        'com.docker.compose.project': 'counter',
        'com.docker.compose.network': 'default',
      },
      canRemoveOrphan: false,
      usage: {
        isPartial: true,
        truncated: false,
        entries: [
          {
            relationship: NetworkRelationship.SavedReference,
            workloadKind: NetworkWorkloadKind.Stack,
            workloadId: 'stack-id',
            workloadName: 'counter',
            workloadProcessing: false,
            isStale: false,
            reference: null,
          },
        ],
      },
    });
    expect(canDeleteNetwork(value)).toBe(false);
    expect(networkUsageLabel(value)).toBe('Stack-owned network');
    renderTable([value]);
    await userEvent.click(screen.getByRole('button', { name: 'Show network details for counter_default' }));
    const panel = within(screen.getByRole('dialog'));
    expect(panel.getByRole('heading', { name: 'Owning stack' })).toBeVisible();
    expect(panel.getByRole('link', { name: 'counter' })).toHaveAttribute('href', '/stacks/edit/stack-id/#config');
    expect(panel.queryByRole('heading', { name: 'Matching Compose projects' })).not.toBeInTheDocument();
  });

  it('requires server confirmation before cleaning up a previous stack’s network', async () => {
    const labels = {
      'com.citadel.stack-id': 'previous-stack',
      'com.docker.compose.project': 'counter',
      'com.docker.compose.network': 'default',
    };
    const entry = {
      relationship: NetworkRelationship.SavedReference,
      workloadKind: NetworkWorkloadKind.Stack,
      workloadId: 'replacement',
      workloadName: 'counter',
      workloadProcessing: false,
      isStale: false,
      reference: null,
    };
    const usage = { isPartial: true, truncated: false, entries: [entry] };
    const protectedNetwork = network({ name: 'counter_default', labels, usage });
    expect(canDeleteNetwork(protectedNetwork)).toBe(false);
    expect(networkUsageLabel(protectedNetwork)).toBe('Protected stack network');
    expect(canDeleteNetwork({ ...protectedNetwork, canRemoveOrphan: false })).toBe(false);

    const orphan = { ...protectedNetwork, canRemoveOrphan: true };
    expect(canDeleteNetwork(orphan)).toBe(true);
    expect(canDeleteNetwork({ ...orphan, usage: { ...usage, entries: [] } })).toBe(true);
    expect(canDeleteNetwork({ ...orphan, scope: 'swarm' })).toBe(false);
    expect(canDeleteNetwork({ ...orphan, inUse: true })).toBe(false);
    expect(canDeleteNetwork({ ...orphan, usage: { ...usage, truncated: true } })).toBe(false);
    expect(canDeleteNetwork({ ...orphan, usage: { ...usage, entries: [{ ...entry, reference: orphan.name }] } })).toBe(
      false,
    );
    expect(
      canDeleteNetwork({ ...orphan, usage: { ...usage, entries: [{ ...entry, workloadProcessing: true }] } }),
    ).toBe(false);
    renderTable([orphan]);
    expect(screen.getByRole('img', { name: 'Orphaned Compose network' })).toBeVisible();
    await userEvent.click(screen.getByRole('button', { name: 'Show network details for counter_default' }));
    const panel = within(screen.getByRole('dialog'));
    expect(panel.getByRole('heading', { name: 'Matching Compose projects' })).toBeVisible();
    expect(panel.getByRole('link', { name: 'counter' })).toHaveAttribute('href', '/stacks/edit/replacement/#config');
    expect(panel.queryByRole('heading', { name: 'Configured workloads' })).not.toBeInTheDocument();
  });

  it('keeps deletion blocked when attachment details are hidden, stale or node-scoped', () => {
    expect(canDeleteNetwork(network())).toBe(true);
    const blocked: Partial<NetworkView>[] = [
      { inUse: true },
      { isStale: true },
      { dockerNodeId: 'node' },
      { isSystem: true },
      { labels: { 'com.citadel.stack-id': 'stack' } },
      { labels: { 'com.docker.stack.namespace': 'stack' } },
      { labels: { 'com.citadel.system': 'true' } },
    ];
    for (const overrides of blocked) expect(canDeleteNetwork(network(overrides))).toBe(false);
  });

  it('does not equate an empty or stale attachment map with an unused network', () => {
    expect(networkUsageLabel(network({ inUse: true }))).toBe('In use');
    expect(networkUsageLabel(network())).toBe('No connected containers reported');
    expect(networkUsageLabel(network({ isStale: true }))).toBe('Unknown');
  });
});

it('sorts network usage numerically and keeps unknown usage last', async () => {
  const attachment = { endpointId: null, ipV4Address: null, ipv6Address: null, macAddress: null, name: null };
  const items = [10, 0, 2].map((n) =>
    network({
      id: String(n),
      name: `net-${n}`,
      containers: Object.fromEntries(Array.from({ length: n }, (_, i) => [i, attachment])),
    }),
  );
  renderTable([network({ name: 'stale', isStale: true }), ...items]);
  const user = userEvent.setup();
  const names = () => screen.getAllByRole('button', { name: /Show network details for/ }).map((button) => button.title);
  await user.click(screen.getByTitle('Sort by Used by'));
  expect(names()).toEqual(['net-0', 'net-2', 'net-10', 'stale']);
  await user.click(screen.getByTitle('Sort by Used by'));
  expect(names()).toEqual(['net-10', 'net-2', 'net-0', 'stale']);
});
