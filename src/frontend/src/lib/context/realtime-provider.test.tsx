import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { RealtimeConnection, RealtimeConnectionState } from '@/lib/realtime-connection';
import { ComponentProps, PropsWithChildren, StrictMode, useCallback, useEffect, useState } from 'react';
import { AuthContext, AuthContextValue } from '@/features/auth/auth-context';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { FakeRealtimeConnection } from '@/test/fakes/realtime';
import { FakeWebSocket } from '@/test/fakes/websocket';
import { RealtimeProvider } from './realtime-provider';
import { QueryClient, QueryClientProvider, useQuery } from '@tanstack/react-query';
import { RealtimeContextType, useRealtimeContext } from './realtime-context';
import { LiveConnectionIndicator } from '@/layout/live-connection-indicator';

const authValue: AuthContextValue = {
  accessToken: 'access-token',
  isAuthenticated: true,
  isAuthReady: true,
  isPending: false,
  validationErrors: undefined,
  logout: () => {},
  login: async () => undefined,
  completeLogin: () => {},
};

function GroupSubscriber({ name }: { name: string }) {
  const setupEventListeners = useCallback(() => {}, []);
  const removeEventListeners = useCallback(() => {}, []);
  const { isConnected } = useRealtimeGroup({
    groupName: name,
    setupEventListeners,
    removeEventListeners,
  });

  return <span>{isConnected ? 'connected' : 'disconnected'}</span>;
}

function EventSubscriber({ name }: { name: string }) {
  const [message, setMessage] = useState('waiting');
  const handleEvent = useCallback((value: string) => setMessage(value), []);
  const setupEventListeners = useCallback(
    (hub: RealtimeConnection) => hub.on('StreamEvent', handleEvent),
    [handleEvent],
  );
  const removeEventListeners = useCallback(
    (hub: RealtimeConnection) => hub.off('StreamEvent', handleEvent),
    [handleEvent],
  );
  const { isConnected } = useRealtimeGroup({
    groupName: name,
    setupEventListeners,
    removeEventListeners,
  });

  return (
    <>
      <span>{isConnected ? 'connected' : 'disconnected'}</span>
      <span>{message}</span>
    </>
  );
}

function MultiGroupEventSubscriber({ names }: { names: string[] }) {
  const [message, setMessage] = useState('waiting');
  const handleEvent = useCallback((value: string) => setMessage(value), []);
  const setupEventListeners = useCallback(
    (hub: RealtimeConnection) => hub.on('StreamEvent', handleEvent),
    [handleEvent],
  );
  const removeEventListeners = useCallback(
    (hub: RealtimeConnection) => hub.off('StreamEvent', handleEvent),
    [handleEvent],
  );
  const { isConnected } = useRealtimeGroup({
    groupName: names,
    setupEventListeners,
    removeEventListeners,
  });

  return (
    <>
      <span>{isConnected ? 'connected' : 'disconnected'}</span>
      <span>{message}</span>
    </>
  );
}

function RealtimeTestRoot({
  children,
  fake,
  queryClient,
  connectionFactory,
  startConnection,
  realtimeTransport,
  webSocketFactory,
}: PropsWithChildren<{
  fake: FakeRealtimeConnection;
  queryClient?: QueryClient;
  connectionFactory?: ComponentProps<typeof RealtimeProvider>['connectionFactory'];
  startConnection?: ComponentProps<typeof RealtimeProvider>['startConnection'];
  realtimeTransport?: ComponentProps<typeof RealtimeProvider>['realtimeTransport'];
  webSocketFactory?: ComponentProps<typeof RealtimeProvider>['webSocketFactory'];
}>) {
  const [defaultQueryClient] = useState(
    () =>
      new QueryClient({
        defaultOptions: {
          queries: { retry: false },
          mutations: { retry: false },
        },
      }),
  );

  return (
    <QueryClientProvider client={queryClient ?? defaultQueryClient}>
      <AuthContext.Provider value={authValue}>
        <RealtimeProvider
          connectionFactory={connectionFactory ?? (webSocketFactory ? undefined : () => fake.asRealtimeConnection())}
          startConnection={startConnection ?? ((connection) => connection.start())}
          realtimeTransport={realtimeTransport ?? 'WebSocketV1'}
          webSocketFactory={webSocketFactory}>
          {children}
        </RealtimeProvider>
      </AuthContext.Provider>
    </QueryClientProvider>
  );
}

