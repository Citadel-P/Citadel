import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { RealtimeContext } from '@/lib/context/realtime-context';
import { RealtimeConnection, RealtimeConnectionState } from '@/lib/realtime-connection';
import { TabActionsScope, TabActionsSlot } from '@/components/custom/tab-actions';
import { ContainerExec, StackExec } from './container-exec';

vi.mock('@/lib/appearance/appearance-context', () => ({ useAppearance: () => ({ effectiveMode: 'light' }) }));
vi.mock('nanoid', () => ({ nanoid: () => 'terminal-session' }));
const clearBuffer = vi.fn();
vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    options = {};
    cols = 80;
    rows = 24;
    loadAddon() {}
    open() {}
    onData() {
      return { dispose() {} };
    }
    dispose() {}
    write() {}
    writeln() {}
    clear = clearBuffer;
    focus() {}
  },
}));
vi.mock('@xterm/addon-fit', () => ({
  FitAddon: class {
    fit() {}
  },
}));

function setup(stack = false, stackContainerId = '98e398dd0b80') {
  const handlers = new Map<string, (...args: unknown[]) => void>();
  const invoke = vi.fn().mockResolvedValue(undefined);
  const connection = {
    state: RealtimeConnectionState.Connected,
    on: (name: string, handler: (...args: unknown[]) => void) => handlers.set(name, handler),
    off: (name: string) => handlers.delete(name),
    invoke,
  } as unknown as RealtimeConnection;
  const joinGroup = vi.fn().mockResolvedValue(undefined);
  const leaveGroup = vi.fn().mockResolvedValue(undefined);
  const result = render(
    <RealtimeContext.Provider
      value={{
        groups: {
          connection,
          connectionState: RealtimeConnectionState.Connected,
          joinGroup,
          leaveGroup,
          isGroupLive: () => true,
          capacityGroups: new Set(),
          retryGroup: vi.fn(),
        },
        liveConnectionState: 'connected',
        retryConnection: async () => {},
      }}>
      {stack ? (
        <TabActionsScope>
          <TabActionsSlot />
          <StackExec stackId="stack" containerId={stackContainerId} toolbarStart={<span>nginx</span>} />
        </TabActionsScope>
      ) : (
        <ContainerExec containerId="eb2554d5-61e8-45b4-85b6-4276813ec6ce" />
      )}
    </RealtimeContext.Provider>,
  );
  return { ...result, user: userEvent.setup(), handlers, invoke, leaveGroup, joinGroup };
}

it('leaves the owned terminal group when the terminal view is closed', async () => {
  const f = setup();
  await f.user.click(screen.getByRole('button', { name: 'Connect' }));
  await waitFor(() =>
    expect(f.invoke).toHaveBeenCalledWith('StartExecProcess', expect.any(String), 'terminal-session', 'bash'),
  );
  const group = f.joinGroup.mock.calls[0][0];
  f.unmount();
  await waitFor(() => expect(f.leaveGroup).toHaveBeenCalledExactlyOnceWith(group));
  expect(f.handlers.has('ContainerExecClosed')).toBe(false);
});

it('leaves the owned terminal group when Disconnect is clicked', async () => {
  const f = setup();
  await f.user.click(screen.getByRole('button', { name: 'Connect' }));
  await f.user.click(await screen.findByRole('button', { name: 'Disconnect' }));
  await waitFor(() => expect(f.leaveGroup).toHaveBeenCalledExactlyOnceWith(f.joinGroup.mock.calls[0][0]));
  expect(screen.getByRole('button', { name: 'Connect' })).toBeVisible();
  expect(f.handlers.has('SendContainerExec')).toBe(false);
});

