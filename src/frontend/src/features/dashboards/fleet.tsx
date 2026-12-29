import { ImageUpdate } from '@/components/custom/image-update';
import { useDashboardRead } from './use-dashboard-read';
import { useState, useContext, useEffect, type ComponentProps, type ReactNode } from 'react';
import { Link } from 'react-router';
import {
  ArrowRight,
  ChevronRight,
  CircleCheck,
  ArrowUpRight,
  Bell,
  Clock3,
  DatabaseBackup,
  GitCommitHorizontal,
  Package,
  Shield,
  ShieldOff,
  TriangleAlert,
} from 'lucide-react';
import {
  DashboardFleetMeasure,
  DashboardAttentionTab,
  DashboardSecurityState,
  ResourceType,
  DashboardStateKind,
  type DashboardFleetReason,
  type DashboardFleetRow,
  type DashboardFleetPage,
  type ActivityResourceType,
  type DashboardWidget,
} from '@/api/generated/api.types';
import { CopyToClipboard } from '@/components/custom/copy-to-clipboard';
import { DetailSection } from '@/components/custom/resource-detail';
import { Timestamp } from '@/components/custom/timestamp';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { Select, SelectValue, SelectContent, SelectItem, SelectTrigger } from '@/components/ui/select';
import { SegmentedControl } from '@/components/ui/segmented-control';
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
  SheetTrigger,
} from '@/components/ui/sheet';
import { PaginationPrevious } from '@/components/ui/pagination';
import { PaginationControls, targetPath } from '@/components/custom/common';
import { deploymentSecurityPath, FindingList } from '@/components/custom/finding-list';
import { StateBadge } from '@/components/custom/state-badge';
import { resolveBadgeTone } from '@/components/custom/status-resolver';
import { getStateIconAppearance, StateIndicator } from '@/components/custom/state-indicator';
import { Button } from '@/components/ui/button';
import Loader from '@/components/ui/loader';
import { TimelineItem } from './timeline';
import { useOpenAlertEventSheet } from '@/features/alerters/alert-events/alert-task-sheet';
import { cn, formatActivityEvent } from '@/lib/utils';
import { useRead } from '@/lib/hooks';
import { CitadelIcons } from '@/lib/icons';
import { Tile, ClearScopeContext, WidgetNotice, WidgetSkeleton } from './tile';
import { sourcePath } from './source-path';
import { FleetMembers } from './fleet-members';

type Filter = {
  read: 'Attention' | 'States' | 'Summary' | 'Members' | 'OpenAlerts';
  kinds?: string;
  tab?: DashboardAttentionTab;
  state?: string;
  tags: string[];
  limit?: number;
  offset?: number;
};
type TileType = DashboardWidget & {
  settings: Extract<DashboardWidget['settings'], { kind: 'NeedsAttention' | 'ResourceState' | 'FleetSummary' }>;
};
function useFleetRead(query: Filter, enabled = true) {
  const { data: response, isError, isLoading } = useDashboardRead('getDashboardFleet', { query }, { enabled });
  const page = isError ? undefined : response?.data;
  const deadline =
    page?.securityState === DashboardSecurityState.Checked && page.security === 0 && page.securityValidUntil
      ? Date.parse(page.securityValidUntil)
      : NaN;
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!enabled || !Number.isFinite(deadline)) return;
    // Hide an expired clean state while the next snapshot is in transit.
    // Only the dashboard subscription and its disconnected fallback refresh data.
    const timer = window.setTimeout(() => setNow(Date.now()), Math.max(0, deadline - Date.now()));
    return () => window.clearTimeout(timer);
  }, [enabled, deadline]);

  const expired = deadline <= now;
  const data =
    expired && page?.securityState === DashboardSecurityState.Checked
      ? { ...page, securityState: DashboardSecurityState.Incomplete }
      : page;
  return { data, isError, isLoading };
}

function attentionCounts(data: DashboardFleetPage) {
  return {
    All: data.total,
    Problems: data.problems,
    Security: data.securityTotal,
    Updates: data.updates,
    Backups: data.backups,
  };
}

const emptyAttention = {
  All: 'No matching resource issues or updates.',
  Problems: 'No matching resource issues.',
  Updates: 'No known updates.',
  Backups: 'No matching backup issues.',
};

function SecurityStatus({ data }: { data: DashboardFleetPage }) {
  const state = data.securityState;
  const Icon = state === 'Disabled' ? ShieldOff : state === 'Checked' ? CircleCheck : Shield;
  const messages = {
    Disabled: 'Workload security checks are disabled on all matching platforms.',
    NoWorkloads: 'No deployed workloads to check.',
    Pending: 'Waiting for the first security check.',
    Incomplete: 'Some security checks are pending or out of date.',
    Checked: 'No security findings.',
  };
  const configure = state === 'Disabled' && data.canConfigureSecurity && (
    <Link
      className="table-link text-primary"
      to={data.securityPlatformId ? '/platforms/edit/' + data.securityPlatformId + '#security' : '/platforms'}>
      Configure security
    </Link>
  );
  if (data.rows.length) return configure && <p className="mt-2 text-center text-xs">{configure}</p>;
  return (
    <div className="dashboard-attention-empty">
      <span aria-hidden="true" className="dashboard-radar">
        <Icon className={state === 'Checked' ? 'text-status-success' : 'text-muted-foreground'} />
      </span>
      <div>
        <p className="font-medium text-foreground">{state ? messages[state] : 'Security checks unavailable.'}</p>
        {configure}
      </div>
    </div>
  );
}

