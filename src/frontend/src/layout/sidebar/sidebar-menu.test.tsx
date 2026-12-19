import { screen } from '@testing-library/react';
import { Link, useLocation } from 'react-router';
import { SidebarProvider, useSidebar } from '@/components/ui/sidebar';
import { renderCitadel } from '@/test/render-citadel';
import { Sidebar } from './sidebar';
import { SidebarMenu } from './sidebar-menu';
import { SidebarUtilities } from './sidebar-utilities';

const mocks = vi.hoisted(() => ({
  administrator: true,
  configuration: false,
  bindings: true,
}));
vi.mock('@/lib/context/app-context', () => ({
  useAlertFeed: () => ({ unresolvedAlertCount: 3 }),
  useApplicationInfo: () => undefined,
}));
vi.mock('@/lib/hooks', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/hooks')>()),
  useRead: () => ({
    data: {
      data: {
        authorization: {
          isAdministrator: mocks.administrator,
          alertRules: { canRead: mocks.configuration },
          bindings: { canRead: mocks.configuration && mocks.bindings },
          tags: { canRead: mocks.configuration },
        },
      },
    },
  }),
}));

function SidebarState() {
  const { state, openMobile, setOpenMobile } = useSidebar();
  return (
    <>
      <button onClick={() => setOpenMobile(true)}>Open navigation</button>
      <output data-testid="sidebar-state">
        {state}:{String(openMobile)}
      </output>
    </>
  );
}

function Harness({ open = true, drawer = false }: { open?: boolean; drawer?: boolean }) {
  const location = useLocation();
  return (
    <SidebarProvider defaultOpen={open}>
      {drawer ? (
        <Sidebar />
      ) : (
        <>
          <SidebarMenu />
          <SidebarUtilities />
        </>
      )}
      <SidebarState />
      <output data-testid="location">{location.pathname}</output>
      <Link to="/license">Open license page</Link>
    </SidebarProvider>
  );
}

beforeEach(() => {
  localStorage.clear();
  mocks.administrator = true;
  mocks.configuration = false;
  mocks.bindings = true;
  vi.mocked(window.matchMedia).mockImplementation(
    (media) =>
      ({ matches: false, media, addEventListener: vi.fn(), removeEventListener: vi.fn() }) as unknown as MediaQueryList,
  );
});

it.each([true, false])('describes unresolved alerts in navigation (expanded: %s)', async (open) => {
  const { user } = renderCitadel(<Harness open={open} />);
  const alerts = screen.getByRole('link', { name: 'Alerts' });
  expect(alerts).toHaveAccessibleDescription('3 unresolved');
  if (open) {
    expect(screen.getByText('3')).toBeVisible();
  } else {
    expect(screen.queryByText('3')).not.toBeInTheDocument();
    await user.hover(alerts);
    expect(await screen.findByRole('tooltip')).toHaveTextContent('Alerts · 3 unresolved');
  }
});

it('highlights Platforms on inventory routes in icon-only navigation', async () => {
  const { user } = renderCitadel(<Harness open={false} />, { route: '/platforms/one/containers/container-id' });
  const platforms = screen.getByRole('link', { name: 'Platforms' });
  expect(platforms).toHaveAttribute('aria-current', 'page');
  expect(screen.queryByRole('link', { name: 'Containers' })).not.toBeInTheDocument();
  expect(screen.queryByRole('button', { name: /Switch platform/ })).not.toBeInTheDocument();

  await user.click(screen.getByRole('link', { name: 'Deployments' }));
  expect(platforms).not.toHaveAttribute('aria-current');
  expect(screen.getByRole('link', { name: 'Deployments' })).toHaveAttribute('aria-current', 'page');
});

it('highlights the resource family on edit pages', () => {
  renderCitadel(<Harness />, { route: '/deployments/edit/deployment-id' });
  expect(screen.getByRole('link', { name: 'Deployments' })).toHaveAttribute('aria-current', 'page');
  expect(screen.getByRole('link', { name: 'Platforms' })).not.toHaveAttribute('aria-current');
});

it('keeps Dashboard separate from the Platforms list', async () => {
  const { user } = renderCitadel(<Harness />, { route: '/' });
  const dashboard = screen.getByRole('link', { name: 'Dashboard' });
  const platforms = screen.getByRole('link', { name: 'Platforms' });
  expect(dashboard).toHaveAttribute('aria-current', 'page');
  expect(dashboard).toHaveAttribute('href', '/');
  expect(dashboard.querySelector('svg')).toHaveClass('lucide-layout-dashboard');
  expect(platforms).not.toHaveAttribute('aria-current');
  await user.click(platforms);
  expect(screen.getByTestId('location')).toHaveTextContent(/^\/platforms$/);
  expect(platforms).toHaveAttribute('aria-current', 'page');
  expect(dashboard).not.toHaveAttribute('aria-current');
  await user.click(dashboard);
  expect(screen.getByTestId('location')).toHaveTextContent(/^\/$/);
});

it('highlights Administration without opening its popup on navigation', async () => {
  const { user } = renderCitadel(<Harness />, { route: '/deployments' });
  const administration = screen.getByRole('button', { name: 'Administration' });
  expect(administration).toHaveAttribute('aria-expanded', 'false');
  expect(administration).toHaveAttribute('data-active', 'false');
  await user.click(screen.getByRole('link', { name: 'Open license page' }));
  expect(administration).toHaveAttribute('data-active', 'true');
  expect(administration).toHaveAttribute('aria-expanded', 'false');
  await user.click(administration);
  expect(screen.getByRole('menuitem', { name: 'License' })).toHaveAttribute('aria-current', 'page');
  await user.keyboard('{Escape}');
  expect(screen.queryByRole('menu')).not.toBeInTheDocument();
  expect(administration).toHaveFocus();
});

