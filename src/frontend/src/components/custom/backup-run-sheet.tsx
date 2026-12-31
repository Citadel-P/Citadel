import { OperationScope } from '@/lib/operations';
import { useContext, useMemo, type ReactNode } from 'react';
import {
  Archive,
  Clock,
  DatabaseBackup,
  FileStack,
  HardDrive,
  History,
  RotateCcw,
  type LucideIcon,
} from 'lucide-react';
import type {
  BackupRestoreRunView,
  BackupRestoreStatus,
  BackupRunItemView,
  BackupRunStatus,
  BackupRunView,
} from '@/api/generated/api.types';
import { SheetDescription, SheetHeader, SheetTitle } from '@/components/ui/sheet';
import { byteTransform } from '@/lib/bytes.helper';
import { formatRunDuration, parseCitadelDate } from '@/lib/date-time';
import { formatActivityEvent } from '@/lib/utils';
import { OperationHeaderActions } from './sheet-link-actions';
import { AlertMessage } from './alert-message';
import { readBackupOutput, type BackupOutput } from './backup-run-output';
import { StepIndicator } from './step-indicator';
import { TaskProgress, TechnicalLogs } from './task-progress';
import { RunStatusBadge } from './run-status-badge';
import { isFailedRunStatus, StateBadge } from './state-badge';

type RunDetails = {
  name: string;
  trigger?: string;
  backup?: BackupRunView;
  restore?: BackupRestoreRunView;
  restoring?: boolean;
  status?: BackupRunStatus | BackupRestoreStatus;
  items?: BackupRunItemView[];
  logs: BackupOutput;
  loading?: boolean;
  unavailable?: boolean;
  live?: boolean;
  followingRun?: boolean;
  enableLogSearch?: boolean;
  elapsedMs?: number;
  streamError?: string;
  actions?: ReactNode;
};

const backupSteps = [
  { id: 'prepare', title: 'Prepare' },
  { id: 'snapshot', title: 'Snapshot' },
  { id: 'retention', title: 'Retention' },
];

const restoreSteps = [
  { id: 'prepare', title: 'Prepare' },
  { id: 'restore', title: 'Restore' },
  { id: 'save', title: 'Save' },
];

function BackupProgress({
  status,
  restoring,
  output,
}: {
  status: RunDetails['status'];
  restoring: boolean;
  output: ReturnType<typeof readBackupOutput>;
}) {
  const { transfer, summary, hasPartialReading } = output;
  const measured = transfer && hasPartialReading;
  const counts = transfer ?? summary;
  const counters = [
    counts?.files != null && `${counts.files.toLocaleString()} ${counts.files === 1 ? 'file' : 'files'}`,
    counts?.bytes != null && byteTransform(counts.bytes, 1),
  ]
    .filter(Boolean)
    .join(' · ');
  const bar = measured && (
    <TaskProgress label="Current transfer" percent={transfer.percent}>
      {counters}
      {transfer.total != null && transfer.bytes != null && ` / ${byteTransform(transfer.total, 1)}`}
    </TaskProgress>
  );
  const saving = restoring && status === 'Processing';
  let step = 'prepare';
  if (saving) step = 'save';
  else if (status === 'ApplyingRetention') step = 'retention';
  else if (status === 'Running' || transfer || summary) step = restoring ? 'restore' : 'snapshot';
  function activity() {
    if (status === 'Queued') return 'Waiting to start';
    if (step === 'prepare') return restoring ? 'Preparing restore' : 'Preparing backup';
    if (saving) return 'Saving restore result';
    if (restoring) return summary ? 'Finishing restore' : 'Restoring data';
    if (step === 'retention') return 'Checking snapshot retention';
    if (transfer) return 'Processing files';
    if (summary) return 'Finalizing snapshots';
    return 'Creating snapshots';
  }
  return (
    <section className="space-y-3 rounded-lg border bg-background px-4 py-3">
      <StepIndicator
        progress="active"
        steps={restoring ? restoreSteps : backupSteps}
        currentStep={step}
        label={restoring ? 'Restore stages' : 'Backup stages'}
      />
      {bar || (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground tabular-nums">
          <span>{activity()}</span>
          {counters && (
            <span className="sm:ml-auto">
              {!restoring && summary && !transfer ? 'Last snapshot · ' : ''}
              {counters}
            </span>
          )}
        </div>
      )}
    </section>
  );
}