function isSecurityFinding(reason: DashboardFleetReason) {
  return reason.code === 'Host security updates' || reason.code === 'Policy findings';
}

function isMonitoringGap(reason: DashboardFleetReason) {
  return reason.code === 'Security check unverified' || !!coverageGuidance[reason.code];
}

const coverageGuidance: Record<string, string> = {
  'No host check recorded': 'Citadel has no package report for this host. Connect PackageKit to monitor host updates.',
  'Host checks unavailable': 'Citadel has no usable package update report for this host.',
  'Host checks stale': 'The last package query or metadata refresh is at least six hours old.',
  'Host security count unknown': 'The host did not report how many updates are security updates.',
  'Swarm node unavailable': 'Citadel cannot verify the current host update status of a Swarm node.',
  'Security check pending': 'Citadel is waiting for the first completed workload security check.',
  'Security check stale':
    'The last workload security check has expired or no longer applies to the current configuration.',
  'Security check offline': 'The platform is offline. Citadel cannot verify this workload until it reconnects.',
};

const backupGuidance: Record<string, string> = {
  'No backup policies': 'This workload has storage you can back up. Create a backup policy to protect it in Citadel.',
  'Unprotected storage': 'At least one storage mount on this workload has no matching backup policy.',
  'Backup overdue':
    'Citadel has no record of a scheduled run starting for this time. Check the policy schedule and run history.',
};

function primaryReason(reasons: DashboardFleetReason[], tab?: DashboardAttentionTab) {
  switch (tab) {
    case 'Security':
      return reasons.find(isSecurityFinding) ?? reasons.find(isMonitoringGap);
    case 'Backups':
      return reasons.find(({ code }) => code.startsWith('Backup ') || backupGuidance[code]);
    case 'Updates':
      return reasons.find(({ code }) => updateCodes.includes(code));
    default:
      return reasons[0];
  }
}

function hostUpdateLabel(reason: DashboardFleetReason) {
  return `${reason.evidence} host security ${reason.evidence === '1' ? 'update' : 'updates'}`;
}

function Reason({ reason }: { reason: DashboardFleetReason }) {
  const { code, findings, truncated } = reason;
  if (code === 'Host security updates') return <StateBadge tone="warning" value={hostUpdateLabel(reason)} />;
  if (backupGuidance[code] || coverageGuidance[code]) {
    const setup = code === 'No backup policies' || code === 'No host check recorded';
    return <StateBadge tone={setup ? 'info' : 'warning'} value={code} />;
  }
  if (findings) {
    const label =
      code === 'Policy findings'
        ? `${findings.length}${truncated ? '+' : ''} policy ${findings.length === 1 && !truncated ? 'finding' : 'findings'}`
        : code;
    return <StateBadge kind="activity" value="Warning" label={label} />;
  }
  if (code.startsWith('Backup '))
    return (
      <StateBadge
        kind="run"
        value={code.slice(7)}
        label={code === 'Backup Failed' ? 'Latest run failed' : code.slice(7).replace(/([a-z])([A-Z])/g, '$1 $2')}
      />
    );
  if (code.endsWith(' alert')) return <StateBadge kind="alertSeverity" value={code.split(' ')[0]} label={code} />;
  if (code === 'Image update' || code === 'New Git commit')
    return <StateBadge kind="activity" value="Information" label={code} />;
  return <StateBadge value={code} />;
}
const updateCodes = ['Image update', 'New Git commit'];

function groupReasons(reasons: DashboardFleetReason[]) {
  const groups = new Map<string, DashboardFleetReason[]>();
  reasons.forEach((reason, index) => {
    const key = updateCodes.includes(reason.code) ? reason.code : reason.code + index;
    const group = groups.get(key);
    if (group) group.push(reason);
    else groups.set(key, [reason]);
  });
  return [...groups.values()];
}

const shortHash = (value: string) => {
  const separator = value.indexOf(':');
  return separator < 0 ? value.slice(0, 12) : value.slice(0, separator + 13);
};

