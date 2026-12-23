import { useExpiryClock } from './use-expiry-clock';
import { useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { useDockerDaemonGroup } from '@/features/platforms/hooks/useDockerDaemonGroup';
import { DetailSection } from '@/components/custom/resource-detail';
import { SearchField } from '@/components/custom/search-field';
import {
  ArrowUpRight,
  ChevronDown,
  CircleCheck,
  CircleHelp,
  Clock,
  PackageSearch,
  RefreshCw,
  TriangleAlert,
} from 'lucide-react';
import { toast } from 'sonner';
import { ownsErrorFeedback } from '@/lib/action-feedback';
import { StateBadge } from '@/components/custom/state-badge';
import type { HostUpdatesSummary, HostUpdatesView, NodeAgentCoverage, PlatformView } from '@/api/generated/api.types';
import { statusIconClass } from '@/components/custom/status-tone';
import { AlertMessage } from '@/components/custom/alert-message';
import { Timestamp } from '@/components/custom/timestamp';
import { Button } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { useRead, useMutate } from '@/lib/hooks';
import type { DateTimeFormatter } from '@/lib/date-time';
import { requestErrorMessage } from '@/lib/request-error';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';

const freshnessMs = 6 * 3600 * 1000;
const swarmSetupGuide = 'https://docs.citadelplane.com/resources/platforms/security/#host-updates';

export function dockerSecurityOption(options: string[] | null | undefined, name: string) {
  return options?.some((option) => option.split(',').includes('name=' + name));
}

function hostUpdateGuide(platform: PlatformView) {
  const descriptor = platform.platformDescriptor;
  const options = descriptor && descriptor.$type !== 'Kubernetes' ? descriptor.security?.securityOptions : undefined;
  if (dockerSecurityOption(options, 'rootless')) {
    return 'https://docs.citadelplane.com/operations/host-package-updates-rootless/';
  }
  return 'https://docs.citadelplane.com/operations/host-package-updates/';
}

function expiry(value?: HostUpdatesSummary | null) {
  return Math.min(Date.parse(value?.queriedAt ?? ''), Date.parse(value?.refreshedAt ?? '')) + freshnessMs;
}

export function hostUpdateStatus(observation?: HostUpdatesSummary | null, online = true) {
  if (!observation) return 'Unavailable';
  if (online && observation.checking) return 'Checking';
  if (!online || observation.unavailable) return observation.queriedAt ? 'Last known' : 'Unavailable';
  if (!observation.queriedAt || !observation.refreshedAt) return 'Awaiting check';
  const oldest = Math.min(Date.parse(observation.queriedAt), Date.parse(observation.refreshedAt));
  if (!Number.isFinite(oldest) || Date.now() - oldest >= freshnessMs) return 'Last known';
  return observation.total ? `${observation.total} available` : 'Up to date';
}

export function useHostUpdates(platform: PlatformView) {
  const swarm = platform.platformDescriptor?.$type === 'DockerSwarm';
  const args = { id: platform.id };
  const host = useRead('getHostUpdates', args, { enabled: !swarm });
  const cluster = useRead('getSwarmNodeAgentCoverage', args, { enabled: swarm });
  const client = useQueryClient();
  const reconcile = () => {
    void client.invalidateQueries({ queryKey: ['getSwarmNodeAgentCoverage', args] });
    void client.invalidateQueries({ queryKey: ['getHostUpdates', args] });
  };
  useDockerDaemonGroup(swarm ? platform.id : undefined, {
    onSwarmInventoryUpdated: reconcile,
    onSwarmNodeAgentCoverageChanged: reconcile,
  });
  const observation = host.data?.data;
  useExpiryClock([expiry(observation)]);
  const coverage = useCoverageSummary(platform, cluster.data?.data.nodes ?? []);
  const status = hostUpdateStatus(observation, platform.status === 'Online');

  return { host, cluster, coverage, observation, status, guideUrl: hostUpdateGuide(platform) };
}

export function HostUpdatesSection({
  platform,
  canCheck,
  updates,
}: {
  platform: PlatformView;
  canCheck: boolean;
  updates: ReturnType<typeof useHostUpdates>;
}) {
  const swarm = platform.platformDescriptor?.$type === 'DockerSwarm';
  const refresh = useMutate('checkHostUpdates', {
    ...ownsErrorFeedback,
    onSuccess: () =>
      toast.success(swarm ? 'Update check requested on one or more Swarm nodes.' : 'Host update check requested.'),
  });
  const checking = refresh.isPending || (!swarm && updates.status === 'Checking');
  return (
    <DetailSection
      title="Host updates"
      icon={PackageSearch}
      actions={
        canCheck && (
          <Button
            size="sm"
            variant="outline"
            className="font-normal"
            disabled={checking || platform.status !== 'Online'}
            onClick={() => refresh.mutate({ id: platform.id })}>
            <RefreshCw className={checking ? 'motion-safe:animate-spin' : undefined} />
            {checking ? 'Checking…' : 'Check again'}
          </Button>
        )
      }>
      {swarm ? (
        <ClusterUpdates platform={platform} query={updates.cluster} coverage={updates.coverage} />
      ) : (
        <HostUpdateDetails
          guideUrl={updates.guideUrl}
          online={platform.status === 'Online'}
          current={updates.observation}
          status={updates.status}
          loading={updates.host.isLoading}
          error={updates.host.error ? requestErrorMessage(updates.host.error) : undefined}
        />
      )}
      {refresh.error && (
        <div role="alert">
          <AlertMessage type="error" title="Couldn’t start the update check" defaultExpanded>
            {requestErrorMessage(refresh.error)}
          </AlertMessage>
        </div>
      )}
    </DetailSection>
  );
}

function HostDetail({ platform, node, online }: { platform: PlatformView; node: NodeAgentCoverage; online: boolean }) {
  const result = useRead(
    'getHostUpdates',
    node.dataSource === 'ManagerConnector'
      ? { id: platform.id }
      : { id: platform.id, query: { dockerNodeId: node.dockerNodeId } },
  );
  let nodeIssue: string | undefined;
  if (!online && platform.status === 'Online' && node.dockerReachable) {
    nodeIssue = node.compatible ? 'Node inventory is out of date.' : 'The node Agent is incompatible.';
  }
  const current = result.data?.data;
  useExpiryClock([expiry(current)]);
  return (
    <HostUpdateDetails
      guideUrl={node.dataSource === 'ManagerConnector' ? hostUpdateGuide(platform) : swarmSetupGuide}
      online={online}
      nodeIssue={nodeIssue}
      current={current}
      status={hostUpdateStatus(current, online)}
      loading={result.isLoading}
      error={result.error ? requestErrorMessage(result.error) : undefined}
    />
  );
}

function SetupGuide({ href }: { href: string }) {
  return (
    <a className="table-link inline-flex items-center gap-1 text-xs" href={href} target="_blank" rel="noreferrer">
      Host setup guide <ArrowUpRight aria-hidden="true" className="size-3.5" />
    </a>
  );
}

function HostUpdateDetails({
  guideUrl,
  current,
  status,
  online,
  nodeIssue,
  loading,
  error,
}: {
  guideUrl: string;
  current?: HostUpdatesView | null;
  status: string;
  online: boolean;
  nodeIssue?: string;
  loading: boolean;
  error?: string;
}) {
  const fmt = useProfileDateTimeFormatter();
  if (loading) return <p className="text-sm text-muted-foreground">Loading package status…</p>;
  if (error)
    return (
      <AlertMessage type="error" title="Package status unavailable" defaultExpanded>
        {error}
      </AlertMessage>
    );
  if (!current || status === 'Unavailable') {
    if (nodeIssue) return <p className="text-sm text-muted-foreground">{nodeIssue}</p>;
    const failed = online && !!current;
    const Icon = failed ? TriangleAlert : CircleHelp;
    return (
      <div className="flex items-start gap-2.5">
        <Icon
          className={'mt-0.5 size-4 shrink-0 ' + (failed ? statusIconClass.warning : statusIconClass.unknown)}
          aria-hidden="true"
        />
        <div className="space-y-1">
          <p className="text-sm font-medium">
            {!online ? 'Host unreachable' : current ? 'PackageKit check failed' : 'No package check recorded'}
          </p>
          <p className="text-xs leading-relaxed text-muted-foreground">
            {!online
              ? 'Reconnect the host to check for package updates.'
              : current
                ? 'Check that PackageKit is installed and running on the Docker host. Verify that Citadel can reach its D-Bus socket.'
                : 'Host updates require PackageKit. Install it on the Docker host if needed, then connect Citadel to it through a filtered D-Bus socket.'}
          </p>
          {online && <SetupGuide href={guideUrl} />}
        </div>
      </div>
    );
  }
  const stale = status === 'Last known';
  const fresh = !stale && !current.checking && status !== 'Awaiting check';
  const count = `${current.total} ${current.total === 1 ? 'update' : 'updates'}`;
  return (
    <div className="space-y-3">
      <div className="space-y-1.5">
        <div className="flex flex-wrap items-center justify-between gap-x-2 gap-y-1 text-sm">
          <div className="flex items-center gap-2">
            {fresh ? (
              current.total ? (
                `${count} available`
              ) : (
                <>
                  <CircleCheck className={'size-4 ' + statusIconClass.success} aria-hidden="true" />
                  Up to date
                </>
              )
            ) : (
              <>
                <StateBadge value={status} tone={stale ? 'unknown' : current.checking ? 'info' : 'queued'} />
                {current.queriedAt && count}
              </>
            )}
          </div>
          {current.queriedAt && <HostAlertSummary current={current} fmt={fmt} />}
        </div>
        {current.queriedAt && (
          <div className="flex flex-wrap items-center gap-x-1.5 gap-y-1 text-xs text-muted-foreground">
            <Clock aria-hidden="true" className="size-3.5" />
            Last successful check
            <Timestamp value={current.queriedAt} formatDateTime={fmt} className="text-xs" />
          </div>
        )}
        {stale && (
          <p className="text-xs leading-relaxed text-muted-foreground">
            {nodeIssue ??
              (!online
                ? 'The host is unreachable. These results may be out of date.'
                : current.unavailable
                  ? 'The latest PackageKit check failed. Check the host’s package repositories and D-Bus connection.'
                  : 'These results may be out of date.')}
          </p>
        )}
        {stale && online && current.unavailable && <SetupGuide href={guideUrl} />}
      </div>
      {current.total > 0 && <PackageList current={current} />}
    </div>
  );
}

function HostAlertSummary({ current, fmt }: { current: HostUpdatesView; fmt: DateTimeFormatter }) {
  const { securityCount: count, refreshedAt } = current;
  return (
    <div className="flex items-center gap-1">
      {count ? (
        <StateBadge value={`${count} security ${count === 1 ? 'update' : 'updates'}`} tone="warning" />
      ) : (
        <span className="text-xs text-muted-foreground">
          {count === 0 ? '0 security updates' : 'Security count unavailable'}
        </span>
      )}
      <Popover>
        <PopoverTrigger asChild>
          <Button
            type="button"
            variant="ghost"
            size="icon"
            className="size-6 text-muted-foreground"
            aria-label="How host update alerts work">
            <CircleHelp className="size-3.5" />
          </Button>
        </PopoverTrigger>
        <PopoverContent align="end" className="space-y-2 text-xs leading-relaxed" aria-label="Host update alerts">
          <p>
            Only updates marked <strong>Security</strong> by PackageKit count toward the security alert.
          </p>
          <p>
            Citadel refreshes metadata every 6 hours. If enabled, the stale check alert warns when either the last
            refresh or the last package check is 12 hours old.
          </p>
          {refreshedAt && (
            <p className="text-muted-foreground">
              Metadata refreshed <Timestamp value={refreshedAt} formatDateTime={fmt} className="text-xs" />
            </p>
          )}
        </PopoverContent>
      </Popover>
    </div>
  );
}

function PackageList({ current }: { current: HostUpdatesView }) {
  const [search, setSearch] = useState('');
  const term = search.trim().toLowerCase();
  const packages = current.packages.filter((pkg) =>
    [pkg.name, pkg.version, pkg.architecture, pkg.classification ?? 'Unclassified'].some((field) =>
      field.toLowerCase().includes(term),
    ),
  );
  return (
    <div className="space-y-2">
      {(current.packages.length > 6 || search.length > 0) && (
        <SearchField onSearch={setSearch} placeholder="Filter packages…" ariaLabel="Filter displayed packages" />
      )}
      {packages.length > 0 ? (
        <ul aria-label="Available packages" className="max-h-64 divide-y overflow-y-auto">
          {packages.map((pkg, index) => (
            <li className="grid grid-cols-[minmax(0,1fr)_auto] items-baseline gap-x-2 py-2 pr-2" key={index}>
              <p className="wrap-anywhere text-sm">{pkg.name}</p>
              {pkg.classification === 'Security' ? (
                <StateBadge value="Security" tone="warning" />
              ) : (
                <span className="text-xs text-muted-foreground">{pkg.classification ?? 'Unclassified'}</span>
              )}
              <p className="col-span-2 wrap-anywhere text-xs text-muted-foreground">
                <code>{pkg.version}</code>
                {pkg.architecture && ` · ${pkg.architecture}`}
              </p>
            </li>
          ))}
        </ul>
      ) : term ? (
        <p role="status" className="py-2 text-xs text-muted-foreground">
          No matching packages in this list.
        </p>
      ) : null}
      {current.total > current.packages.length && (
        <p className="text-xs text-muted-foreground">
          Showing {packages.length} of {current.total} available updates.
        </p>
      )}
    </div>
  );
}

function useCoverageSummary(platform: PlatformView, nodes: NodeAgentCoverage[]) {
  useExpiryClock(nodes.map((node) => expiry(node.hostUpdates)));
  const items = nodes.map((node) => {
    const online = platform.status === 'Online' && node.dockerReachable && node.compatible && !node.projectionStale;
    return { node, online, label: hostUpdateStatus(node.hostUpdates, online) };
  });
  const fresh = items.filter(({ label }) => label === 'Up to date' || label.endsWith(' available'));
  const affected = fresh.filter(({ node }) => (node.hostUpdates?.total ?? 0) > 0).length;
  const status = affected
    ? `${affected} ${affected === 1 ? 'node has' : 'nodes have'} updates`
    : nodes.length > 0 && fresh.length === nodes.length
      ? 'All nodes up to date'
      : 'Update status incomplete';
  return { items, status, checked: `${fresh.length}/${nodes.length} nodes checked` };
}

function ClusterUpdates({
  platform,
  query,
  coverage: { items, status, checked },
}: {
  platform: PlatformView;
  query: ReturnType<typeof useHostUpdates>['cluster'];
  coverage: ReturnType<typeof useCoverageSummary>;
}) {
  const [expanded, setExpanded] = useState<string>();
  return (
    <>
      {query.isLoading ? (
        <p>Loading Swarm membership…</p>
      ) : query.error ? (
        <AlertMessage type="error" title="Node coverage unavailable" defaultExpanded>
          {requestErrorMessage(query.error)}
        </AlertMessage>
      ) : (
        <>
          <p className="text-sm">
            {status} · {checked}
          </p>
          <ul className="divide-y">
            {items.map(({ node, online, label }) => (
              <li key={node.dockerNodeId}>
                <button
                  type="button"
                  className="group flex w-full items-center gap-2 py-2 text-left text-sm hover:text-primary"
                  aria-expanded={expanded === node.dockerNodeId}
                  onClick={() => setExpanded(expanded === node.dockerNodeId ? undefined : node.dockerNodeId)}>
                  <span className="min-w-0 flex-1 truncate">{node.hostname || node.dockerNodeId}</span>
                  <span className="text-xs text-muted-foreground">{label}</span>
                  <ChevronDown
                    aria-hidden="true"
                    className="size-3.5 text-muted-foreground group-aria-expanded:rotate-180"
                  />
                </button>
                {expanded === node.dockerNodeId && (
                  <div className="mb-2 rounded-md bg-muted/40 p-3">
                    <HostDetail platform={platform} node={node} online={online} />
                  </div>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
    </>
  );
}
