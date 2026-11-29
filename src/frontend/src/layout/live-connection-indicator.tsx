import { useEffect, useRef, useState } from 'react';
import { useAtomValue } from 'jotai';
import { pendingInstanceUpdateAtom } from '@/lib/instance-update-state';
import { CloudOff, LoaderCircle, RefreshCw, WifiOff } from 'lucide-react';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { useRealtimeContext } from '@/lib/context/realtime-context';
import { cn } from '@/lib/utils';

const RECONNECTING_GRACE_PERIOD_MS = 1_500;

type VisibleConnectionState = 'reconnecting' | 'disconnected' | 'offline';

const statusContent: Record<VisibleConnectionState, { label: string; description: string }> = {
  reconnecting: {
    label: 'Live updates interrupted',
    description: 'Displayed information may be outdated. Reconnecting...',
  },
  disconnected: {
    label: 'Live updates unavailable',
    description: 'Displayed information may be outdated.',
  },
  offline: {
    label: "You're offline",
    description: 'Live updates are unavailable until your connection returns.',
  },
};

export function LiveConnectionIndicator() {
  const { liveConnectionState, interruptedAt, retryConnection } = useRealtimeContext();
  const expectedUpdate = useAtomValue(pendingInstanceUpdateAtom);
  const [expiredRestart, setExpiredRestart] = useState<number>();
  useEffect(() => {
    const until = expectedUpdate?.restartUntil;
    if (!until) return;
    const timer = window.setTimeout(() => setExpiredRestart(until), Math.max(0, until - Date.now()));
    return () => window.clearTimeout(timer);
  }, [expectedUpdate?.restartUntil]);
  const [visibleInterruptionAt, setVisibleInterruptionAt] = useState<number>();
  const [retryPending, setRetryPending] = useState(false);
  const recoveryToastForRef = useRef<number | undefined>(undefined);

  useEffect(() => {
    if (
      liveConnectionState !== 'reconnecting' ||
      interruptedAt === undefined ||
      visibleInterruptionAt === interruptedAt
    ) {
      return;
    }

    const timer = window.setTimeout(() => {
      setVisibleInterruptionAt(interruptedAt);
    }, RECONNECTING_GRACE_PERIOD_MS);

    return () => window.clearTimeout(timer);
  }, [interruptedAt, liveConnectionState, visibleInterruptionAt]);

  useEffect(() => {
    const isImmediatelyVisible =
      liveConnectionState === 'offline' ||
      liveConnectionState === 'disconnected' ||
      (liveConnectionState === 'connecting' && interruptedAt !== undefined) ||
      retryPending;
    if (!isImmediatelyVisible || interruptedAt === undefined || visibleInterruptionAt === interruptedAt) {
      return;
    }

    const timer = window.setTimeout(() => {
      setVisibleInterruptionAt(interruptedAt);
    }, 0);

    return () => window.clearTimeout(timer);
  }, [interruptedAt, liveConnectionState, retryPending, visibleInterruptionAt]);

  let visibleState: VisibleConnectionState | undefined;
  if (retryPending) {
    visibleState = 'disconnected';
  } else if (liveConnectionState === 'offline') {
    visibleState = 'offline';
  } else if (liveConnectionState === 'disconnected') {
    visibleState = 'disconnected';
  } else if (liveConnectionState === 'connecting' && interruptedAt !== undefined) {
    visibleState = 'reconnecting';
  } else if (liveConnectionState === 'reconnecting' && visibleInterruptionAt === interruptedAt) {
    visibleState = 'reconnecting';
  }

  useEffect(() => {
    if (
      liveConnectionState !== 'connected' ||
      visibleInterruptionAt === undefined ||
      recoveryToastForRef.current === visibleInterruptionAt
    ) {
      return;
    }

    recoveryToastForRef.current = visibleInterruptionAt;
    toast.success('Live updates restored');
    const timer = window.setTimeout(() => {
      setVisibleInterruptionAt(undefined);
    }, 0);
    return () => window.clearTimeout(timer);
  }, [liveConnectionState, visibleInterruptionAt]);

  const handleRetry = async () => {
    if (retryPending) {
      return;
    }

    setRetryPending(true);
    try {
      await retryConnection();
    } catch {
      // The persistent status remains visible and reflects the resulting state.
    } finally {
      setRetryPending(false);
    }
  };

  if (!visibleState) {
    return null;
  }

  const expectedRestart =
    !!expectedUpdate?.restartUntil && expectedUpdate.restartUntil !== expiredRestart && visibleState !== 'offline';
  const content = expectedRestart
    ? {
        label: 'Restarting Citadel…',
        description: 'An approved update is in progress. Waiting for the server to reconnect.',
      }
    : statusContent[visibleState];
  const isDisconnected = visibleState === 'disconnected' && !expectedRestart;
  const isOffline = visibleState === 'offline';
  const Icon = isOffline ? WifiOff : isDisconnected ? CloudOff : LoaderCircle;

  const indicator = isDisconnected ? (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      disabled={retryPending}
      onClick={handleRetry}
      aria-label={`${content.label}. Retry live updates`}
      className="h-8 gap-1.5 border border-status-danger-border bg-status-danger-subtle px-2 text-xs font-normal text-status-danger-foreground hover:bg-status-danger-border/30 hover:text-status-danger-foreground">
      <Icon className="size-3.5" />
      <span className="hidden xl:inline">{retryPending ? 'Reconnecting...' : content.label}</span>
      {retryPending ? (
        <LoaderCircle className="size-3 animate-spin" />
      ) : (
        <RefreshCw className="hidden size-3 xl:block" />
      )}
    </Button>
  ) : (
    <span
      role="status"
      aria-label={`${content.label}. ${content.description}`}
      className={cn(
        'inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md border px-2 text-xs font-normal',
        isOffline
          ? 'border-status-danger-border bg-status-danger-subtle text-status-danger-foreground'
          : 'border-status-warning-border bg-status-warning-subtle text-status-warning-foreground',
      )}>
      <Icon className={cn('size-3.5', visibleState === 'reconnecting' && 'animate-spin')} />
      <span className="hidden xl:inline">{content.label}</span>
    </span>
  );

  return (
    <Tooltip>
      <TooltipTrigger asChild>{indicator}</TooltipTrigger>
      <TooltipContent side="bottom" align="end" className="max-w-72">
        <p className="font-medium">{content.label}</p>
        <p className="mt-0.5 text-primary-foreground/80">{content.description}</p>
        {isDisconnected && !retryPending ? <p className="mt-1">Select to retry.</p> : null}
      </TooltipContent>
    </Tooltip>
  );
}