function Metric({ icon: Icon, label, children }: { icon: LucideIcon; label: string; children: ReactNode }) {
  return (
    <div className="min-w-0 flex-1 space-y-1 px-4 py-3">
      <dt className="flex items-center gap-1.5 text-xs text-muted-foreground">
        <Icon aria-hidden className="size-3.5" />
        {label}
      </dt>
      <dd className="text-sm font-semibold tabular-nums wrap-anywhere">{children}</dd>
    </div>
  );
}

function Sources({ items }: { items: BackupRunItemView[] }) {
  return (
    <section className="divide-y rounded-lg border bg-background">
      <h3 className="px-4 py-2 text-xs font-medium text-muted-foreground">Sources ({items.length})</h3>
      {items.map((item) => (
        <div key={item.id} className="px-4 py-2">
          <div className="flex flex-wrap items-center gap-3 text-xs">
            <span className="min-w-0 flex-1 font-medium wrap-anywhere">{item.hostPath || item.volumeName}</span>
            {item.nodeHostname && <span className="text-muted-foreground">{item.nodeHostname}</span>}
            {item.bytesAdded != null && (
              <span className="text-muted-foreground tabular-nums">{byteTransform(item.bytesAdded, 2)} added</span>
            )}
            <StateBadge kind="run" value={item.status} />
          </div>
          {(item.errorMessage || item.errorCode) && (
            <p className="mt-1 text-xs wrap-anywhere text-status-danger-foreground">
              {item.errorMessage || item.errorCode}
            </p>
          )}
        </div>
      ))}
    </section>
  );
}

