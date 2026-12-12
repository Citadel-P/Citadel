import { ReactNode, useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { RealtimeConnection, RealtimeConnectionState } from '@/lib/realtime-connection';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { useAppearance } from '@/lib/appearance/appearance-context';
import { TabActions } from '@/components/custom/tab-actions';
import { StateIndicator } from '@/components/custom/state-indicator';
import { cn, normalizeContainerReference, normalizeDockerId } from '@/lib/utils';
import { nanoid } from 'nanoid';
import '@xterm/xterm/css/xterm.css';
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Eraser, Power, PowerOff, SquareTerminal } from 'lucide-react';
import { Button } from '@/components/ui/button';

type Shell = 'bash' | 'sh';

interface ShellOption {
  label: string;
  value: Shell;
}

interface ExecTerminalProps {
  terminalRef: React.RefObject<HTMLDivElement | null>;
  shell: Shell;
  setShell: (shell: Shell) => void;
  status: 'Disconnected' | 'Connecting' | 'Connected' | 'Closed' | 'Failed';
  clearTerminal: () => void;
  disabled?: boolean;
  toolbarStart?: ReactNode;
  toggleConnection: () => void;
}

interface UseContainerExecOptions {
  containerId?: string;
  disabled?: boolean;
  deploymentId?: string;
  stackId?: string;
  swarmTask?: { platformId: string; taskId: string };
  methodNames?: {
    sendExecInput?: string;
    resizeExec?: string;
    startExecProcess?: string;
  };
}

const SHELLS: ShellOption[] = [
  { label: 'bash', value: 'bash' },
  { label: 'sh', value: 'sh' },
];

const THEMES = {
  light: {
    background: '#f7f8f9',
    foreground: '#24292e',
    cursor: '#24292e',
    selectionBackground: '#c8d9fa',
  },
  dark: {
    background: '#151b25',
    foreground: '#f6f8fa',
    cursor: '#ffffff',
    selectionBackground: '#6e778a',
  },
} as const;

const ExecTerminal: React.FC<ExecTerminalProps> = ({
  terminalRef,
  shell,
  setShell,
  status,
  clearTerminal,
  disabled,
  toolbarStart,
  toggleConnection,
}) => {
  const connecting = status === 'Connecting';
  const connected = status === 'Connected';
  const active = connected || connecting;
  const idle = status === 'Disconnected';
  const controls = (
    <>
      {toolbarStart && (
        <div className="flex min-w-0 max-w-full items-center @sm:border-l @sm:pl-3 @max-sm:w-[calc(100%-8.25rem)] @max-sm:*:w-full">
          {toolbarStart}
        </div>
      )}
      <div className="flex items-center gap-2 @max-sm:gap-1">
        <Select value={shell} disabled={disabled || active} onValueChange={(value) => setShell(value as Shell)}>
          <SelectTrigger
            aria-label="Shell"
            className="h-8 w-22 shrink-0 px-2.5 text-xs shadow-none @max-sm:w-18 @max-sm:px-2">
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectGroup>
              {SHELLS.map((s) => (
                <SelectItem key={s.value} value={s.value}>
                  {s.label}
                </SelectItem>
              ))}
            </SelectGroup>
          </SelectContent>
        </Select>
        <Button
          type="button"
          disabled={disabled}
          variant={active ? 'outline' : 'default'}
          size="sm"
          className="h-8 text-xs"
          onClick={toggleConnection}>
          {active ? <PowerOff /> : <Power />}
          {connecting ? 'Cancel' : connected ? 'Disconnect' : 'Connect'}
        </Button>
        <Button
          type="button"
          disabled={disabled || idle || connecting}
          variant="ghost"
          size="icon-sm"
          className="size-8 text-muted-foreground"
          aria-label="Clear terminal"
          title="Clear terminal"
          onClick={clearTerminal}>
          <Eraser />
        </Button>
      </div>
      <div role="status" className="ml-auto flex items-center gap-1.5 pr-1 text-xs text-muted-foreground">
        <StateIndicator
          decorative
          value={connected}
          isProcessing={connecting}
          tooltip={disabled ? 'Unavailable' : status}
          className="mr-0"
        />
        <span className="@max-md:sr-only">{disabled ? 'Unavailable' : status}</span>
      </div>
    </>
  );

  return (
    <div
      data-slot="exec-terminal"
      className={cn('flex min-h-0 w-full flex-col', !disabled && (idle ? 'h-56' : 'h-[60vh]'))}>
      {toolbarStart ? (
        <TabActions>{controls}</TabActions>
      ) : (
        <div className="flex flex-wrap items-center gap-2 border-b px-3 py-2">{controls}</div>
      )}
      {!disabled && (
        <div className="relative min-h-0 flex-1 bg-(--terminal-background) px-2 py-3">
          <div ref={terminalRef} className={cn('h-full w-full', idle && 'invisible')} />
          {idle && (
            <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 px-4 text-center">
              <SquareTerminal className="size-6 text-muted-foreground" aria-hidden="true" />
              <p className="text-sm font-medium">Ready to connect</p>
              <p className="text-xs text-muted-foreground">Choose a shell and select Connect to start a session.</p>
            </div>
          )}
        </div>
      )}
    </div>
  );
};

