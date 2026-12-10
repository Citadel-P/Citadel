import { useEffect, useState } from 'react';
import { Link } from 'react-router';
import { Clock, Play } from 'lucide-react';
import { ActivityResourceType, type RuntimeScanSummary, type PlatformFinding } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { TargetCell } from '@/components/custom/common';
import { Timestamp } from '@/components/custom/timestamp';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { useMutate } from '@/lib/hooks';
import { requestErrorMessage } from '@/lib/request-error';

const reasonToken = /(--[a-z][\w-]*(?:=[\w:.\-/]+)?|\b[A-Z][a-z]+(?:[A-Z][a-z]+)+\b)/g;

export function FindingReason({ reason }: { reason: string }) {
  return (
    <>
      {reason.split(reasonToken).map((part, index) =>
        index % 2 ? (
          <code key={index} className="rounded-sm bg-muted px-1 font-mono text-[0.9em] break-all">
            {part}
          </code>
        ) : (
          part
        ),
      )}
    </>
  );
}

export function RuntimeFindings({
  runtime,
  operations,
  platformId,
  canCheck,
  disabled,
  online,
}: {
  runtime: RuntimeScanSummary;
  operations: PlatformFinding[];
  platformId: string;
  canCheck: boolean;
  disabled: boolean;
  online: boolean;
}) {
  const formatDateTime = useProfileDateTimeFormatter();
  const request = useMutate('scanPlatformWorkloads');
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 15_000);
    return () => window.clearInterval(timer);
  }, []);
  const eligible = runtime.total - runtime.drafts;
  const minutes = runtime.nextAt ? Math.max(0, Math.ceil((Date.parse(runtime.nextAt) - now) / 60_000)) : null;
  const pending = runtime.running || runtime.queued || request.isPending;
  const expired = runtime.items.filter(
    (row) => row.state === 'Current' && row.validUntil && Date.parse(row.validUntil) <= now,
  );
  const coverageExpired =
    runtime.truncated && runtime.coverageValidUntil && Date.parse(runtime.coverageValidUntil) <= now;
  const deviations = Math.max(0, runtime.deviations - expired.filter((row) => row.findings.length > 0).length);
  const checked = online ? Math.max(0, runtime.complete - expired.length) : 0;
  const next = disabled
    ? 'Checks paused'
    : !online
      ? runtime.queued
        ? 'Queued until the platform reconnects'
        : 'Waiting for the platform'
      : runtime.running
        ? 'Check in progress'
        : runtime.queued
          ? 'Check queued'
          : minutes === null
            ? null
            : minutes === 0
              ? 'Check due'
              : `Next run in ${minutes} min`;
  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="space-y-1">
          <p className="text-sm">
            {disabled
              ? 'Configurable workload checks are paused.'
              : eligible === 0
                ? 'No deployed managed workloads you can view.'
                : coverageExpired
                  ? 'Some observations have expired. Awaiting current coverage.'
                  : `Checked ${checked} of ${eligible} deployed managed workloads.`}
          </p>
          {!disabled && !coverageExpired && eligible > 0 && (
            <p className="text-xs text-muted-foreground">
              {online ? deviations : 0} with current deviations · {eligible - checked} awaiting verification
            </p>
          )}
          {next && (
            <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
              <Clock className="size-3" />
              {next}
            </p>
          )}
        </div>
        {canCheck && (
          <Button
            variant="outline"
            size="sm"
            disabled={disabled || pending}
            title={disabled ? 'Enable Evaluate or Enforced mode to check configurable workload policies.' : undefined}
            onClick={() => request.mutate({ id: platformId })}>
            <Play />
            Run now
          </Button>
        )}
      </div>
      {request.error && (
        <p role="alert" className="text-xs text-destructive">
          {requestErrorMessage(request.error)}
        </p>
      )}
      <div className="divide-y border-y">
        {runtime.items.map((row) => {
          const op = operations.find(
            (item) => item.resourceId === row.resourceId && item.resourceType === row.resourceType,
          );
          const state = disabled
            ? 'Disabled'
            : !online
              ? 'Offline'
              : row.state === 'Current' && row.validUntil && Date.parse(row.validUntil) <= now
                ? 'Stale'
                : row.state;
          return (
            <div key={row.resourceType + row.resourceId} className="flex items-start gap-3 py-2 text-sm">
              <TargetCell
                resourceType={row.resourceType as ActivityResourceType}
                resourceId={row.resourceId}
                resourceName={row.name}
              />
              <details className="ml-auto min-w-0 max-w-[75%] text-xs text-muted-foreground">
                <summary className="cursor-pointer text-right">
                  {row.template ? 'Service template' : 'Current runtime'} ·{' '}
                  {state === 'Current' ? (row.findings.length ? 'Needs attention' : 'No deviations') : state}
                </summary>
                <div className="mt-2 space-y-1">
                  {row.completedAt && (
                    <p>
                      Last complete check <Timestamp value={row.completedAt} formatDateTime={formatDateTime} /> ·
                      Revision {row.revision}
                    </p>
                  )}
                  {row.lastAttemptAt && (
                    <p>
                      Last attempt <Timestamp value={row.lastAttemptAt} formatDateTime={formatDateTime} />
                    </p>
                  )}
                  {state === 'Unverified' && (
                    <p>
                      {row.attemptIssue ?? 'Citadel could not verify every target and enabled rule.'} Another check is
                      scheduled.
                    </p>
                  )}
                  {row.template && (
                    <p>Checks cover the Service template. Individual replicas are outside this observation.</p>
                  )}
                  {row.raisedLimits && <p>An Everyone allowance raised the CPU or memory ceiling for this check.</p>}
                  {row.findings.length > 0 && (
                    <ul className="list-disc space-y-1 pl-4">
                      {row.findings.map((reason) => (
                        <li key={reason}>
                          <FindingReason reason={reason} />
                        </li>
                      ))}
                    </ul>
                  )}
                  {row.truncated && <p>Showing the first 64 findings.</p>}
                  {op && (
                    <div className="mt-2 border-t pt-2">
                      <p>
                        Last operation check · <Timestamp value={op.evaluatedAt} formatDateTime={formatDateTime} /> ·{' '}
                        {op.mixedRevisions ? 'Multiple policy revisions' : `Revision ${op.revision}`}
                      </p>
                      <ul className="list-disc pl-4">
                        {op.reasons.map((reason) => (
                          <li key={reason}>
                            <FindingReason reason={reason} />
                          </li>
                        ))}
                      </ul>
                    </div>
                  )}
                </div>
              </details>
            </div>
          );
        })}
      </div>
      {runtime.truncated && (
        <p className="text-xs text-muted-foreground">
          Showing 50 workloads. Coverage includes all managed workloads you can view.
        </p>
      )}
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">
        {runtime.latest && (
          <span>
            Most recent completed check{' '}
            <Timestamp value={runtime.latest} formatDateTime={formatDateTime} className="text-xs" />
          </span>
        )}
        {runtime.drafts > 0 && <span>{runtime.drafts} not deployed</span>}
        <Link className="table-link" to={`/platforms/${platformId}/containers?unmanaged=true`}>
          {runtime.unmanaged == null ? 'Unmanaged containers' : `${runtime.unmanaged} unmanaged containers`} outside
          scan scope
        </Link>
      </div>
    </div>
  );
}