function Observed({ reason, checked }: { reason: DashboardFleetReason; checked?: boolean }) {
  const format = useProfileDateTimeFormatter();
  if (!reason.observedAt && reason.occurrences <= 1) return null;
  const label =
    reason.code === 'Backup overdue'
      ? 'Scheduled for'
      : reason.code === 'Image update'
        ? 'Last successful check'
        : checked
          ? 'Checked'
          : reason.occurrences > 1
            ? 'First observed'
            : 'Observed';
  return (
    <p className="flex flex-wrap items-center gap-x-1.5 gap-y-1 text-xs text-muted-foreground">
      <Clock3 aria-hidden="true" className="size-3.5" />
      {reason.observedAt && (
        <>
          {label}
          <Timestamp value={reason.observedAt} formatDateTime={format} className="text-xs text-inherit" />
        </>
      )}
      {reason.occurrences > 1 && (
        <span>
          {reason.observedAt && '· '}
          {reason.occurrences} {coverageGuidance[reason.code] ? 'nodes' : 'observations'}
        </span>
      )}
    </p>
  );
}

function Revision({ label, value }: { label: string; value?: string | null }) {
  if (!value) return null;
  return (
    <>
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="min-w-0">
        <CopyToClipboard
          textToCopy={value}
          transform={shortHash}
          textClassName="font-mono text-xs"
          groupClassName="gap-1.5 [&_button]:visible"
        />
      </dd>
    </>
  );
}

function UpdateReasons({ reasons }: { reasons: DashboardFleetReason[] }) {
  const image = reasons[0].code === 'Image update';
  return (
    <ul className="divide-y">
      {reasons.map((reason) => (
        <li
          key={(reason.service ?? '') + (reason.image ?? '') + reason.evidence}
          className="space-y-2 py-3 first:pt-0 last:pb-0">
          {(reason.service || reason.image) && (
            <p className="flex min-w-0 items-baseline gap-1.5 text-sm">
              {reason.service && <span className="shrink-0 font-medium">{reason.service}</span>}
              {reason.image && (
                <span
                  title={reason.image}
                  className={cn('wrap-anywhere font-mono text-xs', reason.service && 'text-muted-foreground')}>
                  {reason.image}
                </span>
              )}
            </p>
          )}
          {image ? (
            <ImageUpdate
              display="inline"
              state={{
                currentDigest: reason.currentEvidence,
                remoteDigest: reason.evidence,
                imageDetails: reason.imageDetails,
              }}
            />
          ) : (
            <dl className="grid grid-cols-[auto_minmax(0,1fr)] items-center gap-x-4 gap-y-1 text-xs">
              <Revision label="Deployed" value={reason.currentEvidence} />
              <Revision label="Latest" value={reason.evidence} />
            </dl>
          )}
          <Observed reason={reason} checked />
        </li>
      ))}
    </ul>
  );
}

function problemGuidance(kind: string, code: string) {
  if (kind === 'Platform') return 'Open the platform to check its connection.';
  if (code === 'Failed') return 'Open the workload and review the last operation in Activities.';
  if (kind === 'Stack') return 'Open Services to check which services are missing or not running as expected.';
  if (kind === 'SwarmService') return 'Open Runtime to check the service tasks and their latest errors.';
  return 'Open the deployment to check the linked container and its recent activity.';
}

function ProblemReason({ kind, reason }: { kind: string; reason: DashboardFleetReason }) {
  const message =
    reason.evidence?.trim() ||
    (kind === 'Platform'
      ? 'Citadel cannot reach this platform.'
      : 'No diagnostic message is available for this status.');
  return (
    <div className="space-y-2 text-sm">
      <p className="leading-relaxed whitespace-pre-wrap select-text [overflow-wrap:anywhere]">{message}</p>
      <p className="text-foreground/75">{problemGuidance(kind, reason.code)}</p>
      <Observed reason={reason} />
    </div>
  );
}

function AttentionRows({ rows, tab }: { rows: DashboardFleetRow[]; tab?: DashboardAttentionTab }) {
  const items = rows.map((row) => <AttentionRow key={row.kind + row.id} row={row} tab={tab} />);
  if (tab !== 'Security') return items;
  const start = rows.findIndex((row) => !row.reasons.some(isSecurityFinding));
  if (start < 0) return items;
  return (
    <>
      {start > 0 && <h3 className="py-1 text-xs font-medium text-muted-foreground">Findings</h3>}
      {items.slice(0, start)}
      <h3 className="py-1 text-xs font-medium text-muted-foreground">Monitoring gaps</h3>
      {items.slice(start)}
    </>
  );
}