export const useContainerExecTerminal = (options: UseContainerExecOptions) => {
  const { containerId, disabled = false, deploymentId, stackId, swarmTask, methodNames = {} } = options;
  const swarmPlatformId = swarmTask?.platformId;
  const swarmTaskId = swarmTask?.taskId;

  const {
    sendExecInput = 'SendExecInput',
    resizeExec = 'ResizeExec',
    startExecProcess = 'StartExecProcess',
  } = methodNames;

  const { effectiveMode } = useAppearance();
  const terminalMode = useRef(effectiveMode);
  const [shell, setShell] = useState<Shell>('bash');
  const [status, setStatus] = useState<ExecTerminalProps['status']>('Disconnected');
  const isActive = status === 'Connecting' || status === 'Connected';
  if (disabled && status !== 'Disconnected') setStatus('Disconnected');

  const sessionId = useMemo(() => nanoid(), []);
  const groupId =
    swarmPlatformId && swarmTaskId
      ? `swarm-task-exec:${swarmPlatformId}:${swarmTaskId}:${sessionId}`
      : containerId
        ? `container-exec:${containerId}:${sessionId}`
        : undefined;
  const targetIds = useMemo(() => {
    if (swarmPlatformId && swarmTaskId) return [swarmPlatformId, swarmTaskId];
    if (stackId && containerId) return [stackId, containerId];
    return [deploymentId ?? containerId];
  }, [containerId, deploymentId, stackId, swarmPlatformId, swarmTaskId]);

  const termRef = useRef<Terminal | null>(null);
  const fitAddonRef = useRef<FitAddon | null>(null);
  const containerRef = useRef<HTMLDivElement | null>(null);
  const hubRef = useRef<RealtimeConnection | null>(null);
  const execStartedRef = useRef(false);
  const pendingStart = useRef<Promise<unknown> | null>(null);

  useEffect(() => {
    if (disabled || !containerRef.current || !containerId) return;

    const fitAddon = new FitAddon();
    fitAddonRef.current = fitAddon;

    const term = new Terminal({
      cursorBlink: true,
      convertEol: true,
      fontFamily: 'monospace',
      fontSize: 14,
      lineHeight: 1.25,
      theme: THEMES[terminalMode.current],
    });

    term.loadAddon(fitAddon);
    term.open(containerRef.current);
    fitAddon.fit();
    termRef.current = term;

    const dataDisposable = term.onData((data) => {
      if (!execStartedRef.current) return;
      if (hubRef.current?.state !== RealtimeConnectionState.Connected) return;
      if (!groupId || targetIds.some((targetId) => !targetId)) return;

      const bytes = new TextEncoder().encode(data);
      hubRef.current.invoke(sendExecInput, ...targetIds, sessionId, bytes).catch(console.error);
    });

    const resizeObserver = new ResizeObserver(() => {
      fitAddon.fit();

      if (!execStartedRef.current) return;
      if (hubRef.current?.state !== RealtimeConnectionState.Connected) return;
      if (!groupId || targetIds.some((targetId) => !targetId) || !termRef.current) return;

      hubRef.current
        .invoke(resizeExec, ...targetIds, sessionId, termRef.current.cols, termRef.current.rows)
        .catch(console.error);
    });

    resizeObserver.observe(containerRef.current);

    return () => {
      resizeObserver.disconnect();
      dataDisposable.dispose();
      term.dispose();
      termRef.current = null;
      fitAddonRef.current = null;
    };
  }, [containerId, disabled, groupId, sessionId, targetIds, sendExecInput, resizeExec]);

  useEffect(() => {
    if (!disabled) return;
    termRef.current?.dispose();
    termRef.current = null;
    hubRef.current = null;
    execStartedRef.current = false;
  }, [disabled]);

  useEffect(() => {
    if (termRef.current) {
      termRef.current.options.theme = effectiveMode === 'dark' ? THEMES.dark : THEMES.light;
    }
    terminalMode.current = effectiveMode;
  }, [effectiveMode]);

  const handleExecOutput = useCallback((data: Uint8Array | ArrayBuffer) => {
    termRef.current?.write(new Uint8Array(data));
  }, []);

  const handleExecClosed = useCallback(
    (closedGroup: string) => {
      if (closedGroup !== groupId) return;
      execStartedRef.current = false;
      pendingStart.current = null;
      setStatus('Closed');
    },
    [groupId],
  );

  const setupEventListeners = useCallback(
    (hub: RealtimeConnection) => {
      hubRef.current = hub;
      hub.on('SendContainerExec', handleExecOutput);
      hub.on('ContainerExecClosed', handleExecClosed);
    },
    [handleExecOutput, handleExecClosed],
  );

  const removeEventListeners = useCallback(
    (hub: RealtimeConnection) => {
      hub.off('SendContainerExec', handleExecOutput);
      hub.off('ContainerExecClosed', handleExecClosed);
      hubRef.current = null;
      pendingStart.current = null;
      execStartedRef.current = false;
      setStatus((current) => (current === 'Connected' ? 'Connecting' : current));
    },
    [handleExecOutput, handleExecClosed],
  );

  const onJoinedGroup = useCallback(
    async (hub: RealtimeConnection) => {
      if (!groupId || targetIds.some((targetId) => !targetId)) return;

      const start = hub.invoke(startExecProcess, ...targetIds, sessionId, shell);
      pendingStart.current = start;
      try {
        await start;
      } catch {
        if (pendingStart.current !== start) return;
        termRef.current?.writeln(`\r\nCould not start ${shell}. Try another shell or reconnect.`);
        setStatus('Failed');
        return;
      }
      if (pendingStart.current !== start || !termRef.current) return;
      execStartedRef.current = true;
      setStatus('Connected');
      const { cols, rows } = termRef.current;
      hub.invoke(resizeExec, ...targetIds, sessionId, cols, rows).catch(console.error);
    },
    [groupId, targetIds, sessionId, shell, startExecProcess, resizeExec],
  );

  useRealtimeGroup({
    groupName: groupId,
    enabled: isActive && !disabled,
    skip: !groupId || disabled,
    setupEventListeners,
    removeEventListeners,
    onJoinedGroup,
    onSubscriptionError: () => {
      termRef.current?.writeln('\r\nCould not connect to the terminal. Try again.');
      setStatus('Failed');
    },
  });

  useEffect(() => {
    if (status !== 'Connected') return;
    const focus = () => termRef.current?.focus();
    focus();
    document.addEventListener('fullscreenchange', focus);
    return () => document.removeEventListener('fullscreenchange', focus);
  }, [status]);

  const clearTerminal = () => {
    termRef.current?.clear();
    termRef.current?.focus();
  };

  const toggleConnection = () => {
    if (isActive) {
      pendingStart.current = null;
      execStartedRef.current = false;
      setStatus('Closed');
      termRef.current?.writeln('\r\n[disconnected]');
    } else {
      termRef.current?.clear();
      setStatus('Connecting');
    }
  };

  return {
    terminalRef: containerRef,
    status,
    clearTerminal,
    shell,
    setShell,
    toggleConnection,
  };
};

