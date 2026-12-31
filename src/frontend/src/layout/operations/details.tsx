import { useContext, useEffect, useState, type ReactNode } from 'react';
import { ArrowUpRight, CalendarClock, Clock, Server, User, Zap, type LucideIcon } from 'lucide-react';
import { Link } from 'react-router';
import { targetPath } from '@/components/custom/common';
import { PolicyFindings } from '@/components/custom/policy-findings';
import { OperationHeader } from '@/components/custom/operation-header';
import { OperationOutput } from '@/components/custom/task-progress';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { formatRunDuration } from '@/lib/date-time';
import { useRead } from '@/lib/hooks';
import { OperationScope, type StreamDetails } from '@/lib/operations';
import { active, failed, historyKinds, labels, type Row } from './model';

function Field({ icon: Icon, label, children }: { icon: LucideIcon; label: string; children: ReactNode }) {
  return (
    <div className="min-w-0 space-y-1">
      <dt className="flex items-center gap-1.5 text-xs text-muted-foreground">
        <Icon aria-hidden className="size-3.5" />
        {label}
      </dt>
      <dd className="text-sm wrap-anywhere">{children}</dd>
    </div>
  );
}

function Duration({ started, finished }: { started: number; finished?: number }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (finished != null) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [finished]);
  return <span className="tabular-nums">{formatRunDuration(Math.max(0, (finished ?? now) - started))}</span>;
}

// History already has the authorized actor and target. Other entry points resolve
// that same projection only while inspecting one attempt, never for the feed.
export function OperationDetails({
  row,
  children,
  actions,
  trigger,
}: {
  row: Row;
  children: ReactNode;
  actions?: ReactNode;
  trigger?: string;
}) {
  const scope = useContext(OperationScope);
  const format = useProfileDateTimeFormatter();
  const history = useRead(
    'listOperations',
    { query: { id: row.id, pageSize: 1 } },
    {
      enabled: !!row.id && !row.historyItem && row.kind !== 'swarmService',
      gcTime: 0,
      retry: false,
      meta: { suppressErrorToast: true },
    },
  );
  const item =
    row.historyItem ??
    (!history.error && row.id
      ? history.data?.data.items.find((entry) => entry.id === row.id && historyKinds[entry.kind] === row.kind)
      : undefined);
  const path = item?.resourceName && targetPath({ ...item, resourceName: item.resourceName });
  const platform = row.platform ?? item?.platformName;
  const origin = item?.trigger ?? trigger;
  const status = row.status === 'Succeeded' && row.warning ? 'SucceededWithWarnings' : row.status;
  const started = item ? Date.parse(item.startedAt) : row.started;
  const finished = item?.finishedAt ? Date.parse(item.finishedAt) : row.finished;
  return (
    <>
      <OperationHeader kind={row.kind} name={row.name ?? item?.name ?? labels[row.kind]} status={status} />
      <div className="min-w-0 space-y-4 px-4 pb-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <dl className="grid min-w-0 grid-cols-2 gap-x-6 gap-y-3 sm:flex sm:flex-wrap sm:gap-x-10">
            <Field icon={User} label="User">
              {item?.actorName ?? '—'}
            </Field>
            {platform && (
              <Field icon={Server} label="Platform">
                {platform}
              </Field>
            )}
            {origin && (
              <Field icon={Zap} label="Trigger">
                {origin}
              </Field>
            )}
            <Field icon={CalendarClock} label="Started">
              {format(started, 'exact')}
            </Field>
            <Field icon={Clock} label="Duration">
              {row.kind !== 'swarmService' && (active(row) || finished != null) ? (
                <Duration started={started} finished={finished} />
              ) : (
                '—'
              )}
            </Field>
          </dl>
          <div className="flex flex-wrap items-center gap-3 text-sm empty:hidden">
            {actions}
            {path && (
              <Link
                className="inline-flex items-center gap-1 text-primary hover:underline"
                to={path}
                onClick={scope?.close}>
                {row.kind === 'copy' ? 'Open source' : 'Open resource'}{' '}
                <ArrowUpRight aria-hidden className="size-3.5" />
              </Link>
            )}
          </div>
        </div>
        {children}
      </div>
    </>
  );
}

export function Diagnostic({ message }: { message?: string | null }) {
  return message ? (
    <p role="alert" className="border-l-2 border-destructive pl-3 text-sm text-destructive wrap-anywhere">
      {message}
    </p>
  ) : null;
}

export function LiveDetails({
  row,
  logs,
  actions,
  error,
  warnings,
  policyFindings,
  emptyMessage,
}: StreamDetails & { row: Row }) {
  return (
    <OperationDetails row={row} actions={actions}>
      <Diagnostic message={error} />
      {policyFindings?.length ? <PolicyFindings findings={policyFindings} expanded={false} /> : null}
      {warnings?.map((message) => (
        <p key={message} className="text-sm text-status-warning-foreground wrap-anywhere">
          {message}
        </p>
      ))}
      <OperationOutput
        logs={logs}
        live={active(row)}
        failed={failed(row)}
        emptyMessage={emptyMessage ?? (active(row) ? 'Waiting for output…' : 'No saved output for this operation.')}
      />
    </OperationDetails>
  );
}