export function BackupRunSheet({
  name,
  trigger,
  backup,
  restore,
  restoring = false,
  status,
  items = [],
  logs,
  loading,
  unavailable,
  live = false,
  followingRun,
  enableLogSearch,
  elapsedMs,
  streamError,
  actions,
}: RunDetails) {
  const run = backup ?? restore;
  const outcome = run?.status ?? status;
  const failed = isFailedRunStatus(outcome);
  const failure =
    run?.errorMessage ||
    run?.errorCode ||
    streamError ||
    (failed ? 'The run failed without a recorded error message.' : undefined);
  const output = useMemo(
    () =>
      readBackupOutput(
        logs,
        live &&
          outcome !== 'Queued' &&
          outcome !== 'Preparing' &&
          outcome !== 'ApplyingRetention' &&
          !(restoring && outcome === 'Processing'),
      ),
    [logs, live, outcome, restoring],
  );
  const { retention, notices } = output;
  const warnings = [...new Set([...(backup?.warnings ?? []), ...notices])].filter((warning) => warning !== failure);
  const operation = useContext(OperationScope);
  if (operation?.renderDetails)
    return operation.renderDetails({
      logs,
      error: failure,
      actions,
      warnings,
      emptyMessage: unavailable ? 'Logs unavailable.' : loading ? 'Loading logs…' : undefined,
    });
  const sources = backup?.items ?? items;
  const started = parseCitadelDate(run?.startedAt);
  const completed = parseCitadelDate(run?.completedAt);
  const time = started && completed ? Math.max(0, completed.getTime() - started.getTime()) : elapsedMs;
  const Icon = restoring ? RotateCcw : DatabaseBackup;
  const source = backup?.sourceSnapshot?.$type;
  const title = restore?.targetHostPath || restore?.targetVolumeName || name;
  const description = restoring
    ? restore
      ? restore.targetHostPath
        ? 'Bind mount restore'
        : 'Volume restore'
      : 'Restore'
    : trigger
      ? `${trigger} backup`
      : 'Backup';
  const context = restore
    ? restore.overwriteExisting
      ? 'Overwrite enabled'
      : 'Overwrite disabled'
    : source && formatActivityEvent(source);
  const hasMetrics =
    backup &&
    (backup.filesProcessed != null ||
      backup.bytesProcessed != null ||
      backup.bytesAdded != null ||
      backup.snapshotAvailability);
  const waitingForLogs =
    outcome && ['Queued', 'Preparing', 'Running', 'ApplyingRetention', 'Processing'].includes(outcome);
  const hasLogs = typeof logs === 'string' ? Boolean(logs.trim()) : logs.length > 0;
  const onlyFailure =
    typeof logs === 'string' ? logs.trim() === failure?.trim() : logs.length === 1 && logs[0].message === failure;

  return (
    <>
      <SheetHeader className="flex-row flex-wrap items-center gap-3">
        <span className="rounded-lg border bg-background p-2 text-primary">
          <Icon aria-hidden className="size-5" />
        </span>
        <div className="min-w-0 flex-1 space-y-1">
          <div className="flex flex-wrap items-center gap-2">
            <SheetTitle className="wrap-anywhere">{title}</SheetTitle>
            {outcome && <RunStatusBadge status={outcome} />}
            <OperationHeaderActions />
          </div>
          <SheetDescription className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs">
            <span>{description}</span>
            {context && <span className="border-l pl-3">{context}</span>}
            {time != null && (
              <span className="inline-flex items-center gap-1 border-l pl-3 tabular-nums">
                <Clock aria-hidden className="size-3.5" />
                {formatRunDuration(time)}
              </span>
            )}
          </SheetDescription>
        </div>
        {actions}
      </SheetHeader>
      <div className="min-w-0 space-y-3 px-4 pb-4">
        {failure && (
          <AlertMessage
            defaultExpanded
            type={failed || (streamError && outcome !== 'Cancelled') ? 'error' : 'warning'}
            title={
              outcome === 'Cancelled'
                ? 'Run cancelled'
                : failed
                  ? 'Run failed'
                  : streamError
                    ? 'Run status unavailable'
                    : 'Run warning'
            }>
            {failure}
          </AlertMessage>
        )}
        {followingRun && (
          <p role="status" className="text-sm text-muted-foreground">
            {unavailable
              ? 'Run status temporarily unavailable. Citadel will keep checking the same run.'
              : 'Live progress disconnected. Tracking the saved run status.'}
          </p>
        )}
        {unavailable && !followingRun && (
          <AlertMessage type="error">
            Unable to load complete run details and logs. Close and reopen this sheet to retry.
          </AlertMessage>
        )}
        {warnings.length > 0 && (
          <AlertMessage type="warning" title="Run warning" defaultExpanded>
            <ul className="max-h-40 space-y-1 overflow-auto wrap-anywhere">
              {warnings.map((warning) => (
                <li key={warning}>{warning}</li>
              ))}
            </ul>
          </AlertMessage>
        )}
        {live && !failure && <BackupProgress status={outcome} restoring={restoring} output={output} />}
        {hasMetrics && (
          <dl className="grid grid-cols-2 gap-px overflow-hidden rounded-lg border bg-border sm:grid-flow-col sm:auto-cols-fr sm:grid-cols-none [&>div]:bg-background [&>div:only-child]:col-span-full">
            {backup.filesProcessed != null && (
              <Metric icon={FileStack} label="Files processed">
                {backup.filesProcessed.toLocaleString()}
              </Metric>
            )}
            {backup.bytesProcessed != null && (
              <Metric icon={HardDrive} label="Data processed">
                {byteTransform(backup.bytesProcessed, 2)}
              </Metric>
            )}
            {backup.bytesAdded != null && (
              <Metric icon={DatabaseBackup} label="Data added">
                {byteTransform(backup.bytesAdded, 2)}
              </Metric>
            )}
            {backup.snapshotAvailability && (
              <Metric icon={Archive} label="Snapshot">
                {formatActivityEvent(backup.snapshotAvailability)}
              </Metric>
            )}
          </dl>
        )}
        {sources.length > 0 && <Sources items={sources} />}
        {!restoring && !live && (retention || backup?.resticSnapshotId) && (
          <div className="flex flex-wrap items-center gap-x-5 gap-y-2 px-1 text-xs text-muted-foreground">
            {backup?.resticSnapshotId && (
              <span>
                Snapshot ID{' '}
                <code className="ml-1 text-foreground" title={backup.resticSnapshotId}>
                  {backup.resticSnapshotId.slice(0, 12)}
                </code>
              </span>
            )}
            {retention && (
              <span className="inline-flex items-center gap-1.5">
                <History aria-hidden className="size-3.5" />
                Retention{' '}
                <span className="font-medium text-foreground">
                  {retention.kept} kept · {retention.removed} removed
                </span>
              </span>
            )}
          </div>
        )}
        {loading ? (
          <p className="text-sm text-muted-foreground">Loading run details and logs...</p>
        ) : hasLogs ? (
          !onlyFailure && (
            <TechnicalLogs
              logs={logs}
              live={live}
              enableSearch={enableLogSearch}
              failed={!!failure && (elapsedMs != null || followingRun != null)}
            />
          )
        ) : (
          !unavailable &&
          !live && (
            <p className="text-sm text-muted-foreground">
              {waitingForLogs
                ? 'Execution logs will be available when this run finishes.'
                : 'No execution logs were recorded for this run.'}
            </p>
          )
        )}
      </div>
    </>
  );
}