it('releases an expired terminal and allows reconnecting without affecting another session', async () => {
  const f = setup();
  await f.user.click(screen.getByRole('button', { name: 'Connect' }));
  await screen.findByRole('button', { name: 'Disconnect' });
  act(() => f.handlers.get('ContainerExecClosed')?.('another-terminal'));
  expect(screen.getByRole('button', { name: 'Disconnect' })).toBeVisible();
  expect(f.leaveGroup).not.toHaveBeenCalled();
  act(() => f.handlers.get('ContainerExecClosed')?.(f.joinGroup.mock.calls[0][0]));
  await screen.findByRole('button', { name: 'Connect' });
  await waitFor(() => expect(f.leaveGroup).toHaveBeenCalledTimes(1));
  await f.user.click(screen.getByRole('button', { name: 'Connect' }));
  await waitFor(() => expect(f.invoke.mock.calls.filter(([method]) => method === 'StartExecProcess')).toHaveLength(2));
});

it('keeps the approved full Stack ID in the subscription and the command', async () => {
  const full = '98e398dd0b80' + 'a'.repeat(52);
  const f = setup(true, full);
  await f.user.click(screen.getByRole('button', { name: 'Connect' }));
  await screen.findByRole('button', { name: 'Disconnect' });
  expect(f.joinGroup.mock.calls[0][0]).toBe(`container-exec:${full}:terminal-session`);
  expect(f.invoke).toHaveBeenCalledWith('StartStackExecProcess', 'stack', full, 'terminal-session', 'bash');
});

it('waits for the Stack shell to start and lets the user retry a failed launch with sh', async () => {
  const f = setup(true);
  let failStart!: (error: Error) => void;
  f.invoke.mockReturnValueOnce(
    new Promise<void>((_, reject) => {
      failStart = reject;
    }),
  );
  const shell = screen.getByRole('combobox', { name: 'Shell' });
  expect(screen.getByText('Ready to connect')).toBeVisible();
  await f.user.click(screen.getByRole('button', { name: 'Connect' }));
  await waitFor(() =>
    expect(f.invoke).toHaveBeenCalledWith('StartStackExecProcess', 'stack', '98e398dd0b80', 'terminal-session', 'bash'),
  );
  expect(screen.getByRole('status')).toHaveTextContent('Connecting');
  expect(shell).toBeDisabled();
  await act(async () => failStart(new Error('bash is unavailable')));
  await waitFor(() => expect(f.leaveGroup).toHaveBeenCalledTimes(1));
  expect(screen.getByRole('status')).toHaveTextContent('Failed');
  await f.user.click(shell);
  await f.user.click(await screen.findByRole('option', { name: 'sh' }));
  await f.user.click(screen.getByRole('button', { name: 'Connect' }));
  await screen.findByRole('button', { name: 'Disconnect' });
  expect(f.invoke).toHaveBeenCalledWith('StartStackExecProcess', 'stack', '98e398dd0b80', 'terminal-session', 'sh');
  expect(screen.getByRole('status')).toHaveTextContent('Connected');
  f.invoke.mockClear();
  clearBuffer.mockClear();
  await f.user.click(screen.getByRole('button', { name: 'Clear terminal' }));
  expect(clearBuffer).toHaveBeenCalledOnce();
  expect(f.invoke).not.toHaveBeenCalled();
  expect(f.leaveGroup).toHaveBeenCalledTimes(1);
});

it('ignores a late shell start after cancelling the connection', async () => {
  const f = setup(true);
  let completeStart!: () => void;
  f.invoke.mockReturnValueOnce(
    new Promise<void>((resolve) => {
      completeStart = resolve;
    }),
  );
  await f.user.click(screen.getByRole('button', { name: 'Connect' }));
  await waitFor(() => expect(f.invoke).toHaveBeenCalledOnce());
  await f.user.click(screen.getByRole('button', { name: 'Cancel' }));
  await act(async () => completeStart());
  expect(screen.getByRole('button', { name: 'Connect' })).toBeEnabled();
  expect(f.leaveGroup).toHaveBeenCalledOnce();
  expect(f.invoke).toHaveBeenCalledOnce();
});
