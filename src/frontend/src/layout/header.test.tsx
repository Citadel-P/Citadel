import { AppearanceProvider } from '@/lib/appearance/appearance-provider';
import { act, screen, waitFor, within } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { useLocation } from 'react-router';
import { Provider } from 'jotai';
import {
  ActorType,
  AlertEventStatus,
  AlertResourceType,
  AlertSeverity,
  AlertType,
  ResourceType,
  type AlertEventView,
} from '@/api/generated/api.types';
import { AlertTaskSheet } from '@/features/alerters/alert-events/alert-task-sheet';
import { AlertFeedContext } from '@/lib/context/app-context';
import { LayoutContext } from '@/lib/context/layout-context';
import { renderCitadel } from '@/test/render-citadel';
import { server } from '@/test/server';
import { AlertBell, Header } from './header';

vi.mock('@/lib/monaco', () => ({
  MonacoEditor: () => null,
  MonacoDiff: () => null,
}));

const sidebar = vi.hoisted(() => ({ isMobile: false }));

vi.mock('@/components/ui/sidebar', () => ({
  SidebarTrigger: () => <button aria-label="Toggle sidebar" />,
  useSidebar: () => ({ isMobile: sidebar.isMobile }),
}));

vi.mock('@/features/search/global-search', () => ({
  GlobalSearch: () => <span data-testid="global-search" />,
}));

vi.mock('./breadcrumb', () => ({
  BreadcrumbTrail: () => <span data-testid="breadcrumb" />,
}));

vi.mock('./live-connection-indicator', () => ({
  LiveConnectionIndicator: () => <span data-testid="live-connection-indicator" />,
}));

const alertEvent: AlertEventView = {
  id: '00000000-0000-0000-0000-000000000101',
  alertRuleId: '10000000-0000-0000-0000-000000000001',
  type: AlertType.PlatformUnreachable,
  severity: AlertSeverity.Warning,
  status: AlertEventStatus.Active,
  message: 'The platform is unreachable.',
  info: {
    $type: AlertType.PlatformUnreachable,
    platformName: 'Platform',
    id: 'platform-id',
    address: 'http://localhost',
    humanMessage: 'The platform is unreachable.',
  },
  resourceId: '20000000-0000-0000-0000-000000000001',
  resourceName: 'Production',
  resourceType: AlertResourceType.Platform,
  resourcePath: null,
  acknowledgedByActorId: null,
  acknowledgedAt: null,
  resolvedByActorId: null,
  resolvedAt: null,
  actorId: null,
  actorName: null,
  actorType: null,
  resolutionNote: null,
  createdAt: '2026-07-28T12:00:00Z',
  updatedAt: '2026-07-28T12:00:00Z',
};

function LocationProbe() {
  const location = useLocation();
  return <span data-testid="location">{`${location.pathname}${location.search}${location.hash}`}</span>;
}