function AttentionRow({ row, tab }: { row: DashboardFleetRow; tab?: DashboardAttentionTab }) {
  const Icon = CitadelIcons[row.kind as keyof typeof CitadelIcons] ?? CitadelIcons.Activity;
  const first = primaryReason(row.reasons, tab);
  const second =
    (tab === 'All' || tab === 'Problems' || tab === 'Updates') &&
    row.reasons.find(
      (r) => r.code !== first?.code && (updateCodes.includes(r.code) || (tab === 'All' && isSecurityFinding(r))),
    );
  return (
    <Sheet>
      <SheetTrigger asChild>
        <Button
          variant="ghost"
          className="grid h-auto w-full grid-cols-[1rem_minmax(0,1fr)_1rem] items-center gap-x-3 gap-y-0.5 border-b px-1.5 py-1 text-left @min-[30rem]:flex @min-[30rem]:min-h-8 @min-[30rem]:py-0">
          <Icon className="shrink-0" />
          <span className="flex min-w-0 flex-1 items-baseline gap-2">
            <span title={row.name} className="block truncate font-medium">
              {row.name}
            </span>
            <span className="block shrink-0 text-xs font-normal text-muted-foreground">
              {row.kind.replace(/([a-z])([A-Z])/g, '$1 $2')}
            </span>
          </span>
          <span className="col-span-2 col-start-2 row-start-2 flex flex-wrap gap-1 @min-[30rem]:justify-end">
            {first &&
              (tab === 'Security' && isMonitoringGap(first) ? (
                <StateBadge tone="info" value={first.code} />
              ) : (
                <Reason reason={first} />
              ))}
            {second && <Reason reason={second} />}
            {tab === 'Security' && first && isSecurityFinding(first) && row.reasons.some(isMonitoringGap) && (
              <StateBadge tone="info" value="Monitoring gap" />
            )}
          </span>
          <ChevronRight className="col-start-3 row-start-1 size-3.5" />
        </Button>
      </SheetTrigger>
      <SheetContent className="w-full gap-0 sm:max-w-md">
        <AttentionDetails row={row} />
      </SheetContent>
    </Sheet>
  );
}

// The sheet mounts its children on open. Keep grouping and the alert subscription inside it.
function AttentionDetails({ row }: { row: DashboardFleetRow }) {
  const openAlert = useOpenAlertEventSheet();
  const firstHostGap = row.kind === 'Platform' && row.reasons.find((reason) => coverageGuidance[reason.code]);
  const Icon = CitadelIcons[row.kind as keyof typeof CitadelIcons] ?? CitadelIcons.Activity;
  const kind = formatActivityEvent(row.kind);
  const href =
    row.kind === 'Container'
      ? sourcePath('Container', row)
      : targetPath({ resourceType: row.kind as ActivityResourceType, resourceId: row.id, resourceName: row.name });
  return (
    <>
      <SheetHeader className="shrink-0 flex-row items-center gap-2 border-b pe-12 sm:gap-3">
        <span className="grid size-8 shrink-0 place-items-center border bg-muted/30 text-muted-foreground sm:size-10">
          <Icon aria-hidden="true" className="size-5" />
        </span>
        <div className="min-w-0 flex-1">
          <SheetTitle className="break-words">{row.name}</SheetTitle>
          <SheetDescription className="wrap-anywhere sm:truncate">
            {[kind, row.platformName].filter(Boolean).join(' · ')}
          </SheetDescription>
        </div>
        {href && (
          <Button asChild variant="outline" size="sm" className="shrink-0 font-normal">
            <Link to={href}>
              Open {kind.toLowerCase()} <ArrowUpRight aria-hidden="true" />
            </Link>
          </Button>
        )}
      </SheetHeader>
      <div className="min-h-0 flex-1 space-y-3 overflow-y-auto p-4">
        {groupReasons(row.reasons).map((reasons) => {
          const reason = reasons[0];
          const gap = coverageGuidance[reason.code];
          if (gap || backupGuidance[reason.code]) {
            return (
              <DetailSection key={reason.code} title={reason.code} icon={gap ? Shield : DatabaseBackup}>
                <p className="text-sm">{gap || backupGuidance[reason.code]}</p>
                <Observed reason={reason} checked={!!gap} />
                {reason === firstHostGap && (
                  <Button asChild size="sm" variant="outline" className="font-normal">
                    <Link to={`/platforms/edit/${row.id}#security`}>
                      Review host checks <ArrowUpRight aria-hidden />
                    </Link>
                  </Button>
                )}
              </DetailSection>
            );
          }
          if (reason.code === 'Host security updates') {
            return (
              <DetailSection key={reason.code} title={hostUpdateLabel(reason)} icon={Package}>
                <Observed reason={reason} checked />
                <Button asChild size="sm" variant="outline" className="font-normal">
                  <Link to={`/platforms/edit/${row.id}#security`}>
                    Open host updates <ArrowUpRight aria-hidden />
                  </Link>
                </Button>
              </DetailSection>
            );
          }
          if (reason.findings) {
            const policy = reason.code === 'Policy findings';
            const count = reason.findings.length;
            const securityPath = policy && row.kind === 'Deployment' && deploymentSecurityPath(href, reason.findings);
            return (
              <DetailSection
                key={reason.code}
                title={reason.code}
                icon={Shield}
                footer={reason.observedAt || reason.occurrences > 1 ? <Observed reason={reason} checked /> : undefined}
                actions={
                  policy &&
                  count > 0 && (
                    <StateBadge
                      kind="activity"
                      value="Warning"
                      label={`${count}${reason.truncated ? '+' : ''} ${count === 1 && !reason.truncated ? 'finding' : 'findings'}`}
                    />
                  )
                }>
                {reason.findings.length ? (
                  <FindingList reasons={reason.findings} layout="sheet" />
                ) : (
                  <p>Citadel could not verify the runtime settings.</p>
                )}
                {reason.truncated && <p>Additional findings were omitted.</p>}
                {securityPath && (
                  <Button asChild variant="outline" size="sm" className="font-normal">
                    <Link to={securityPath}>
                      Open security settings <ArrowUpRight aria-hidden />
                    </Link>
                  </Button>
                )}
              </DetailSection>
            );
          }
          const image = reason.code === 'Image update';
          const commit = reason.code === 'New Git commit';
          const alert = reason.code.endsWith(' alert');
          const backup = reason.code.startsWith('Backup ');
          const problem = ['Failed', 'Degraded', 'Offline'].includes(reason.code);
          const tone = backup
            ? resolveBadgeTone(reason.code.slice(7), 'run')
            : problem
              ? resolveBadgeTone(reason.code, 'default')
              : undefined;
          const target = reasons.find((r) => r.target)?.target;
          const title =
            alert && reason.evidence
              ? formatActivityEvent(reason.evidence)
              : image && reasons.length > 1
                ? 'Image updates'
                : formatActivityEvent(reason.code);
          return (
            <DetailSection
              key={reason.code + (reason.target ?? '')}
              title={title}
              tone={tone}
              icon={image ? Package : commit ? GitCommitHorizontal : alert ? Bell : TriangleAlert}
              actions={
                alert && reason.evidence ? (
                  <Reason reason={reason} />
                ) : image && reasons.length > 1 ? (
                  <span className="text-xs text-muted-foreground tabular-nums">{reasons.length} images</span>
                ) : undefined
              }>
              {image || commit ? (
                <UpdateReasons reasons={reasons} />
              ) : backup ? (
                <div className="space-y-2 text-sm">
                  <p className="whitespace-pre-wrap select-text [overflow-wrap:anywhere]">
                    {reason.evidence?.trim() || 'Open the latest backup run to review the result and logs.'}
                  </p>
                  <Observed reason={reason} />
                </div>
              ) : problem ? (
                <ProblemReason kind={row.kind} reason={reason} />
              ) : (
                <>
                  {reason.evidence && !alert && (
                    <div className="min-w-0">
                      <p className="mb-1 text-xs text-muted-foreground">Evidence</p>
                      <CopyToClipboard
                        textToCopy={reason.evidence}
                        textClassName="font-mono text-xs"
                        groupClassName="justify-between [&_button]:visible"
                      />
                    </div>
                  )}
                  <Observed reason={reason} />
                </>
              )}
              {target &&
                (backup ? (
                  <Button asChild variant="outline" size="sm" className="font-normal">
                    <Link to={'/backup-policies/edit/' + row.id + '?runId=' + target + '#runs'}>
                      Open backup run <ArrowUpRight aria-hidden="true" />
                    </Link>
                  </Button>
                ) : (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="font-normal"
                    onClick={() => openAlert(target)}>
                    Open alert <ChevronRight aria-hidden="true" />
                  </Button>
                ))}
            </DetailSection>
          );
        })}
      </div>
    </>
  );
}

