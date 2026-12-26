import { additionalOperationFindings, deploymentSecurityPath, FindingList } from '@/components/custom/finding-list';
import { memo, useEffect, useState, type ReactNode } from 'react';
import { Link } from 'react-router';
import { ArrowUpRight, ChevronDown, ClipboardList, Clock, Play } from 'lucide-react';
import {
  ActivityResourceType,
  type RuntimeScanFinding,
  type RuntimeScanSummary,
  type PlatformFinding,
} from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { TargetCell, targetPath } from '@/components/custom/common';
import { DetailSection } from '@/components/custom/resource-detail';
import { SecurityCheckSummary } from './security-check-summary';
import { Timestamp } from '@/components/custom/timestamp';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { useMutate } from '@/lib/hooks';
import { requestErrorMessage } from '@/lib/request-error';
import { cn } from '@/lib/utils';

export function OpenWorkload({ row, current }: { row: PlatformFinding | RuntimeScanFinding; current?: boolean }) {
  const to = targetPath({
    resourceType: row.resourceType as ActivityResourceType,
    resourceId: row.resourceId,
    resourceName: row.name,
  });
  if (!to) return null;
  const security =
    current && row.resourceType === 'Deployment' && 'findings' in row && deploymentSecurityPath(to, row.findings);
  const label = security ? 'Open security settings' : 'Open workload';
  return (
    <Link
      to={security || to}
      className="table-link inline-flex items-center gap-1 text-foreground"
      aria-label={`${label} ${row.name}`}>
      {label} <ArrowUpRight aria-hidden className="size-3.5" />
    </Link>
  );
}

const LastOperationCheck = memo(function LastOperationCheck({
  op,
  current,
  revision,
  formatDateTime,
}: {
  op: PlatformFinding;
  current?: string[];
  revision: number;
  formatDateTime: ReturnType<typeof useProfileDateTimeFormatter>;
}) {
  const reasons = current ? additionalOperationFindings(op.reasons, current) : op.reasons;
  if (!reasons.length) return null;
  return (
    <details className="group/history space-y-2 border-t pt-2">
      <summary className="flex cursor-pointer list-none flex-wrap items-center gap-x-2 rounded-sm focus-visible:ring-2 focus-visible:ring-ring">
        <ChevronDown aria-hidden className="size-3.5 -rotate-90 group-open/history:rotate-0" />
        <span className="text-foreground">Last operation check</span>
        <Timestamp className="text-xs text-muted-foreground" value={op.evaluatedAt} formatDateTime={formatDateTime} />
      </summary>
      <p>
        This check may include proposed configuration.
        {op.mixedRevisions
          ? ' Some findings come from earlier policy revisions.'
          : op.revision !== revision
            ? ` Checked under policy revision ${op.revision}. Current revision is ${revision}.`
            : ''}
      </p>
      <FindingList reasons={reasons} original />
      {op.reasons.length === 64 && <p>The operation check reports up to 64 findings.</p>}
    </details>
  );
});

export function RuntimeFindings({
  runtime,
  issues,
  operations,
  revision,
  platformId,
  canCheck,
  online,
  children,
}: {
  runtime: RuntimeScanSummary;
  issues: RuntimeScanFinding[];
  operations: PlatformFinding[];
  revision: number;
  platformId: string;
  canCheck: boolean;
  online: boolean;
  children?: ReactNode;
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
  const clean =
    eligible > 0 &&
    checked === eligible &&
    !coverageExpired &&
    !pending &&
    deviations === 0 &&
    issues.length === 0 &&
    operations.length === 0;
  const next = !online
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
  const attention = online && !coverageExpired && deviations > 0;
  const coverage = `Checked ${checked} of ${eligible} deployed managed workloads.`;
  const title = clean
    ? eligible === 1
      ? 'No findings in 1 managed workload'
      : `No findings across ${eligible} managed workloads`
    : eligible === 0
      ? 'No deployed managed workloads you can view.'
      : coverageExpired
        ? 'Some observations have expired. Awaiting current coverage.'
        : attention
          ? `${deviations} ${deviations === 1 ? 'workload' : 'workloads'} with current findings`
          : coverage;
  return (
    <DetailSection
      title="Policy findings"
      icon={ClipboardList}
      actions={
        canCheck && (
          <Button
            type="button"
            variant="outline"
            size="sm"
            disabled={pending}
            onClick={() => request.mutate({ id: platformId })}>
            <Play />
            Run now
          </Button>
        )
      }>
      <SecurityCheckSummary
        tone={clean ? 'success' : attention ? 'warning' : pending && online ? 'info' : 'unknown'}
        title={title}>
        {attention && <span>{coverage}</span>}
        {!coverageExpired && checked < eligible && <span>{eligible - checked} awaiting verification</span>}
        {runtime.latest && (
          <span>
            Last completed check{' '}
            <Timestamp value={runtime.latest} formatDateTime={formatDateTime} className="text-xs" />
          </span>
        )}
        {next && (
          <span className="inline-flex items-center gap-1">
            <Clock aria-hidden className="size-3.5" />
            {next}
          </span>
        )}
      </SecurityCheckSummary>
      {(runtime.drafts > 0 || runtime.unmanaged !== 0) && (
        <div className="flex min-h-9 flex-wrap items-center gap-x-3 gap-y-1 border-t pt-2 text-xs text-muted-foreground">
          {runtime.drafts > 0 && <span>{runtime.drafts} not deployed</span>}
          {runtime.unmanaged !== 0 && (
            <Link
              className="table-link inline-flex min-h-7 items-center gap-1"
              to={`/platforms/${platformId}/containers?unmanaged=true`}>
              {runtime.unmanaged == null
                ? 'Unmanaged containers'
                : `${runtime.unmanaged} unmanaged ${runtime.unmanaged === 1 ? 'container' : 'containers'}`}{' '}
              outside scan scope <ArrowUpRight aria-hidden className="size-3.5" />
            </Link>
          )}
        </div>
      )}
      {request.error && (
        <p role="alert" className="text-xs text-destructive">
          {requestErrorMessage(request.error)}
        </p>
      )}
      {issues.length > 0 && (
        <ul className="divide-y border-y @min-[54rem]:max-h-96 @min-[54rem]:overflow-y-auto">
          {issues.map((row) => {
            const op = operations.find(
              (item) => item.resourceId === row.resourceId && item.resourceType === row.resourceType,
            );
            const state = !online
              ? 'Offline'
              : row.state === 'Current' && row.validUntil && Date.parse(row.validUntil) <= now
                ? 'Stale'
                : row.state;
            const current = state === 'Current';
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
                    {!current && row.findings.length > 0 && <p>Previously observed findings</p>}
                    {row.findings.length > 0 && <FindingList reasons={row.findings} />}
                    {row.truncated && <p>Showing the first 64 findings.</p>}
                    {op && (
                      <LastOperationCheck
                        op={op}
                        current={current ? row.findings : undefined}
                        revision={revision}
                        formatDateTime={formatDateTime}
                      />
                    )}
                    <OpenWorkload row={row} current={current} />
                  </CollapsibleContent>
                </li>
              </Collapsible>
            );
          })}
        </ul>
      )}
      {runtime.truncated && issues.length === runtime.items.length && (
        <p className="text-xs text-muted-foreground">
          Showing 50 workloads. Coverage includes all managed workloads you can view.
        </p>
      )}
      {children}
    </DetailSection>
  );
}
