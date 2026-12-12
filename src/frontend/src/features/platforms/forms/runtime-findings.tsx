import { useEffect, useState } from 'react';
import { Link } from 'react-router';
import { ChevronDown, Clock, CornerDownRight, Play } from 'lucide-react';
import {
  ActivityResourceType,
  type RuntimeScanFinding,
  type RuntimeScanSummary,
  type PlatformFinding,
} from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { TargetCell } from '@/components/custom/common';
import { Timestamp } from '@/components/custom/timestamp';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { useMutate } from '@/lib/hooks';
import { requestErrorMessage } from '@/lib/request-error';
import { cn } from '@/lib/utils';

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

const servicePrefix = /^(?:Service ([\w.-]+): |([\w.-]+) — )/;
const remedySplit = /^(.*?[.!?])\s+([A-Z].*)$/s;

function groupByService(reasons: string[]) {
  const groups = new Map<string, string[]>();
  for (const reason of reasons) {
    const match = servicePrefix.exec(reason);
    const service = match ? (match[1] ?? match[2]) : '';
    const text = match ? reason.slice(match[0].length) : reason;
    groups.set(service, [...(groups.get(service) ?? []), text]);
  }
  return [...groups];
}

function FindingList({ reasons }: { reasons: string[] }) {
  return (
    <div className="space-y-2">
      {groupByService(reasons).map(([service, items]) => (
        <div key={service} className="space-y-1">
          {service && <p className="font-medium text-foreground">{service}</p>}
          <ul className="space-y-1">
            {items.map((reason) => {
              const [, issue, remedy] = remedySplit.exec(reason) ?? [reason, reason];
              return (
                <li key={reason} className="flex items-start gap-2">
                  <CornerDownRight aria-hidden="true" className="mt-0.5 size-3.5 shrink-0" />
                  <span className="min-w-0">
                    <span className="text-foreground">
                      <FindingReason reason={issue} />
                    </span>
                    {remedy && (
                      <span className="block">
                        <FindingReason reason={remedy} />
                      </span>
                    )}
                  </span>
                </li>
              );
            })}
          </ul>
        </div>
      ))}
    </div>
  );
}

export function RuntimeFindings({
  runtime,
  issues,
  operations,
  platformId,
  canCheck,
  disabled,
  online,
}: {
  runtime: RuntimeScanSummary;
  issues: RuntimeScanFinding[];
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
      <div className="flex flex-wrap items-center justify-between gap-3">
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
        </div>
        {(next || canCheck) && (
          <div className="flex items-center gap-3">
            {next && (
              <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
                <Clock aria-hidden="true" className="size-3" />
                {next}
              </p>
            )}
            {canCheck && (
              <Button
                variant="outline"
                size="sm"
                disabled={disabled || pending}
                title={
                  disabled ? 'Enable Evaluate or Enforced mode to check configurable workload policies.' : undefined
                }
                onClick={() => request.mutate({ id: platformId })}>
                <Play />
                Run now
              </Button>
            )}
          </div>
        )}
      </div>
      {request.error && (
        <p role="alert" className="text-xs text-destructive">
          {requestErrorMessage(request.error)}
        </p>
      )}
      {issues.length > 0 ? (
        <ul className="divide-y border-y">
          {issues.map((row) => {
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
            const current = state === 'Current';
            const extra =
              op?.reasons.filter((reason) => !row.findings.some((finding) => finding.startsWith(reason))) ?? [];
            return (
              <Collapsible asChild key={row.resourceType + row.resourceId}>
                <li className="space-y-2 py-2.5 text-sm">
                  <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                    <TargetCell
                      resourceType={row.resourceType as ActivityResourceType}
                      resourceId={row.resourceId}
                      resourceName={row.name}
                    />
                    {row.template && <span className="text-xs text-muted-foreground">Service template</span>}
                    <span
                      className={cn(
                        'ml-auto text-xs',
                        current ? 'text-status-warning-foreground' : 'text-muted-foreground',
                      )}>
                      {current
                        ? `${row.findings.length}${row.truncated ? '+' : ''} ${row.findings.length === 1 && !row.truncated ? 'finding' : 'findings'}`
                        : state}
                    </span>
                    <CollapsibleTrigger asChild>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon-xs"
                        className="group text-muted-foreground"
                        aria-label={`Policy findings for ${row.name}`}>
                        <ChevronDown
                          aria-hidden="true"
                          className="size-4 transition-transform group-data-[state=closed]:-rotate-90 motion-reduce:transition-none"
                        />
                      </Button>
                    </CollapsibleTrigger>
                  </div>
                  <CollapsibleContent className="space-y-3 pl-5 text-xs leading-relaxed text-muted-foreground">
                    {state === 'Unverified' && (
                      <p>
                        {row.attemptIssue ?? 'Citadel could not verify every target and enabled rule.'} Another check is
                        scheduled.
                      </p>
                    )}
                    {row.template && (
                      <p>Checks cover the Service template. Individual replicas are outside this observation.</p>
                    )}
                    {row.findings.length > 0 && <FindingList reasons={row.findings} />}
                    {row.truncated && <p>Showing the first 64 findings.</p>}
                    {extra.length > 0 && op && (
                      <div className="space-y-2 border-t pt-2">
                        <p>
                          Also reported by the last operation check{' '}
                          <Timestamp className="text-xs" value={op.evaluatedAt} formatDateTime={formatDateTime} />
                        </p>
                        <FindingList reasons={extra} />
                      </div>
                    )}
                  </CollapsibleContent>
                </li>
              </Collapsible>
            );
          })}
        </ul>
      ) : operations.length === 0 ? (
        <p className="text-sm text-muted-foreground">No recorded findings</p>
      ) : null}
      {runtime.truncated && issues.length === runtime.items.length && (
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