function Results({ query, title }: { query: Filter; title: string }) {
  const format = useProfileDateTimeFormatter();
  const openAlert = useOpenAlertEventSheet();
  const [page, setPage] = useState(1);
  const pageSize = 25;
  const read = useDashboardRead('getDashboardFleet', {
    query: { ...query, offset: (page - 1) * pageSize, limit: pageSize },
  });
  const result = read.isError ? undefined : read.data?.data;
  const alerts = query.read === 'OpenAlerts';
  const total = result && attentionCounts(result)[query.tab ?? DashboardAttentionTab.All];
  const pages = total === undefined ? 0 : Math.ceil(total / pageSize);
  const Icon = alerts ? Bell : query.tab === 'Security' ? Shield : TriangleAlert;
  return (
    <>
      <SheetHeader className="shrink-0 flex-row items-center gap-3 border-b pe-12">
        <span className="grid size-10 shrink-0 place-items-center border bg-muted/30 text-muted-foreground">
          <Icon aria-hidden="true" className="size-5" />
        </span>
        <div>
          <SheetTitle>{title}</SheetTitle>
          <SheetDescription aria-live="polite">
            {total != null &&
              (alerts
                ? `${total.toLocaleString()} unresolved`
                : `${total.toLocaleString()} matching ${total === 1 ? 'resource' : 'resources'}`)}
          </SheetDescription>
        </div>
      </SheetHeader>
      <div className="@container min-h-0 flex-1 overflow-y-auto px-4 pb-4">
        {read.isError ? (
          <WidgetNotice>Resource list unavailable.</WidgetNotice>
        ) : !result ? (
          <Loader />
        ) : !result.rows.length ? (
          <p className="p-4 text-sm text-muted-foreground">
            {alerts ? 'No alerts remain on this page.' : 'No resources remain on this page.'}
          </p>
        ) : alerts ? (
          <ul>
            {result.rows.map((row) => {
              const event = row.reasons[0];
              return (
                <TimelineItem
                  key={row.id}
                  format={format}
                  type={row.kind}
                  title={event ? formatActivityEvent(event.code) : row.name}
                  time={event?.observedAt ?? undefined}
                  onOpen={() => openAlert(row.id)}
                  tone={row.state === 'Critical' ? 'failure' : row.state === 'Warning' ? 'warning' : 'info'}
                  statusLabel={row.state}
                  status={<StateBadge kind="alertSeverity" value={row.state} />}
                  context={event && row.name}
                />
              );
            })}
          </ul>
        ) : (
          <AttentionRows rows={result.rows} tab={query.tab} />
        )}
      </div>
      {pages > 0 && (page > pages || pages > 1) && (
        <SheetFooter className="shrink-0 border-t py-2">
          {page > pages ? (
            <PaginationPrevious
              size="sm"
              aria-label={`Go to previous results on page ${pages}`}
              href="#"
              onClick={(event) => {
                event.preventDefault();
                setPage(pages);
              }}
            />
          ) : (
            <PaginationControls currentPage={page} onPageChange={setPage} totalPages={pages} />
          )}
        </SheetFooter>
      )}
    </>
  );
}
function Drill({
  title,
  query,
  children,
  className,
  size,
}: {
  className?: string;
  size?: ComponentProps<typeof Button>['size'];
  title: string;
  query: Filter;
  children: ReactNode;
}) {
  return (
    <Sheet>
      <SheetTrigger asChild>
        <Button
          variant="ghost"
          size={size}
          className={className ?? 'h-auto justify-start whitespace-normal px-1 py-1.5 text-left'}>
          {children}
        </Button>
      </SheetTrigger>
      <SheetContent className="w-full sm:max-w-md">
        {query.read === 'Members' ? (
          <FleetMembers title={title} kinds={query.kinds} state={query.state} tags={query.tags} />
        ) : (
          <Results query={query} title={title} />
        )}
      </SheetContent>
    </Sheet>
  );
}
function FleetSummary({ data, measures, tags }: { data: DashboardFleetPage; measures: string[]; tags: string[] }) {
  const clearScope = useContext(ClearScopeContext);
  const empty =
    measures.includes('Platforms') && measures.includes('Alerts') && data.states.length === 0 && data.alerts === 0;
  const profile = useRead('getCurrentProfile', undefined, { enabled: empty && !tags.length });
  const auth = !profile.isError ? profile.data?.data.authorization : undefined;
  const states = data.states,
    platforms = states.filter((g) => g.kind === 'Platform'),
    workloads = states.filter((g) => g.kind !== 'Platform');
  const sum = (groups: typeof states) => groups.reduce((n, g) => n + g.count, 0);
  const totalPlatforms = sum(platforms);
  const online = platforms.find((g) => g.state === 'Online')?.count ?? 0;

  if (empty) {
    const Icon = CitadelIcons.Platform;
    return (
      <div className="flex min-w-0 flex-wrap items-center gap-3 border-s ps-4">
        <span aria-hidden="true" className="dashboard-card-symbol">
          <Icon className="size-4" />
        </span>
        <span className="font-medium">
          {tags.length ? 'No platforms or workloads match these tags.' : 'No platforms or workloads in view.'}
        </span>
        {tags.length > 0 && clearScope ? (
          <Button variant="outline" size="sm" onClick={clearScope}>
            Clear filters
          </Button>
        ) : !tags.length && (auth?.isAdministrator || auth?.writableResourceTypes?.includes(ResourceType.Platform)) ? (
          <Button variant="outline" size="sm" asChild>
            <Link to="/platforms/add">
              Add platform <ArrowRight aria-hidden="true" />
            </Link>
          </Button>
        ) : null}
      </div>
    );
  }

  const measureControls = measures.map((m) => {
    const Icon = m === 'Platforms' ? CitadelIcons.Platform : m === 'Alerts' ? CitadelIcons.Alert : CitadelIcons.Stack;
    const label = m === 'Platforms' ? 'Platforms online' : m === 'Alerts' ? 'Open alerts' : 'Managed workloads';
    const content = (
      <>
        <span className="dashboard-measure-icon" data-measure={m}>
          <Icon className="size-4 shrink-0" />
        </span>
        <span className="dashboard-measure-reading">
          <span className="dashboard-measure-label">{label}</span>
          <span className="dashboard-measure-figures">
            <strong className="dashboard-measure-value font-medium tabular-nums">
              {m === 'Platforms'
                ? online.toLocaleString() + ' / ' + totalPlatforms.toLocaleString()
                : m === 'Alerts'
                  ? data.alerts.toLocaleString()
                  : sum(workloads).toLocaleString()}
            </strong>
            {m === 'Platforms' && totalPlatforms > 0 && (
              <span className={online === totalPlatforms ? 'text-status-success-foreground' : 'text-muted-foreground'}>
                {Math.round((100 * online) / totalPlatforms)}%
              </span>
            )}
          </span>
        </span>
        <ArrowUpRight aria-hidden="true" className="dashboard-measure-link size-3" />
      </>
    );
    if (m === 'Workloads')
      return (
        <Sheet key={m}>
          <SheetTrigger asChild>
            <Button variant="ghost" className="dashboard-measure">
              {content}
            </Button>
          </SheetTrigger>
          <SheetContent className="w-full sm:max-w-md">
            <SheetHeader className="border-b pe-10">
              <SheetTitle>{label}</SheetTitle>
            </SheetHeader>
            <div className="flex flex-col divide-y px-4">
              {[DashboardStateKind.Deployment, DashboardStateKind.Stack, DashboardStateKind.SwarmService].map((k) => {
                const Icon = CitadelIcons[k];
                return (
                  <Drill key={k} title={kindLabel(k)} query={{ read: 'Members', kinds: k, tags }}>
                    <Icon aria-hidden="true" className="text-muted-foreground" />
                    {kindLabel(k)}
                    <strong className="ms-auto font-medium tabular-nums">
                      {sum(workloads.filter((g) => g.kind === k)).toLocaleString()}
                    </strong>
                    <ChevronRight />
                  </Drill>
                );
              })}
            </div>
          </SheetContent>
        </Sheet>
      );
    return (
      <Drill
        key={m}
        className="dashboard-measure"
        title={label}
        query={m === 'Alerts' ? { read: 'OpenAlerts', tags } : { read: 'Members', kinds: 'Platform', tags }}>
        {content}
      </Drill>
    );
  });
  return <div className="dashboard-measures">{measureControls}</div>;
}
function ReviewOpenAlerts({ tags, hasSummary }: { tags: string[]; hasSummary?: boolean }) {
  const summary = useDashboardRead('getDashboardFleet', { query: { read: 'Summary', tags } }, { enabled: false });
  const alertCount = hasSummary && !summary.isError ? summary.data?.data.alerts : undefined;
  if (alertCount === 0) return null;
  return (
    <>
      <p>Open alerts can include events outside these criteria.</p>
      <Drill title="Open alerts" query={{ read: 'OpenAlerts', tags }}>
        Review {alertCount == null ? '' : alertCount + ' '}open alerts <ArrowRight />
      </Drill>
    </>
  );
}

