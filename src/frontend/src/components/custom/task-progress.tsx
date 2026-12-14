import { useState, type CSSProperties, type ReactNode } from 'react';
import { ChevronDown, SquareTerminal } from 'lucide-react';
import { cn } from '@/lib/utils';
import { LogViewer, type LogEntry } from './log-viewer';
import './task-progress.css';

export function TaskProgress({
  label,
  percent,
  children,
  className,
}: {
  label: string;
  percent?: number;
  children?: ReactNode;
  className?: string;
}) {
  return (
    <div className={cn('space-y-2.5 rounded-lg border bg-background px-4 py-3', className)}>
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
        className="task-progress-track relative h-2 overflow-hidden rounded-full bg-muted text-status-info">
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
  failed,
  enableSearch = false,
}: {
  logs: string | LogEntry[];
  live: boolean;
  failed: boolean;
  enableSearch?: boolean;
}) {
  const [expanded, setExpanded] = useState<boolean>();
  const open = expanded ?? failed;
  return (
    <section className="overflow-hidden rounded-lg border bg-background">
      <button
        type="button"
        aria-expanded={open}
        className="flex w-full items-center gap-2 px-4 py-3 text-sm font-medium hover:bg-muted/50 focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
        onClick={() => setExpanded(!open)}>
        <SquareTerminal aria-hidden className="size-4 text-muted-foreground" />
        Technical logs
        <ChevronDown
          aria-hidden
          className={cn('ml-auto size-4 text-muted-foreground motion-safe:transition-transform', open && 'rotate-180')}
        />
      </button>
      {open && <LogViewer logs={logs} enableSearch={enableSearch} autoScroll={live} className="max-h-[45dvh]" />}
    </section>
  );
}
