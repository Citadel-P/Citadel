import { PlatformStatus, PlatformType, PlatformView } from '@/api/generated/api.types';
import { AppContext } from '@/lib/context/app-context';
import { renderCitadel } from '@/test/render-citadel';
import { screen } from '@testing-library/react';
import { SwarmLogs } from './shared';

const { useReadMock } = vi.hoisted(() => ({
  useReadMock: vi.fn(() => ({
    data: { data: { lines: ['service log'], truncated: false } },
    error: undefined,
  })),
}));

vi.mock('@/lib/hooks', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@/lib/hooks')>()),
  useRead: useReadMock,
}));

vi.mock('@/components/custom/log-viewer', () => ({
  LogViewer: ({ logs }: { logs: { message: string }[] }) => <div>{logs.map((log) => log.message).join('\n')}</div>,
}));

const platformId = '019f0000-0000-7000-8000-000000000010';

const appContext = (status: PlatformStatus) => ({
  isLoading: false,
  currentPlatform: undefined,
  platforms: [
    {
      id: platformId,
      type: PlatformType.DockerSwarm,
      status,
    } as PlatformView,
  ],
  applicationInfo: undefined,
  unresolvedAlertCount: 0,
  liveAlertEvents: {},
  receivedAlertEventIds: [],
});

describe('SwarmLogs', () => {
  beforeEach(() => useReadMock.mockClear());

  it('loads logs for an online Platform from a global resource route', () => {
    renderCitadel(
      <AppContext.Provider value={appContext(PlatformStatus.Online)}>
        <SwarmLogs
          platformId={platformId}
          resourceId="service-1"
          resource="service"
          capabilities={{
            canRead: true,
            canWrite: false,
            canExecute: false,
            canViewLogs: true,
            canInspect: false,
            canOpenTerminal: false,
            canPull: false,
            canManageNodeAgents: false,
          }}
        />
      </AppContext.Provider>,
    );

    expect(screen.getByText('service log')).toBeVisible();
    expect(useReadMock).toHaveBeenCalledWith(
      'getSwarmServiceLogs',
      { platformId, resourceId: 'service-1', query: { tail: 100 } },
      { enabled: true },
    );
  });

  it('does not request logs when the matching Platform is offline', () => {
    renderCitadel(
      <AppContext.Provider value={appContext(PlatformStatus.Offline)}>
        <SwarmLogs
          platformId={platformId}
          resourceId="service-1"
          resource="service"
          capabilities={{
            canRead: true,
            canWrite: false,
            canExecute: false,
            canViewLogs: true,
            canInspect: false,
            canOpenTerminal: false,
            canPull: false,
            canManageNodeAgents: false,
          }}
        />
      </AppContext.Provider>,
    );

    expect(screen.queryByText('service log')).not.toBeInTheDocument();
    expect(useReadMock).toHaveBeenCalledWith(
      'getSwarmServiceLogs',
      { platformId, resourceId: 'service-1', query: { tail: 100 } },
      { enabled: false },
    );
  });

  const capabilities = {
    canRead: true,
    canWrite: false,
    canExecute: false,
    canViewLogs: true,
    canInspect: false,
    canOpenTerminal: false,
    canPull: false,
    canManageNodeAgents: false,
  };
  const line =
    '2026-12-01T10:15:10Z com.docker.swarm.node.id=n1,com.docker.swarm.service.id=s1,com.docker.swarm.task.id=t1 ready';

  it.each([
    ['service', '[gateway.1] ready'],
    ['task', 'ready'],
  ] as const)('keeps Docker identifiers out of %s log lines', (resource, expected) => {
    useReadMock.mockReturnValue({ data: { data: { lines: [line], truncated: false } }, error: undefined });
    renderCitadel(
      <AppContext.Provider value={appContext(PlatformStatus.Online)}>
        <SwarmLogs
          platformId={platformId}
          resourceId="resource-1"
          resource={resource}
          tasks={[{ id: 't1', name: 'gateway.1' }]}
          capabilities={capabilities}
        />
      </AppContext.Provider>,
    );

    expect(screen.getByText(expected, { exact: true })).toBeVisible();
    expect(screen.queryByText(/com\.docker\.swarm/)).not.toBeInTheDocument();
  });

  it.each(['service', 'task'] as const)('leaves a bracketed prefix written by the app in %s logs', (resource) => {
    useReadMock.mockReturnValue({ data: { data: { lines: ['[INFO] started'], truncated: false } }, error: undefined });
    renderCitadel(
      <AppContext.Provider value={appContext(PlatformStatus.Online)}>
        <SwarmLogs platformId={platformId} resourceId="r" resource={resource} capabilities={capabilities} />
      </AppContext.Provider>,
    );
    expect(screen.getByText('[INFO] started')).toBeVisible();
  });
});