function ResourceStateDonut({
  states,
  total,
  label,
  statusKind,
}: {
  states: DashboardFleetPage['states'];
  total: number;
  label: string;
  statusKind: Parameters<typeof getStateIconAppearance>[1];
}) {
  const segments = [];
  let counted = 0;
  for (const { state, count } of states) {
    if (count <= 0) continue;
    const start = counted / total;
    counted += count;
    segments.push({ state, start, end: counted / total });
  }
  return (
    <div className="dashboard-state-donut relative grid aspect-square place-items-center">
      <div className="dashboard-state-ring pointer-events-none absolute inset-0" aria-hidden="true">
        {segments.map(({ state, start, end }) => (
          <span
            key={state}
            className={'absolute inset-0 bg-current ' + getStateIconAppearance(state, statusKind).className}
            style={{
              maskImage: `conic-gradient(transparent ${start}turn, black ${start}turn ${end}turn, transparent ${end}turn)`,
            }}
          />
        ))}
      </div>
      <div className="flex max-w-[63%] flex-col items-center text-center">
        <strong className="text-lg font-medium leading-none tabular-nums">{total.toLocaleString()}</strong>
        <span className="mt-1 text-3xs leading-tight text-muted-foreground">{label}</span>
      </div>
    </div>
  );
}

