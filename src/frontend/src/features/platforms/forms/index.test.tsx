import { ResourceDetailHeader } from '@/components/custom/resource-detail-header';
import { ResourceTabs } from '@/components/custom/resource-tabs';
import { renderCitadelRoutes } from '@/test/render-citadel';
import { createPath, useLocation, useParams } from 'react-router';
import { PlatformConnectorType, PlatformType, PlatformView } from '@/api/generated/api.types';
import { act, screen, within } from '@testing-library/react';
import { vi } from 'vitest';
import { PlatformFormComponents } from './index';
import { PlatformSwitcher } from './platform-switcher';

const platforms = [
  {
    id: 'docker-1',
    name: 'Production',
    type: PlatformType.Docker,
    description: null,
    cpuCount: 12,
    memTotal: 16 * 1024 ** 3,
    connectorType: PlatformConnectorType.Local,
    serverVersion: '29.7.2',
  },
  { id: 'swarm-1', name: 'Staging', type: PlatformType.DockerSwarm, description: null },
];

vi.mock('@/lib/context/app-context', () => ({ usePlatformInventory: () => ({ platforms }) }));
vi.mock('@/pages/resource', () => ({
  default: ({ toolbarControl }: { toolbarControl: React.ReactNode }) => toolbarControl,
}));

vi.mock('../platform-backups', () => ({
  usePlatformBackupSummaries: () => ({ summaries: new Map(), isLoading: false, isError: false }),
}));
vi.mock('../actions', () => ({ PlatformInfoActions: { delete: () => null } }));
vi.mock('@/components/custom/action-bar', () => ({ GenericActionBarButtons: () => null }));
vi.mock('@/components/custom/state-indicator', () => ({ StateIndicator: () => null }));
vi.mock('@/features/activities', () => ({ HistoryTabs: () => null }));
vi.mock('@/features/tags/components', () => ({ ResourceHeaderTagsEditor: () => <div>Tags</div> }));
vi.mock('./form', () => ({ PlatformForm: () => null }));
vi.mock('./hooks/usePlatformGroup', () => ({ usePlatformGroup: () => ({ platform: undefined, isLoading: false }) }));
vi.mock('./platform-stats', () => ({
  PlatformStatsTab: () => null,
}));
vi.mock('./swarm-node-agent-coverage', () => ({
  SwarmNodeAgentCoveragePanel: () => <div>Node-agent coverage</div>,
}));
vi.mock('@/features/swarm/platform-summary', () => ({
  SwarmPlatformSummary: ({ platformId }: { platformId: string }) => <div>Swarm summary {platformId}</div>,
}));

describe('Platform form summary', () => {
  it('shows the Swarm summary inside the Config panel', () => {
    renderPlatform('/platforms/edit/swarm-1#config');

    const config = within(screen.getByRole('tabpanel', { name: 'Config' }));
    expect(config.getByText('Swarm summary swarm-1')).toBeVisible();
    expect(config.getByText('Node-agent coverage')).toBeVisible();
  });

  it('collapses host details while keeping tags and the platform tabs visible', async () => {
    const { user } = renderPlatform('/platforms/edit/docker-1#config');

    const tags = screen.getByText('Tags');
    const details = screen.getByLabelText('Host details');
    expect(details.closest('header')).toContainElement(tags);
    expect(tags.compareDocumentPosition(details) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(details).getByText('12 cores')).toBeVisible();
    expect(screen.queryByText(/Swarm summary/)).not.toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Collapse resource header' }));
    expect(details.closest('[inert]')).toBeInTheDocument();
    expect(tags.closest('[inert]')).toBeNull();
    expect(screen.getByRole('tab', { name: 'Stats' })).toBeEnabled();
    await user.click(screen.getByRole('button', { name: 'Expand resource header' }));
    expect(details.closest('[inert]')).toBeNull();
  });
});