it('does not expose administrator links to regular users', () => {
  mocks.administrator = false;
  renderCitadel(<Harness />, { route: '/platforms/one/containers' });
  expect(screen.queryByRole('button', { name: 'Administration' })).not.toBeInTheDocument();
  expect(screen.queryByRole('link', { name: 'Containers' })).not.toBeInTheDocument();
});

it('shows Configuration independently of Administration for permitted non-administrators', async () => {
  mocks.administrator = false;
  mocks.configuration = true;
  const { user } = renderCitadel(<Harness />, { route: '/tags' });
  const configuration = screen.getByRole('button', { name: 'Configuration' });
  expect(configuration).toHaveAttribute('data-active', 'true');
  expect(configuration).toHaveAttribute('aria-expanded', 'false');
  expect(screen.queryByRole('button', { name: 'Administration' })).not.toBeInTheDocument();
  await user.click(configuration);
  expect(screen.getByRole('menuitem', { name: 'Tags' })).toHaveAttribute('aria-current', 'page');
  expect(screen.getByRole('menuitem', { name: 'Bindings' })).toHaveAttribute('href', '/bindings');
  const items = screen.getAllByRole('menuitem').map((item) => item.textContent);
  expect(items[items.indexOf('Bindings') + 1]).toBe('Credentials');
  expect(screen.queryByRole('menuitem', { name: 'Instance' })).not.toBeInTheDocument();
  await user.keyboard('{Escape}');
  expect(configuration).toHaveAttribute('aria-expanded', 'false');
});

it('opens Instance from the collapsed sidebar without expanding it', async () => {
  const { user } = renderCitadel(<Harness open={false} />, { route: '/instance' });
  const administration = screen.getByRole('button', { name: 'Administration' });
  expect(administration).toHaveAttribute('data-active', 'true');
  await user.click(administration);
  expect(screen.getByRole('menuitem', { name: 'Instance' })).toHaveAttribute('aria-current', 'page');
  expect(screen.getByTestId('sidebar-state')).toHaveTextContent('collapsed');
  await user.click(screen.getByRole('menuitem', { name: 'Updates' }));
  expect(screen.getByTestId('location')).toHaveTextContent('/updates');
  expect(screen.queryByRole('menu')).not.toBeInTheDocument();
  expect(screen.getByTestId('sidebar-state')).toHaveTextContent('collapsed');
});

it('lists Credentials and opens Dashboards under Configuration for regular users', async () => {
  mocks.administrator = false;
  const { user } = renderCitadel(<Harness />);
  expect(screen.queryByRole('link', { name: 'Dashboards' })).not.toBeInTheDocument();
  const configuration = screen.getByRole('button', { name: 'Configuration' });
  await user.click(configuration);
  expect(screen.getAllByRole('menuitem').map((item) => item.textContent)).toEqual(['Dashboards', 'Credentials']);
  await user.click(screen.getByRole('menuitem', { name: 'Dashboards' }));
  expect(screen.getByTestId('location')).toHaveTextContent(/^\/dashboards$/);
  expect(configuration).toHaveAttribute('data-active', 'true');
});

it('supports keyboard selection in utility menus', async () => {
  const { user } = renderCitadel(<Harness />, { route: '/deployments' });
  screen.getByRole('button', { name: 'Administration' }).focus();
  await user.keyboard('{Enter}');
  expect(screen.getByRole('menuitem', { name: 'Instance' })).toHaveFocus();
  await user.keyboard('{ArrowDown}{Enter}');
  expect(screen.getByTestId('location')).toHaveTextContent('/access');
  expect(screen.queryByRole('menu')).not.toBeInTheDocument();
});

it('filters individual Configuration destinations by permission', async () => {
  mocks.configuration = true;
  mocks.bindings = false;
  const { user } = renderCitadel(<Harness />);
  await user.click(screen.getByRole('button', { name: 'Configuration' }));
  expect(screen.getByRole('menuitem', { name: 'Tags' })).toBeVisible();
  expect(screen.queryByRole('menuitem', { name: 'Bindings' })).not.toBeInTheDocument();
});

async function openMobileNavigation() {
  vi.mocked(window.matchMedia).mockImplementation(
    (media) =>
      ({
        matches: media === '(max-width: 1023px)',
        media,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      }) as unknown as MediaQueryList,
  );
  const { user } = renderCitadel(<Harness drawer />, { route: '/deployments' });
  await user.click(screen.getByRole('button', { name: 'Open navigation' }));
  expect(screen.getByRole('dialog')).toBeVisible();
  return user;
}

it('closes the mobile drawer after navigating from the main menu', async () => {
  const user = await openMobileNavigation();
  await user.click(screen.getByRole('link', { name: 'Stacks' }));
  expect(screen.getByTestId('location')).toHaveTextContent('/stacks');
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
});

it('opens utility menus inside mobile navigation and closes the drawer after selection', async () => {
  const user = await openMobileNavigation();
  await user.click(screen.getByRole('button', { name: 'Administration' }));
  expect(screen.getByRole('menuitem', { name: 'Instance' })).toBeVisible();
  await user.click(screen.getByRole('menuitem', { name: 'Instance' }));
  expect(screen.getByTestId('location')).toHaveTextContent('/instance');
  expect(screen.getByTestId('sidebar-state')).toHaveTextContent('expanded:false');
  expect(screen.queryByRole('menu')).not.toBeInTheDocument();
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
});