export function FleetTile({
  tile,
  tags,
  enabled,
  previewLimit,
  hasSummary,
}: {
  previewLimit?: number;
  hasSummary?: boolean;
  tile: TileType;
  tags: string[];
  enabled: boolean;
}) {
  const s = tile.settings;
  const [chosen, setKind] = useState<{ base: DashboardStateKind; value: DashboardStateKind }>();
  const kind =
    s.kind === 'ResourceState'
      ? chosen?.base === s.resourceKind
        ? chosen.value
        : s.resourceKind
      : DashboardStateKind.Deployment;
  const defaultTab = s.kind === 'NeedsAttention' ? s.tab : DashboardAttentionTab.All;
  const [override, setTab] = useState<{ base: DashboardAttentionTab; value: DashboardAttentionTab }>();
  const tab = override?.base === defaultTab ? override.value : defaultTab;
  const query: Filter =
    s.kind === 'FleetSummary'
      ? s.measures.includes(DashboardFleetMeasure.Alerts)
        ? { read: 'Summary', tags }
        : {
            read: 'States',
            tags,
            kinds: [
              ...(s.measures.includes(DashboardFleetMeasure.Platforms) ? ['Platform'] : []),
              ...(s.measures.includes(DashboardFleetMeasure.Workloads) ? ['Deployment', 'Stack', 'SwarmService'] : []),
            ].join(','),
          }
      : s.kind === 'ResourceState'
        ? { read: 'States', kinds: kind, tags }
        : {
            read: 'Attention',
            tags,
            kinds: [...s.kinds].sort().join(',') || undefined,
            tab,
            limit: previewLimit ?? s.limit,
          };
  const unavailable = s.kind === 'ResourceState' && kind === 'Container' && tags.length > 0;
  const read = useFleetRead(query, enabled && !unavailable);
  const data = read.data;
  const statusKind = kind === 'Platform' ? 'platform' : kind === 'Container' ? 'container' : undefined;
  const total = data?.states.reduce((n, g) => n + g.count, 0) ?? 0;
  let body: ReactNode;
  let attentionFilter: ReactNode;
  if (unavailable) body = <WidgetNotice>Container tag filtering is unavailable.</WidgetNotice>;
  else if (read.isError) body = <WidgetNotice>{tile.title} unavailable.</WidgetNotice>;
  else if (!data) body = <WidgetSkeleton kind={s.kind} />;
  else if (s.kind === 'FleetSummary') body = <FleetSummary data={data} measures={s.measures} tags={tags} />;
  else if (s.kind === 'ResourceState' && total === 0) {
    const Icon = CitadelIcons[kind];
    body = (
      <div className="flex flex-1 items-center justify-center gap-3 text-muted-foreground">
        <Icon aria-hidden="true" className="size-5 shrink-0" />
        <p>
          No {kindLabel(kind).toLowerCase()} {tags.length ? 'match these tags.' : 'in view.'}
        </p>
      </div>
    );
  } else if (s.kind === 'ResourceState')
    body = (
      <div className="dashboard-distribution">
        <ResourceStateDonut
          states={data.states}
          total={total}
          label={(total === 1 ? kindLabel(kind).slice(0, -1) : kindLabel(kind)).toLowerCase()}
          statusKind={statusKind}
        />
        <div className="dashboard-state-legend">
          {data.states.map((g) => (
            <Drill
              key={g.state}
              title={g.state + ' · ' + kindLabel(kind)}
              query={{ ...query, read: 'Members', state: g.state }}>
              <StateIndicator decorative kind={statusKind} value={g.state} />
              {g.state} <strong className="ms-auto font-medium tabular-nums">{g.count.toLocaleString()}</strong>{' '}
              <span className="dashboard-state-share">
                {new Intl.NumberFormat(undefined, { style: 'percent', maximumFractionDigits: 1 }).format(
                  g.count / total,
                )}
              </span>
            </Drill>
          ))}
        </div>
      </div>
    );
  else {
    const counts = attentionCounts(data);
    attentionFilter = (
      <SegmentedControl
        className="dashboard-attention-filter"
        aria-label="Attention filter"
        value={tab}
        onValueChange={(v) => setTab({ base: defaultTab, value: v as DashboardAttentionTab })}
        options={Object.values(DashboardAttentionTab).map((v) => ({
          value: v,
          label: (
            <>
              {v} <span className="dashboard-tab-count">{counts[v]}</span>
            </>
          ),
        }))}
      />
    );
    body = (
      <>
        <div
          key={tab}
          className={cn(
            'dashboard-queue @container flex min-h-0 flex-1 flex-col overflow-auto',
            counts[tab] > 1 && 'px-4 py-0.5',
          )}>
          <AttentionRows rows={data.rows.slice(0, s.limit)} tab={tab} />
          {tab === 'Security' && <SecurityStatus data={data} />}
          {!data.rows.length && tab !== 'Security' && (
            <div className="dashboard-attention-empty">
              <span aria-hidden="true" className="dashboard-radar">
                <CircleCheck />
              </span>
              <div>
                <p className="font-medium text-foreground">{emptyAttention[tab]}</p>
                {(tab === 'All' || tab === 'Problems') && <ReviewOpenAlerts tags={tags} hasSummary={hasSummary} />}
              </div>
            </div>
          )}
        </div>
        {counts[tab] > 1 && (
          <Drill
            title={tile.title}
            query={query}
            size="sm"
            className="dashboard-widget-footer shrink-0 text-muted-foreground hover:text-foreground">
            View all {counts[tab]} resources <ArrowRight aria-hidden="true" className="size-3.5" />
          </Drill>
        )}
      </>
    );
  }
  return (
    <Tile
      tile={tile}
      pending={!unavailable && (!enabled || read.isLoading)}
      controls={
        s.kind === 'ResourceState' ? (
          <Select
            value={kind}
            onValueChange={(value) => setKind({ base: s.resourceKind, value: value as DashboardStateKind })}>
            <SelectTrigger aria-label="Resource type" className="w-fit self-end">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {Object.values(DashboardStateKind).map((kind) => {
                const Icon = CitadelIcons[kind];
                return (
                  <SelectItem key={kind} value={kind}>
                    <Icon aria-hidden="true" className="size-4 text-muted-foreground" />
                    {kindLabel(kind)}
                  </SelectItem>
                );
              })}
            </SelectContent>
          </Select>
        ) : (
          attentionFilter
        )
      }>
      {body}
    </Tile>
  );
}
export function kindLabel(kind: DashboardStateKind) {
  return {
    Platform: 'Platforms',
    Deployment: 'Deployments',
    Stack: 'Stacks',
    SwarmService: 'Swarm services',
    Container: 'Containers',
  }[kind];
}