function PlatformTabs() {
  const { id, platformId } = useParams();
  const platform = platforms.find((entry) => entry.id === (id ?? platformId))! as PlatformView;
  const { Tags, Footer } = PlatformFormComponents.EditForm!.Header;
  return (
    <>
      <PlatformSwitcher platformId={platform.id} />
      <ResourceDetailHeader
        icon={null}
        actions={null}
        tags={Tags && <Tags resource={platform} />}
        footer={Footer && <Footer resource={platform} />}>
        {platform.name}
      </ResourceDetailHeader>
      <ResourceTabs localKey="platform-tab-test" resource={platform} tabs={PlatformFormComponents.EditForm!.Tabs} />
      <output data-testid="location">{createPath(useLocation())}</output>
    </>
  );
}

function renderPlatform(route: string) {
  return renderCitadelRoutes(
    [
      { path: '/platforms/edit/:id', element: <PlatformTabs /> },
      { path: '/platforms/:platformId/:type', element: <PlatformTabs /> },
    ],
    { route },
  );
}

describe('Platform inventory tabs', () => {
  beforeEach(() => localStorage.clear());

  it.each(['#activity', '#history'])('preserves %s when switching platforms from History', async (anchor) => {
    const { user } = renderPlatform('/platforms/edit/docker-1' + anchor);
    expect(screen.getByRole('tab', { name: 'History' })).toHaveAttribute('aria-selected', 'true');
    await user.click(screen.getByRole('button', { name: 'Switch platform' }));
    await user.click(screen.getByRole('menuitem', { name: 'Staging' }));
    expect(screen.getByTestId('location')).toHaveTextContent('/platforms/edit/swarm-1' + anchor);
    expect(screen.getByRole('tab', { name: 'History' })).toHaveAttribute('aria-selected', 'true');
  });

  it('opens the existing Containers URL and switches inventory with the shared selector', async () => {
    const { user, router } = renderPlatform('/platforms/edit/docker-1#config');
    expect(screen.getAllByRole('tab').map((tab) => tab.textContent)).toEqual([
      'Config',
      'Docker Resources',
      'Stats',
      'Security',
      'History',
    ]);

    await user.click(screen.getByRole('tab', { name: 'Docker Resources' }));
    expect(screen.getByTestId('location')).toHaveTextContent('/platforms/docker-1/containers');
    expect(screen.getByRole('tab', { name: 'Docker Resources' })).toHaveAttribute('aria-selected', 'true');
    expect(within(screen.getByLabelText('Host details')).getByText('12 cores')).toBeVisible();

    await user.click(screen.getByRole('combobox', { name: 'Docker resource' }));
    await user.click(screen.getByRole('option', { name: 'Images' }));
    expect(screen.getByTestId('location')).toHaveTextContent('/platforms/docker-1/images');
    expect(screen.getByRole('combobox', { name: 'Docker resource' })).toHaveTextContent('Images');

    await act(() => router.navigate(-1));
    expect(screen.getByRole('combobox', { name: 'Docker resource' })).toHaveTextContent('Containers');
  });

  it('opens the correct tab from Swarm deep links and preserves Docker inventory when switching platforms', async () => {
    const { user } = renderPlatform('/platforms/swarm-1/services');
    expect(screen.getByRole('tab', { name: 'Swarm' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('combobox', { name: 'Swarm resource' })).toHaveTextContent('Services');
    await user.click(screen.getByRole('button', { name: 'Switch platform' }));
    await user.click(screen.getByRole('menuitem', { name: 'Production' }));
    expect(screen.getByTestId('location')).toHaveTextContent('/platforms/edit/docker-1#config');

    await user.click(screen.getByRole('tab', { name: 'Docker Resources' }));
    await user.click(screen.getByRole('combobox', { name: 'Docker resource' }));
    await user.click(screen.getByRole('option', { name: 'Networks' }));
    await user.click(screen.getByRole('button', { name: 'Switch platform' }));
    await user.click(screen.getByRole('menuitem', { name: 'Staging' }));
    expect(screen.getByTestId('location')).toHaveTextContent('/platforms/swarm-1/networks');
    expect(screen.getByRole('combobox', { name: 'Docker resource' })).toHaveTextContent('Networks');
  });
});
