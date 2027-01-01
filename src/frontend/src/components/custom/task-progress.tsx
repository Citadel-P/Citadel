import { lazy, memo, Suspense, useState, type CSSProperties, type ReactNode } from 'react';
import { Check, Copy, Download, ChevronDown, SquareTerminal } from 'lucide-react';
import { useCopyToClipboard } from '@/hooks/useCopyToClipboard';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import { downloadText } from './workload-file-editor';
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

export const OperationOutput = memo(function OperationOutput({
  logs,
  live,
  failed,
  lineLink,
  loadAll,
  children,
  emptyMessage,
}: {
  logs: LogEntry[] | string;
  live: boolean;
  failed: boolean;
  lineLink?: LogViewerProps['lineLink'];
  loadAll?: () => Promise<LogEntry[] | undefined>;
  children?: ReactNode;
  emptyMessage?: string;
}) {
  const [copied, copy] = useCopyToClipboard(2000);
  const timestamp = typeof logs === 'string' ? undefined : logs.find((entry) => entry.timestamp)?.timestamp;
  const text = async () => {
    const entries = loadAll ? await loadAll() : logs;
    if (typeof entries === 'string') return entries;
    return entries?.map(({ timestamp, message }) => (timestamp ? timestamp + ' ' : '') + message).join('\n');
  };
  return (
    <section className="min-w-0 space-y-2" aria-label="Operation logs">
      <TaskLogs
        logs={logs}
        autoScroll={live}
        focusFirstError={failed}
        lineLink={lineLink}
        enableSearch
        onSearchOpen={loadAll ? () => void loadAll() : undefined}
        timeStamps={!!timestamp}
        showTimestamps
        allowWrap
        emptyMessage={emptyMessage}
        className="max-h-[45dvh] bg-muted/40 font-mono"
        renderToolbar={(controls) => (
          <div className="flex flex-wrap items-center gap-1">
            <h3 className="mr-auto flex items-center gap-2 text-sm font-medium">
              <SquareTerminal className="size-4 text-muted-foreground" />
              Logs
              {timestamp && /(?:Z|\+00:00)$/.test(timestamp) && (
                <span className="text-xs font-normal text-muted-foreground" title="Log timestamps are in UTC">
                  UTC
                </span>
              )}
            </h3>
            {children}
            <div className="flex items-center gap-1" role="group" aria-label="Log controls">
              {controls}
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                title="Copy logs"
                aria-label="Copy logs"
                disabled={!logs.length}
                onClick={async () => {
                  const contents = await text();
                  if (contents != null && !(await copy(contents)))
                    toast.error('Unable to copy logs. Try downloading them.');
                }}>
                {copied ? <Check /> : <Copy />}
              </Button>
              <Button
                type="button"
                variant="ghost"
                size="icon-sm"
                title="Download logs"
                aria-label="Download logs"
                disabled={!logs.length}
                onClick={async () => {
                  const contents = await text();
                  if (contents != null) downloadText('operation.log', contents);
                }}>
                <Download />
              </Button>
            </div>
          </div>
        )}
      />
    </section>
  );
});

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
