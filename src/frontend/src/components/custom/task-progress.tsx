import { lazy, Suspense, useState, type CSSProperties, type ReactNode } from 'react';
import { ChevronDown, SquareTerminal } from 'lucide-react';
import { cn } from '@/lib/utils';
import type { LogEntry, LogViewerProps } from './log-viewer';
import Loader from '@/components/ui/loader';
import './task-progress.css';

const LogViewer = lazy(() => import('./log-viewer').then(({ LogViewer }) => ({ default: LogViewer })));

export function TaskLogs(props: LogViewerProps) {
  return (
    <Suspense fallback={<Loader label="Loading logs…" />}>
      <LogViewer {...props} />
    </Suspense>
  );
}

export function TaskProgress({ label, percent, children }: { label: string; percent?: number; children?: ReactNode }) {
  return (
    <div className="space-y-2">
      <div className="flex min-h-5 flex-wrap items-center justify-between gap-x-3 gap-y-1 text-xs">
        <span className="font-medium wrap-anywhere">{label}</span>
        <span className="flex flex-wrap items-center gap-x-2 gap-y-1 text-muted-foreground tabular-nums">
          <span>{children}</span>
          {percent != null && (
            <strong className="rounded-md bg-status-info-subtle px-1.5 py-0.5 font-semibold text-status-info-foreground">
              {percent}%
            </strong>
          )}
        </span>
      </div>
      <div
        role="progressbar"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent}
        className="task-progress-track relative h-1.5 overflow-hidden rounded-full text-status-info">
        {percent == null ? (
          <div className="task-progress-activity h-full" />
        ) : (
          <div
            key="measured"
            className="task-progress-fill relative h-full overflow-hidden rounded-full bg-current"
            style={{ '--task-offset': `${percent - 100}%` } as CSSProperties}
          />
        )}
      </div>
    </div>
  );
}

export function TechnicalLogs({
  logs,
  live,
  enableSearch = false,
  failed = false,
}: {
  logs: string | LogEntry[];
  live: boolean;
  enableSearch?: boolean;
  failed?: boolean;
}) {
  // A failure opens the diagnostics once. The user can collapse them again.
  const [toggle, setToggle] = useState<{ failed: boolean; open: boolean }>();
  const open = toggle?.failed === failed ? toggle.open : failed;
  return (
    <section className="overflow-hidden rounded-lg border bg-background">
      <button
        type="button"
        aria-expanded={open}
        className="flex w-full items-center gap-2 px-4 py-3 text-sm font-medium hover:bg-muted/50 focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
        onClick={() => setToggle({ failed, open: !open })}>
        <SquareTerminal aria-hidden className="size-4 text-muted-foreground" />
        Technical logs
        <ChevronDown
          aria-hidden
          className={cn('ml-auto size-4 text-muted-foreground motion-safe:transition-transform', open && 'rotate-180')}
        />
      </button>
      {open && <TaskLogs logs={logs} enableSearch={enableSearch} autoScroll={live} className="max-h-[45dvh]" />}
    </section>
  );
}