describe('AlertBell', () => {
  beforeEach(() => {
    server.use(
      http.get('http://localhost/api/v1/profile', () =>
        HttpResponse.json({ authorization: { writableResourceTypes: [] } }),
      ),
      http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})),
      http.get(`http://localhost/api/v1/alertEvents/${alertEvent.id}`, () => HttpResponse.json(alertEvent)),
    );
  });

  it('keeps the alert feed footer reachable from the empty menu', async () => {
    const { user } = renderCitadel(
      <AlertFeedContext.Provider value={{ unresolvedAlertCount: 0, liveAlertEvents: {}, receivedAlertEventIds: [] }}>
        <AlertBell />
        <LocationProbe />
      </AlertFeedContext.Provider>,
    );
    await user.click(screen.getByRole('button', { name: 'Open alert notifications' }));
    expect(await screen.findByText('No unresolved alerts')).toBeVisible();
    await user.click(screen.getByRole('menuitem', { name: 'View all alerts' }));
    expect(screen.getByTestId('location')).toHaveTextContent('/alerts');
    expect(screen.queryByRole('menu')).toBeNull();
  });

  it('opens the alert sheet without leaving the current page', async () => {
    const { user } = renderCitadel(<AlertTestRoot showBell />, { route: '/platforms/example' });

    await user.click(screen.getByRole('button', { name: 'Open alert notifications, 1 unresolved' }));
    await user.click(await screen.findByText(alertEvent.message));

    expect(screen.getByTestId('location')).toHaveTextContent('/platforms/example');
    await waitFor(() => expect(screen.getByRole('dialog')).toBeVisible());
    expect(await screen.findByRole('heading', { name: 'Platform Unreachable' })).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Acknowledge' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Resolve' })).not.toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Copy alert link' }));
    expect(await navigator.clipboard.readText()).toBe(`${window.location.origin}/alerts/${alertEvent.id}`);

    await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Close' }));
    await waitFor(() => expect(screen.getByTestId('location')).toHaveTextContent('/platforms/example'));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });

  it('shows the recorded trigger, acknowledgement and automatic resolution in order', async () => {
    const event = {
      ...alertEvent,
      status: AlertEventStatus.Resolved,
      actorType: ActorType.System,
      acknowledgedAt: '2026-07-28T13:00:00Z',
      resolvedAt: '2026-07-28T14:00:00Z',
      resolutionNote: 'A new check succeeded.',
    };
    renderCitadel(<AlertTestRoot event={event} />, { route: `/alerts/${event.id}` });
    const history = within(await screen.findByRole('list', { name: 'Alert history' })).getAllByRole('listitem');
    expect(history).toHaveLength(3);
    expect(history[0]).toHaveTextContent(alertEvent.message);
    expect(history[1]).toHaveTextContent('Acknowledged');
    expect(history[2]).toHaveTextContent('Resolved automatically');
    expect(history[2]).toHaveTextContent(event.resolutionNote);
    expect(history[2].querySelector('time')).toHaveAttribute('datetime', new Date(event.resolvedAt).toISOString());
  });

  it('explains how a historical PackageKit alert can clear without claiming an installation', async () => {
    const event = {
      ...alertEvent,
      status: AlertEventStatus.Resolved,
      actorType: ActorType.System,
      type: AlertType.PlatformHostSecurityUpdatesAvailable,
      message: 'Two security updates are available.',
      resolvedAt: '2026-07-28T14:00:00Z',
      resolutionNote: 'Condition returned to normal.',
    };
    renderCitadel(<AlertTestRoot event={event} />, { route: `/alerts/${event.id}` });
    expect(await screen.findByText(event.resolutionNote)).toBeVisible();
    expect(screen.getByText(/can close this alert when PackageKit reports zero/)).toBeVisible();
  });

  it('keeps the resolution returned by the detail read when the bell still has an active snapshot', async () => {
    const resolved = {
      ...alertEvent,
      status: AlertEventStatus.Resolved,
      actorType: ActorType.System,
      resolvedAt: '2026-07-28T15:00:00Z',
      resolutionNote: 'Platform reconnected.',
    };
    server.use(http.get('*/api/v1/alertEvents/:id', () => HttpResponse.json(resolved)));
    renderCitadel(<AlertTestRoot />, { route: `/alerts/${alertEvent.id}` });
    const history = await screen.findByRole('list', { name: 'Alert history' });
    expect(history).toHaveTextContent('Resolved automatically');
    expect(history).toHaveTextContent(resolved.resolutionNote);
  });

  it('shows a direct manual resolution once without inventing a reason', async () => {
    const event = {
      ...alertEvent,
      status: AlertEventStatus.Resolved,
      actorType: ActorType.User,
      acknowledgedAt: '2026-07-28T13:00:00Z',
      resolvedAt: '2026-07-28T13:00:00Z',
    };
    renderCitadel(<AlertTestRoot event={event} />, { route: `/alerts/${event.id}` });
    const history = await screen.findByRole('list', { name: 'Alert history' });
    expect(within(history).getAllByRole('listitem')).toHaveLength(2);
    expect(history).toHaveTextContent('No resolution note was recorded.');
    expect(history).not.toHaveTextContent('automatically');
  });

  it('shows alert actions for a writer', async () => {
    server.use(
      http.get('http://localhost/api/v1/profile', () =>
        HttpResponse.json({ authorization: { writableResourceTypes: [ResourceType.Alert] } }),
      ),
    );
    renderCitadel(<AlertTestRoot />, { route: `/alerts/${alertEvent.id}` });
    expect(await screen.findByRole('button', { name: 'Acknowledge' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Resolve' })).toBeVisible();
  });

  it('hides an open alert after access is revoked even with a cached live event', async () => {
    const { queryClient } = renderCitadel(<AlertTestRoot />, { route: `/alerts/${alertEvent.id}` });
    expect(await screen.findByRole('heading', { name: 'Platform Unreachable' })).toBeVisible();
    server.use(http.get('*/api/v1/alertEvents/:id', () => HttpResponse.json({}, { status: 403 })));
    await act(() => queryClient.invalidateQueries({ queryKey: ['getAlertEvent'] }));
    await waitFor(() => expect(screen.queryByRole('heading', { name: 'Platform Unreachable' })).toBeNull());
    expect(screen.queryByRole('button', { name: 'Copy alert link' })).toBeNull();
  });

  it.each([true, false])('opens the shared workflow alert and checks run visibility (owner %s)', async (owner) => {
    const runId = '00000000-0000-0000-0000-000000000221';
    const event = {
      ...alertEvent,
      type: AlertType.WorkflowFailed,
      resourceType: AlertResourceType.Stack,
      resourcePath: '/stacks/edit/' + alertEvent.resourceId,
      info: { WorkflowRunId: runId },
    };
    const requested = vi.fn();
    server.use(
      http.get('*/api/v1/alertEvents/:id', () => HttpResponse.json(event)),
      http.get('*/api/v1/workflows/runs', ({ request }) => {
        requested(new URL(request.url).searchParams.get('runId'));
        return HttpResponse.json(owner ? [{ id: runId, alertEventId: event.id }] : []);
      }),
    );
    const { user } = renderCitadel(<AlertTestRoot event={event} />, { route: '/alerts/' + event.id });
    expect(await screen.findByRole('heading', { name: 'Workflow Failed' })).toBeVisible();
    await waitFor(() => expect(requested).toHaveBeenCalledWith(runId));
    if (owner) {
      await user.click(await screen.findByRole('link', { name: 'View workflow run' }));
      expect(screen.getByTestId('location')).toHaveTextContent('/workflows?run=' + runId);
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    } else {
      expect(screen.queryByRole('link', { name: 'View workflow run' })).not.toBeInTheDocument();
    }
  });

  it('opens the alert sheet when a shared URL is loaded', async () => {
    const { user } = renderCitadel(<AlertTestRoot />, {
      route: `/alerts/${alertEvent.id}`,
    });

    expect(await screen.findByRole('heading', { name: 'Platform Unreachable' })).toBeVisible();
    expect(screen.getByTestId('location')).toHaveTextContent(`/alerts/${alertEvent.id}`);

    await user.click(within(screen.getByRole('dialog')).getByRole('button', { name: 'Close' }));
    await waitFor(() => expect(screen.getByTestId('location')).toHaveTextContent('/alerts'));
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
  });
});

describe('Header', () => {
  it.each([false, true])(
    'places live connection status between the breadcrumb and search controls (mobile: %s)',
    (isMobile) => {
      sidebar.isMobile = isMobile;
      server.use(http.get('http://localhost/api/v1/profile/preferences', () => HttpResponse.json({})));

      renderCitadel(
        <Provider>
          <AlertFeedContext.Provider
            value={{
              unresolvedAlertCount: 0,
              liveAlertEvents: {},
              receivedAlertEventIds: [],
            }}>
            <LayoutContext.Provider
              value={{
                sidebarMinimized: false,
                mobileMenuVisible: false,
                toggleSidebar: vi.fn(),
                setSidebarOpen: vi.fn(),
                toggleMobileMenu: vi.fn(),
              }}>
              <AppearanceProvider>
                <Header />
              </AppearanceProvider>
            </LayoutContext.Provider>
          </AlertFeedContext.Provider>
        </Provider>,
      );

      const search = screen.getByTestId('global-search');
      const indicator = screen.getByTestId('live-connection-indicator');
      const breadcrumb = screen.getByTestId('breadcrumb');
      const header = screen.getByRole('banner');

      expect(breadcrumb.parentElement?.nextElementSibling).toContainElement(indicator);
      expect(indicator.parentElement?.nextElementSibling).toContainElement(search);
      expect(header).toHaveClass('border-sidebar-border', 'bg-sidebar');
      expect(!!screen.queryByRole('button', { name: 'Toggle sidebar' })).toBe(isMobile);
    },
  );
});

function AlertTestRoot({ showBell = false, event = alertEvent }: { showBell?: boolean; event?: AlertEventView }) {
  return (
    <Provider>
      <AlertFeedContext.Provider
        value={{
          unresolvedAlertCount: 1,
          liveAlertEvents: { [event.id]: event },
          receivedAlertEventIds: [],
        }}>
        {showBell && <AlertBell />}
        <AlertTaskSheet />
        <LocationProbe />
      </AlertFeedContext.Provider>
    </Provider>
  );
}

beforeEach(() => {
  vi.stubGlobal(
    'matchMedia',
    vi.fn().mockImplementation((media: string) => ({
      matches: false,
      media,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    })),
  );
});