function LiveQuerySubscriber({
  queryFn,
  queryKey = 'getContainerStats',
}: {
  queryFn: () => Promise<string>;
  queryKey?: string;
}) {
  const { data } = useQuery({
    queryKey: [queryKey, { id: 'resource-1' }],
    queryFn,
    staleTime: Infinity,
  });

  return <span>{data ?? 'loading'}</span>;
}

function ConnectionStatusProbe({ onContext }: { onContext?: (context: RealtimeContextType) => void }) {
  const context = useRealtimeContext();

  useEffect(() => {
    onContext?.(context);
  }, [context, onContext]);

  return (
    <>
      <span data-testid="live-state">{context.liveConnectionState}</span>
      <span data-testid="interrupted-at">{context.interruptedAt ?? 'none'}</span>
    </>
  );
}

describe('RealtimeProvider', () => {
  it.each(['injected', 'native'])(
    'does not show an outage while discovering and starting WebSocketV1 (%s)',
    async (adapter) => {
      const fake = new FakeRealtimeConnection();
      const socket = new FakeWebSocket();
      const startGate = deferred<void>();
      fake.start.mockImplementation(async () => {
        await startGate.promise;
        fake.state = RealtimeConnectionState.Connected;
      });
      const factory = vi.fn(() => fake.asRealtimeConnection());
      const queryClient = new QueryClient();
      const observedStates: string[] = [];
      const provider = (realtimeTransport?: string) => (
        <QueryClientProvider client={queryClient}>
          <AuthContext.Provider value={authValue}>
            <RealtimeProvider
              realtimeTransport={realtimeTransport}
              connectionFactory={adapter === 'injected' ? factory : undefined}
              startConnection={(connection) => connection.start()}
              webSocketFactory={() => socket.asWebSocket()}>
              <ConnectionStatusProbe onContext={(context) => observedStates.push(context.liveConnectionState)} />
              <LiveConnectionIndicator />
            </RealtimeProvider>
          </AuthContext.Provider>
        </QueryClientProvider>
      );
      const view = render(provider());
      expect(screen.getByTestId('live-state')).toHaveTextContent('connecting');
      expect(screen.queryByRole('button', { name: /Retry live updates/ })).not.toBeInTheDocument();
      expect(factory).not.toHaveBeenCalled();

      view.rerender(provider('WebSocketV1'));
      expect(screen.getByTestId('live-state')).toHaveTextContent('connecting');
      expect(screen.getByTestId('interrupted-at')).toHaveTextContent('none');
      act(() => {
        if (adapter === 'injected') startGate.resolve();
        else socket.message({ protocolVersion: 1, kind: 'subscribed' });
      });
      await waitFor(() => expect(screen.getByTestId('live-state')).toHaveTextContent('connected'));
      expect(observedStates).not.toContain('disconnected');
      expect(screen.queryByRole('button', { name: /Retry live updates/ })).not.toBeInTheDocument();
    },
  );

  it('still reports unavailable when the server declares an unsupported transport', () => {
    render(
      <RealtimeTestRoot fake={new FakeRealtimeConnection()} realtimeTransport="None">
        <ConnectionStatusProbe />
        <LiveConnectionIndicator />
      </RealtimeTestRoot>,
    );
    expect(screen.getByTestId('live-state')).toHaveTextContent('disconnected');
    expect(screen.getByRole('button', { name: /Retry live updates/ })).toBeVisible();
  });

  it('reports the initial connection and established reconnect lifecycle', async () => {
    const fake = new FakeRealtimeConnection();
    const startGate = deferred<void>();
    fake.start.mockImplementation(async () => {
      await startGate.promise;
      fake.state = RealtimeConnectionState.Connected;
    });

    render(
      <RealtimeTestRoot fake={fake}>
        <ConnectionStatusProbe />
      </RealtimeTestRoot>,
    );

    expect(screen.getByTestId('live-state')).toHaveTextContent('connecting');
    startGate.resolve();
    await waitFor(() => expect(screen.getByTestId('live-state')).toHaveTextContent('connected'));

    act(() => {
      fake.reconnecting();
    });
    expect(screen.getByTestId('live-state')).toHaveTextContent('reconnecting');
    expect(screen.getByTestId('interrupted-at')).not.toHaveTextContent('none');

    act(() => {
      fake.closed();
    });
    expect(screen.getByTestId('live-state')).toHaveTextContent('disconnected');
  });

  it('distinguishes browser offline and waits for realtime reconnection before reporting recovery', async () => {
    const fake = new FakeRealtimeConnection();
    render(
      <RealtimeTestRoot fake={fake}>
        <ConnectionStatusProbe />
      </RealtimeTestRoot>,
    );

    await waitFor(() => expect(screen.getByTestId('live-state')).toHaveTextContent('connected'));

    Object.defineProperty(window.navigator, 'onLine', {
      configurable: true,
      value: false,
    });
    act(() => {
      window.dispatchEvent(new Event('offline'));
      fake.reconnecting();
    });
    expect(screen.getByTestId('live-state')).toHaveTextContent('offline');

    Object.defineProperty(window.navigator, 'onLine', {
      configurable: true,
      value: true,
    });
    act(() => {
      window.dispatchEvent(new Event('online'));
    });
    expect(screen.getByTestId('live-state')).toHaveTextContent('reconnecting');

    act(() => {
      fake.reconnected();
    });
    await waitFor(() => expect(screen.getByTestId('live-state')).toHaveTextContent('connected'));
  });

  it('uses one fresh connection for concurrent manual retries', async () => {
    const first = new FakeRealtimeConnection();
    const second = new FakeRealtimeConnection();
    const retryGate = deferred<void>();
    second.start.mockImplementation(async () => {
      await retryGate.promise;
      second.state = RealtimeConnectionState.Connected;
    });

    const factory = vi
      .fn()
      .mockReturnValueOnce(first.asRealtimeConnection())
      .mockReturnValueOnce(second.asRealtimeConnection());
    let context: RealtimeContextType | undefined;

    render(
      <RealtimeTestRoot fake={first} connectionFactory={factory} queryClient={new QueryClient()}>
        <ConnectionStatusProbe onContext={(value) => (context = value)} />
      </RealtimeTestRoot>,
    );

    await waitFor(() => expect(screen.getByTestId('live-state')).toHaveTextContent('connected'));
    act(() => {
      first.closed();
    });
    expect(screen.getByTestId('live-state')).toHaveTextContent('disconnected');

    let firstRetry!: Promise<void>;
    let secondRetry!: Promise<void>;
    act(() => {
      firstRetry = context!.retryConnection();
      secondRetry = context!.retryConnection();
    });

    expect(firstRetry).toBe(secondRetry);
    await waitFor(() => expect(second.start).toHaveBeenCalledOnce());
    expect(factory).toHaveBeenCalledTimes(2);

    retryGate.resolve();
    await act(async () => {
      await firstRetry;
    });
    expect(screen.getByTestId('live-state')).toHaveTextContent('connected');
  });

  it('keeps the disconnected state when a manual retry fails', async () => {
    const first = new FakeRealtimeConnection();
    const second = new FakeRealtimeConnection();
    second.start.mockRejectedValue(new Error('Core unavailable'));

    const factory = vi
      .fn()
      .mockReturnValueOnce(first.asRealtimeConnection())
      .mockReturnValueOnce(second.asRealtimeConnection());
    let context: RealtimeContextType | undefined;

    render(
      <RealtimeTestRoot fake={first} connectionFactory={factory}>
        <ConnectionStatusProbe onContext={(value) => (context = value)} />
      </RealtimeTestRoot>,
    );

    await waitFor(() => expect(screen.getByTestId('live-state')).toHaveTextContent('connected'));
    act(() => {
      first.closed();
    });

    await act(async () => {
      await expect(context!.retryConnection()).rejects.toThrow('Core unavailable');
    });

    expect(second.start).toHaveBeenCalledOnce();
    expect(screen.getByTestId('live-state')).toHaveTextContent('disconnected');
  });

  it('does not publish an outage while replacing a connection after token rotation', async () => {
    const first = new FakeRealtimeConnection();
    const second = new FakeRealtimeConnection();
    const factory = vi
      .fn()
      .mockReturnValueOnce(first.asRealtimeConnection())
      .mockReturnValueOnce(second.asRealtimeConnection());
    const observedStates: string[] = [];

    function TokenRotationRoot() {
      const [token, setToken] = useState('token-1');
      return (
        <QueryClientProvider client={new QueryClient()}>
          <AuthContext.Provider value={{ ...authValue, accessToken: token }}>
            <RealtimeProvider
              connectionFactory={factory}
              startConnection={(candidate) => candidate.start()}
              realtimeTransport="WebSocketV1">
              <ConnectionStatusProbe onContext={(value) => observedStates.push(value.liveConnectionState)} />
              <button onClick={() => setToken('token-2')}>rotate token</button>
            </RealtimeProvider>
          </AuthContext.Provider>
        </QueryClientProvider>
      );
    }

    render(<TokenRotationRoot />);
    await waitFor(() => expect(screen.getByTestId('live-state')).toHaveTextContent('connected'));
    observedStates.length = 0;

    fireEvent.click(screen.getByRole('button', { name: 'rotate token' }));
    await waitFor(() => expect(second.start).toHaveBeenCalledOnce());
    await waitFor(() => expect(screen.getByTestId('live-state')).toHaveTextContent('connected'));

    expect(observedStates).not.toContain('disconnected');
    expect(observedStates).not.toContain('reconnecting');
    expect(observedStates).not.toContain('offline');
  });

  it('removes browser lifecycle listeners when disposed', async () => {
    const fake = new FakeRealtimeConnection();
    const addListener = vi.spyOn(window, 'addEventListener');
    const removeListener = vi.spyOn(window, 'removeEventListener');
    const view = render(
      <RealtimeTestRoot fake={fake}>
        <ConnectionStatusProbe />
      </RealtimeTestRoot>,
    );

    await waitFor(() => expect(screen.getByTestId('live-state')).toHaveTextContent('connected'));
    const offlineHandler = addListener.mock.calls.find(([eventName]) => eventName === 'offline')?.[1];
    const onlineHandler = addListener.mock.calls.find(([eventName]) => eventName === 'online')?.[1];

    view.unmount();

    expect(removeListener).toHaveBeenCalledWith('offline', offlineHandler);
    expect(removeListener).toHaveBeenCalledWith('online', onlineHandler);
  });

  it('joins a shared group once and leaves it after the last subscriber unmounts', async () => {
    const fake = new FakeRealtimeConnection();

    function Subscribers() {
      const [secondVisible, setSecondVisible] = useState(true);
      const [firstVisible, setFirstVisible] = useState(true);

      return (
        <>
          {firstVisible && <EventSubscriber name="Stacks:1" />}
          {secondVisible && <EventSubscriber name="Stacks:1" />}
          <button onClick={() => setSecondVisible(false)}>remove second</button>
          <button onClick={() => setFirstVisible(false)}>remove first</button>
        </>
      );
    }

    const { user } = setupUser();
    render(
      <RealtimeTestRoot fake={fake}>
        <Subscribers />
      </RealtimeTestRoot>,
    );

    await waitFor(() => {
      expect(screen.getAllByText('connected')).toHaveLength(2);
    });
    expect(fake.invoke).toHaveBeenCalledTimes(1);
    expect(fake.invoke).toHaveBeenLastCalledWith('JoinGroup', 'Stacks:1');

    await user.click(screen.getByRole('button', { name: 'remove second' }));
    expect(fake.invoke).toHaveBeenCalledTimes(1);

    expect(fake.listenerCount('StreamEvent')).toBe(1);
    act(() => fake.emit('StreamEvent', 'still receiving'));
    expect(await screen.findByText('still receiving')).toBeVisible();

    await user.click(screen.getByRole('button', { name: 'remove first' }));
    await waitFor(() => {
      expect(fake.invoke).toHaveBeenLastCalledWith('LeaveGroup', 'Stacks:1');
      expect(fake.listenerCount('StreamEvent')).toBe(0);
    });
  });

  it('rejoins active groups after a reconnect', async () => {
    const fake = new FakeRealtimeConnection();
    render(
      <RealtimeTestRoot fake={fake}>
        <GroupSubscriber name="Builds:2" />
      </RealtimeTestRoot>,
    );

    await screen.findByText('connected');

    act(() => {
      fake.reconnecting();
    });
    await screen.findByText('disconnected');

    act(() => {
      fake.reconnected();
    });

    await screen.findByText('connected');
    await waitFor(() => {
      const joins = fake.invoke.mock.calls.filter(([method, group]) => method === 'JoinGroup' && group === 'Builds:2');
      expect(joins).toHaveLength(2);
    });
  });

  it('retains an active group when one rejoin attempt fails', async () => {
    const fake = new FakeRealtimeConnection();
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});

    render(
      <RealtimeTestRoot fake={fake}>
        <GroupSubscriber name="Builds:retry" />
      </RealtimeTestRoot>,
    );

    await screen.findByText('connected');
    fake.invoke.mockRejectedValueOnce(new Error('temporary rejoin failure'));

    act(() => {
      fake.reconnecting();
      fake.reconnected();
    });

    await waitFor(() => {
      const joins = fake.invoke.mock.calls.filter(
        ([method, group]) => method === 'JoinGroup' && group === 'Builds:retry',
      );
      expect(joins).toHaveLength(2);
    });

    act(() => {
      fake.reconnecting();
      fake.reconnected();
    });

    await waitFor(() => {
      const joins = fake.invoke.mock.calls.filter(
        ([method, group]) => method === 'JoinGroup' && group === 'Builds:retry',
      );
      expect(joins).toHaveLength(3);
    });
    consoleError.mockRestore();
  });

  it.each(['initial', 'rejoin'])('keeps a capacity rejection scoped without retrying the %s join', async (when) => {
    const fake = new FakeRealtimeConnection();
    const failed = () => fake.invoke.mockRejectedValueOnce(new Error('Realtime snapshot limit exceeded'));
    if (when === 'initial') failed();
    render(
      <RealtimeTestRoot fake={fake}>
        <GroupSubscriber name="platforms" />
      </RealtimeTestRoot>,
    );
    await waitFor(() => expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', 'platforms'));
    if (when === 'rejoin') await screen.findByText('connected');
    vi.useFakeTimers();
    try {
      if (when === 'rejoin') {
        failed();
        await act(async () => {
          fake.reconnecting();
          fake.reconnected();
        });
      }
      await act(async () => {
        await vi.advanceTimersByTimeAsync(20000);
      });
      const joins = fake.invoke.mock.calls.filter(([method]) => method === 'JoinGroup');
      expect(joins).toHaveLength(when === 'initial' ? 1 : 2);
      expect(fake.stop).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it.each(['listStacks', 'getEdgeAgentStatus', 'getBuildAgentPoolEdgeStatus'])(
    'refreshes active %s once after reconnecting',
    async (queryKey) => {
      const fake = new FakeRealtimeConnection();
      const queryClient = new QueryClient({
        defaultOptions: {
          queries: { retry: false },
          mutations: { retry: false },
        },
      });
      const queryFn = vi.fn().mockResolvedValueOnce('initial').mockResolvedValueOnce('caught-up');

      render(
        <RealtimeTestRoot fake={fake} queryClient={queryClient}>
          <LiveQuerySubscriber queryFn={queryFn} queryKey={queryKey} />
        </RealtimeTestRoot>,
      );

      expect(await screen.findByText('initial')).toBeInTheDocument();
      expect(queryFn).toHaveBeenCalledTimes(1);

      act(() => {
        fake.reconnecting();
        fake.reconnected();
      });

      expect(await screen.findByText('caught-up')).toBeInTheDocument();
      expect(queryFn).toHaveBeenCalledTimes(2);
    },
  );

  it.each([
    'getPlatformSecurity',
    'getHostUpdates',
    'getSwarmNodeAgentCoverage',
    'getAlertEvent',
    'listAlertEvents',
    'getCurrentProfile',
    'getInstanceSecurity',
    'getAgentSetup',
    'getBuildAgentPoolAgentSetup',
    'getEdgeAgentStatus',
    'getBuildAgentPoolEdgeStatus',
  ])('does not reuse a pending first %s read across a reconnect', async (queryKey) => {
    const fake = new FakeRealtimeConnection();
    const first = deferred<string>();
    const read = vi.fn().mockReturnValueOnce(first.promise).mockResolvedValue('new session');
    render(
      <RealtimeTestRoot fake={fake}>
        <GroupSubscriber name="platforms" />
        <LiveQuerySubscriber queryFn={read} queryKey={queryKey} />
      </RealtimeTestRoot>,
    );
    await screen.findByText('connected');
    expect(read).toHaveBeenCalledOnce();
    const join = deferred<void>();
    fake.invoke.mockImplementationOnce(() => join.promise);
    await act(async () => {
      fake.reconnecting();
      fake.reconnected();
    });
    await act(async () => first.resolve('old session'));
    expect(await screen.findByText('new session')).toBeVisible();
    await act(async () => join.resolve());
    expect(read).toHaveBeenCalledTimes(2);
  });

  it('refreshes service-account limits on connection and after Core restarts', async () => {
    const fake = new FakeRealtimeConnection();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(['getServiceAccountLimits', { id: 'resource-1' }], 'cached limits');
    const queryFn = vi.fn().mockResolvedValueOnce('running limits').mockResolvedValueOnce('restarted limits');
    render(
      <RealtimeTestRoot fake={fake} queryClient={queryClient}>
        <LiveQuerySubscriber queryFn={queryFn} queryKey="getServiceAccountLimits" />
      </RealtimeTestRoot>,
    );
    expect(await screen.findByText('running limits')).toBeVisible();
    expect(queryFn).toHaveBeenCalledTimes(1);
    act(() => fake.reconnecting());
    expect(screen.getByText('running limits')).toBeVisible();
    expect(queryFn).toHaveBeenCalledTimes(1);
    act(() => fake.reconnected());
    expect(await screen.findByText('restarted limits')).toBeVisible();
    expect(queryFn).toHaveBeenCalledTimes(2);
  });

  it('refreshes the database snapshot on connection and after Core restarts', async () => {
    const fake = new FakeRealtimeConnection();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(['getDatabaseConnections', { id: 'resource-1' }], 'cached limits');
    const queryFn = vi.fn().mockResolvedValueOnce('running limits').mockResolvedValueOnce('restarted limits');
    render(
      <RealtimeTestRoot fake={fake} queryClient={queryClient}>
        <LiveQuerySubscriber queryFn={queryFn} queryKey="getDatabaseConnections" />
      </RealtimeTestRoot>,
    );
    expect(await screen.findByText('running limits')).toBeVisible();
    expect(queryFn).toHaveBeenCalledTimes(1);
    act(() => fake.reconnecting());
    expect(screen.getByText('running limits')).toBeVisible();
    expect(queryFn).toHaveBeenCalledTimes(1);
    act(() => fake.reconnected());
    expect(await screen.findByText('restarted limits')).toBeVisible();
    expect(queryFn).toHaveBeenCalledTimes(2);
  });

  it('replaces an in-flight host package read when a security count arrives', async () => {
    const fake = new FakeRealtimeConnection();
    const first = deferred<string>();
    const read = vi.fn().mockReturnValueOnce(first.promise).mockResolvedValue('new count');
    render(
      <RealtimeTestRoot fake={fake}>
        <GroupSubscriber name="platforms" />
        <LiveQuerySubscriber queryFn={read} queryKey="getHostUpdates" />
      </RealtimeTestRoot>,
    );
    await screen.findByText('connected');
    act(() =>
      fake.emit('PlatformUpdated', {
        id: 'resource-1',
        platformDescriptor: { $type: 'Docker', hostUpdates: { securityCount: 2 } },
      }),
    );
    await act(async () => first.resolve('old count'));
    expect(await screen.findByText('new count')).toBeVisible();
  });

  it('refreshes an open override list only when the Platform policy revision advances', async () => {
    const fake = new FakeRealtimeConnection();
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const read = vi
      .fn()
      .mockResolvedValueOnce({ data: { revision: 1 } })
      .mockResolvedValueOnce({ data: { revision: 2 } });
    function OverrideList() {
      const { data } = useQuery({ queryKey: ['listPlatformWorkloadOverrides', { id: 'p1' }], queryFn: read });
      return <span>Revision {data?.data.revision}</span>;
    }
    render(
      <RealtimeTestRoot fake={fake} queryClient={client}>
        <OverrideList />
      </RealtimeTestRoot>,
    );
    expect(await screen.findByText('Revision 1')).toBeVisible();
    act(() => fake.emit('PlatformUpdated', { id: 'other', policyRevision: 2 }));
    act(() => fake.emit('PlatformUpdated', { id: 'p1', policyRevision: 1 }));
    act(() => fake.emit('PlatformUpdated', { id: 'p1', policyRevision: 2 }));
    expect(await screen.findByText('Revision 2')).toBeVisible();
    expect(read).toHaveBeenCalledTimes(2);
  });

  it('refreshes application info on connection, release changes, and reconnect', async () => {
    const fake = new FakeRealtimeConnection();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(['getApplicationInfo', { id: 'resource-1' }], 'initial');
    const queryFn = vi
      .fn()
      .mockResolvedValueOnce('connected snapshot')
      .mockResolvedValueOnce('new release')
      .mockResolvedValueOnce('updates disabled');
    render(
      <RealtimeTestRoot fake={fake} queryClient={queryClient}>
        <LiveQuerySubscriber queryFn={queryFn} queryKey="getApplicationInfo" />
      </RealtimeTestRoot>,
    );
    expect(await screen.findByText('connected snapshot')).toBeVisible();
    expect(queryFn).toHaveBeenCalledTimes(1);
    act(() => fake.emit('ApplicationInfoChanged'));
    expect(await screen.findByText('new release')).toBeVisible();
    expect(queryFn).toHaveBeenCalledTimes(2);
    act(() => {
      fake.reconnecting();
      fake.reconnected();
    });
    expect(await screen.findByText('updates disabled')).toBeVisible();
    expect(queryFn).toHaveBeenCalledTimes(3);
  });

  it.each([
    ['getAgentUpdates', 'ApplicationInfoChanged'],
    ['getAgentUpdates', 'InstallationSettingsChanged'],
    ['getAgentUpdateOperation', 'ApplicationInfoChanged'],
    ['getAgentUpdateOperation', 'InstallationSettingsChanged'],
    ['getInstanceUpdates', 'ApplicationInfoChanged'],
    ['getInstanceUpdates', 'InstallationSettingsChanged'],
    ['getInstallationSettings', 'InstallationSettingsChanged'],
    ['getInstanceTools', 'InstanceToolsChanged'],
    ['getSopsAvailability', 'InstanceToolsChanged'],
    ['getActivity', 'InstanceToolsChanged'],
    ['listActivities', 'InstanceToolsChanged'],
    ['getInstanceSecurity', 'InstallationSettingsChanged'],
    ['getInstanceRestart', 'InstallationSettingsChanged'],
    ['listActivities', 'InstallationSettingsChanged'],
    ['getApplicationInfo', 'InstallationSettingsChanged'],
    ['getProfileMfaStatus', 'InstallationSettingsChanged'],
  ])('reconciles %s on connection, %s, and reconnect', async (queryKey, event) => {
    const fake = new FakeRealtimeConnection();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData([queryKey, { id: 'resource-1' }], 'cached before subscription');
    const queryFn = vi
      .fn()
      .mockResolvedValueOnce('connected snapshot')
      .mockResolvedValueOnce('changed from another browser')
      .mockResolvedValueOnce('missed while disconnected');
    render(
      <RealtimeTestRoot fake={fake} queryClient={queryClient}>
        <LiveQuerySubscriber queryFn={queryFn} queryKey={queryKey} />
      </RealtimeTestRoot>,
    );
    expect(await screen.findByText('connected snapshot')).toBeVisible();
    act(() => fake.emit(event));
    expect(await screen.findByText('changed from another browser')).toBeVisible();
    act(() => {
      fake.reconnecting();
      fake.reconnected();
    });
    expect(await screen.findByText('missed while disconnected')).toBeVisible();
    expect(queryFn).toHaveBeenCalledTimes(3);
  });

  it.each(['listStacks', 'getActivity', 'getServiceAccountLimits', 'getInstanceSecurity'])(
    'does not refetch inactive %s after reconnecting',
    async (resource) => {
      const fake = new FakeRealtimeConnection();
      const queryClient = new QueryClient({
        defaultOptions: {
          queries: { retry: false },
          mutations: { retry: false },
        },
      });
      const queryKey = [resource, { id: 'resource-1' }];
      const queryFn = vi.fn().mockResolvedValue('cached');
      await queryClient.fetchQuery({ queryKey, queryFn, staleTime: Infinity });

      render(
        <RealtimeTestRoot fake={fake} queryClient={queryClient}>
          <ConnectionStatusProbe />
        </RealtimeTestRoot>,
      );
      await waitFor(() => expect(screen.getByTestId('live-state')).toHaveTextContent('connected'));

      act(() => {
        fake.reconnecting();
        fake.reconnected();
      });

      await waitFor(() => expect(queryClient.getQueryState(queryKey)?.isInvalidated).toBe(true));
      expect(queryFn).toHaveBeenCalledOnce();
    },
  );

  it('does not report a failed group join as connected', async () => {
    const fake = new FakeRealtimeConnection();
    fake.invoke.mockRejectedValueOnce(new Error('join failed'));
    const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {});

    render(
      <RealtimeTestRoot fake={fake}>
        <GroupSubscriber name="Alerts" />
      </RealtimeTestRoot>,
    );

    await waitFor(() => {
      expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', 'Alerts');
    });
    expect(screen.getByText('disconnected')).toBeInTheDocument();
    expect(consoleError).toHaveBeenCalledWith('JoinGroup failed:', expect.any(Error));
  });

  it('preserves event listeners during StrictMode effect replay', async () => {
    const fake = new FakeRealtimeConnection();

    render(
      <RealtimeTestRoot fake={fake}>
        <StrictMode>
          <EventSubscriber name="container-log:0123456789ab" />
        </StrictMode>
      </RealtimeTestRoot>,
    );

    await screen.findByText('connected');
    expect(fake.listenerCount('StreamEvent')).toBe(1);

    act(() => {
      fake.emit('StreamEvent', 'streamed');
    });

    expect(await screen.findByText('streamed')).toBeInTheDocument();
  });

  it('adapts Rust events without a resource invalidation policy', async () => {
    const fake = new FakeRealtimeConnection();
    const socket = new FakeWebSocket();
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
    const rendered = render(
      <RealtimeTestRoot
        fake={fake}
        queryClient={queryClient}
        realtimeTransport="WebSocketV1"
        startConnection={(connection) => connection.start()}
        webSocketFactory={() => socket.asWebSocket()}>
        <ConnectionStatusProbe />
      </RealtimeTestRoot>,
    );
    act(() => socket.emit('open', new Event('open')));
    expect(JSON.parse(socket.send.mock.calls[0][0])).toEqual({
      protocolVersion: 1,
      kind: 'subscribe',
      clientMode: 'groups',
      accessToken: 'access-token',
    });
    act(() => socket.message({ protocolVersion: 1, kind: 'subscribed' }));
    await waitFor(() => expect(screen.getByTestId('live-state')).toHaveTextContent('connected'));
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['getApplicationInfo'] });
    invalidate.mockClear();
    act(() => socket.message({ protocolVersion: 1, kind: 'event', target: 'LicenseStateChanged', arguments: [] }));
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ['getLicenseEntitlements'] });
    invalidate.mockClear();
    act(() => socket.message({ protocolVersion: 1, resourceType: 'Registry', eventKind: 'registryChanged' }));
    expect(invalidate).not.toHaveBeenCalled();
    rendered.unmount();
    expect(socket.close).toHaveBeenCalled();
  });

  it('uses one listener while joining and leaving multiple groups', async () => {
    const fake = new FakeRealtimeConnection();
    const names = ['swarm-services:platform-1', 'swarm-services:platform-2'];

    function ToggleSubscriber() {
      const [visible, setVisible] = useState(true);
      return (
        <>
          {visible && <MultiGroupEventSubscriber names={names} />}
          <button onClick={() => setVisible(false)}>remove multi-group subscriber</button>
        </>
      );
    }

    render(
      <RealtimeTestRoot fake={fake}>
        <ToggleSubscriber />
      </RealtimeTestRoot>,
    );

    await screen.findByText('connected');
    expect(fake.listenerCount('StreamEvent')).toBe(1);
    expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', names[0]);
    expect(fake.invoke).toHaveBeenCalledWith('JoinGroup', names[1]);

    act(() => fake.emit('StreamEvent', 'multi-group-event'));
    expect(await screen.findByText('multi-group-event')).toBeInTheDocument();

    fireEvent.click(screen.getByRole('button', { name: 'remove multi-group subscriber' }));
    await waitFor(() => {
      expect(fake.invoke).toHaveBeenCalledWith('LeaveGroup', names[0]);
      expect(fake.invoke).toHaveBeenCalledWith('LeaveGroup', names[1]);
    });
    expect(fake.listenerCount('StreamEvent')).toBe(0);
  });
});

function setupUser() {
  const user = {
    click: async (element: Element) => {
      await act(async () => {
        element.dispatchEvent(new MouseEvent('click', { bubbles: true }));
      });
    },
  };

  return { user };
}

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });

  return { promise, resolve, reject };
}