export const DeploymentExec: React.FC<{
  deploymentId: string;
  containerId: string | undefined;
  disabled?: boolean;
}> = ({ deploymentId, containerId, disabled }) => {
  const nid = normalizeDockerId(containerId);
  const terminal = useContainerExecTerminal({
    containerId: nid,
    disabled,
    deploymentId,
    methodNames: {
      sendExecInput: 'SendDeploymentExecInput',
      resizeExec: 'ResizeDeploymentExec',
      startExecProcess: 'StartDeploymentExecProcess',
    },
  });

  return <ExecTerminal {...terminal} disabled={disabled} />;
};

export const ContainerExec: React.FC<{
  containerId?: string;
  disabled?: boolean;
  toolbarStart?: ReactNode;
}> = ({ containerId, disabled, toolbarStart }) => {
  const nid = normalizeContainerReference(containerId);
  const terminal = useContainerExecTerminal({ containerId: nid, disabled });

  return <ExecTerminal {...terminal} disabled={disabled} toolbarStart={toolbarStart} />;
};

export const SwarmTaskExec: React.FC<{
  platformId: string;
  taskId: string;
  containerId?: string;
  disabled?: boolean;
  toolbarStart?: ReactNode;
}> = ({ platformId, taskId, containerId, disabled, toolbarStart }) => {
  const nid = normalizeDockerId(containerId);
  const terminal = useContainerExecTerminal({
    containerId: nid,
    disabled,
    swarmTask: { platformId, taskId },
    methodNames: {
      sendExecInput: 'SendSwarmTaskExecInput',
      resizeExec: 'ResizeSwarmTaskExec',
      startExecProcess: 'StartSwarmTaskExecProcess',
    },
  });

  return <ExecTerminal {...terminal} disabled={disabled} toolbarStart={toolbarStart} />;
};

export const StackExec: React.FC<{
  stackId: string;
  containerId?: string;
  disabled?: boolean;
  toolbarStart?: ReactNode;
}> = ({ stackId, containerId, disabled, toolbarStart }) => {
  const nid = normalizeDockerId(containerId);
  const terminal = useContainerExecTerminal({
    containerId: nid,
    disabled,
    stackId,
    methodNames: {
      sendExecInput: 'SendStackExecInput',
      resizeExec: 'ResizeStackExec',
      startExecProcess: 'StartStackExecProcess',
    },
  });

  return <ExecTerminal {...terminal} disabled={disabled} toolbarStart={toolbarStart} />;
};
