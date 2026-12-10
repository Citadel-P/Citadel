import { useExpiryClock } from './use-expiry-clock';
import { useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { useDockerDaemonGroup } from '@/features/platforms/hooks/useDockerDaemonGroup';
import { DetailSection } from '@/components/custom/resource-detail';
import { PackageSearch, RefreshCw, TriangleAlert } from 'lucide-react';
import type { HostUpdatesSummary, HostUpdatesView, NodeAgentCoverage, PlatformView } from '@/api/generated/api.types';
import { statusIconClass } from '@/components/custom/status-tone';
import { AlertMessage } from '@/components/custom/alert-message';
import { Timestamp } from '@/components/custom/timestamp';
import { Button } from '@/components/ui/button';
import { useRead, useMutate } from '@/lib/hooks';
import { requestErrorMessage } from '@/lib/request-error';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';

const freshnessMs = 6 * 3600 * 1000;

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

  return { host, cluster, coverage, observation, status };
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
  const refresh = useMutate('checkHostUpdates');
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
            disabled={refresh.isPending || platform.status !== 'Online'}
            onClick={() => refresh.mutate({ id: platform.id })}>
            <RefreshCw />
            Check again
          </Button>
        )
      }>
      {platform.platformDescriptor?.$type === 'DockerSwarm' ? (
        <ClusterUpdates platform={platform} query={updates.cluster} coverage={updates.coverage} />
      ) : (
        <HostUpdateDetails
          current={updates.observation}
          status={updates.status}
          loading={updates.host.isLoading}
          error={updates.host.error ? requestErrorMessage(updates.host.error) : undefined}
        />
      )}
      {refresh.isSuccess && (
        <p role="status" className="text-xs text-muted-foreground">
          {platform.platformDescriptor?.$type === 'DockerSwarm'
            ? 'At least one node accepted the package check. Each node reports its own result.'
            : 'Package check requested. The result will appear here when the host reports it.'}
        </p>
      )}
      {refresh.error && (
        <p role="alert" className="break-words text-sm text-destructive">
          {requestErrorMessage(refresh.error)}
        </p>
      )}
    </DetailSection>
  );
}

function HostDetail({ platform, node, online = true }: { platform: PlatformView; node?: string; online?: boolean }) {
  const result = useRead(
    'getHostUpdates',
    node ? { id: platform.id, query: { dockerNodeId: node } } : { id: platform.id },
  );
  const current = result.data?.data;
  useExpiryClock([expiry(current)]);
  return (
    <HostUpdateDetails
      current={current}
      status={hostUpdateStatus(current, online && platform.status === 'Online')}
      loading={result.isLoading}
      error={result.error ? requestErrorMessage(result.error) : undefined}
    />
  );
}

function HostUpdateDetails({
  current,
  status,
  loading,
  error,
}: {
  current?: HostUpdatesView | null;
  status: string;
  loading: boolean;
  error?: string;
}) {
  const fmt = useProfileDateTimeFormatter();
  if (loading) return <p className="text-sm text-muted-foreground">Loading package status…</p>;
  if (error)
    return (
      <AlertMessage type="error" title="Package status unavailable">
        {error}
      </AlertMessage>
    );
  if (!current)
    return (
      <div className="flex items-start gap-2.5 rounded-md bg-muted/40 p-3">
        <TriangleAlert className={'mt-0.5 size-4 shrink-0 ' + statusIconClass.warning} aria-hidden="true" />
        <div className="space-y-0.5">
          <p className="text-sm">No package check recorded</p>
          <p className="text-xs text-muted-foreground">
            To see available updates, connect Citadel to PackageKit on this host.{' '}
            <a
              className="table-link"
              href="https://docs.citadelplane.com/operations/host-package-updates/"
              target="_blank"
              rel="noreferrer">
              Host setup guide
            </a>
          </p>
        </div>
      </div>
    );
  return (
    <div className="space-y-2 text-sm">
      <p>{status}</p>
      {status === 'Last known' && (
        <p className="text-xs text-muted-foreground">
          The last successful check found {current.total} {current.total === 1 ? 'update' : 'updates'}. Current package
          status is unknown.
        </p>
      )}
      {status === 'Unavailable' && (
        <p className="text-xs text-muted-foreground">
          Citadel has no successful package check for this host. Check the host connection and PackageKit service.
        </p>
      )}
      {current.queriedAt && (
        <p className="text-xs text-muted-foreground">
          Last successful check <Timestamp value={current.queriedAt} formatDateTime={fmt} className="text-xs" />
        </p>
      )}
      <PackageList current={current} />
    </div>
  );
}

function PackageList({ current }: { current: HostUpdatesView }) {
  return (
    <>
      {current.packages.length > 0 && (
        <ul className="max-h-64 divide-y overflow-y-auto">
          {current.packages.map((pkg, index) => (
            <li className="flex flex-wrap gap-2 py-2" key={index}>
              <span>{pkg.name}</span>
              <code>{pkg.version}</code>
              <span className="text-muted-foreground">
                {pkg.architecture} {pkg.classification}
              </span>
            </li>
          ))}
        </ul>
      )}
      {current.total > current.packages.length && (
        <p className="text-xs text-muted-foreground">
          Showing {current.packages.length} of {current.total} available updates.
        </p>
      )}
    </>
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
        <AlertMessage type="error" title="Node coverage unavailable">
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
                  className="flex w-full items-center justify-between py-2 text-sm"
                  aria-expanded={expanded === node.dockerNodeId}
                  onClick={() => setExpanded(expanded === node.dockerNodeId ? undefined : node.dockerNodeId)}>
                  <span>{node.hostname || node.dockerNodeId}</span>
                  <span className="text-muted-foreground">{label}</span>
                </button>
                {expanded === node.dockerNodeId && (
                  <HostDetail
                    platform={platform}
                    node={node.dataSource === 'ManagerConnector' ? undefined : node.dockerNodeId}
                    online={online}
                  />
                )}
              </li>
            ))}
          </ul>
        </>
      )}
    </>
  );
}
