import { EmptyValue } from '@/features/tags/components';
import { PlatformBackupSummary, WorkloadStatusCounts, ProblemDetails } from '@/api/generated/api.types';
import { AlertMessage } from '@/components/custom/alert-message';
import Loader from '@/components/ui/loader';
import { Button } from '@/components/ui/button';
import { useMutate } from '@/lib/hooks';
import { Link } from 'react-router';
import { cn } from '@/lib/utils';
import { useSwarmOverview } from './hooks/useSwarmOverview';
import {
  getBackupMetric,
  getBackupSourceStates,
  PLATFORM_BACKUP_ICON_CLASS_NAME,
} from '@/features/platforms/platform-backups';
import { ArchiveRestore, Boxes, CircleDot, ListTodo, Network, RefreshCw, Server } from 'lucide-react';
import { SwarmQuorumStatus } from './swarm-quorum-status';
import {
  getServiceStates,
  type WorkloadState,
  WorkloadStatusBreakdown,
} from '@/features/platforms/platform-workload-status';
import { categoryColors, resourceColor } from '@/components/custom/category-colors';

export const SwarmPlatformSummary = ({
  platformId,
  networkCount,
  serviceStatusCounts,
  backupSummary,
  isBackupSummaryLoading = false,
  isBackupSummaryError = false,
}: {
  platformId: string;
  networkCount: number | string;
  serviceStatusCounts: WorkloadStatusCounts;
  backupSummary?: PlatformBackupSummary;
  isBackupSummaryLoading?: boolean;
  isBackupSummaryError?: boolean;
}) => {
  const { overview, isLoading, error, refetch } = useSwarmOverview(platformId);
  const refresh = useMutate('refreshSwarmInventory', {
    onSuccess: async () => {
      await refetch();
    },
  });
  const refreshProblem = (refresh.error as unknown as { error?: ProblemDetails } | undefined)?.error;
  const problem = (error as unknown as { error?: ProblemDetails } | undefined)?.error;
  const backupMetric = getBackupMetric(backupSummary, isBackupSummaryLoading, isBackupSummaryError);

  return (
    <section className="space-y-3 pb-3" aria-label="Swarm cluster summary">
      {isLoading && !overview && <Loader />}
      {problem && (
        <AlertMessage title={problem.title ?? 'Unable to load the Swarm'} type="error">
          {problem.detail ?? 'The Swarm summary could not be loaded.'}
        </AlertMessage>
      )}
      {overview?.message && (
        <AlertMessage
          title={overview.health}
          type={overview.health === 'Offline' ? 'error' : 'warning'}
          action={
            overview.isStale && overview.capabilities.canRead ? (
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={refresh.isPending}
                onClick={() => refresh.mutate({ platformId })}>
                <RefreshCw className={refresh.isPending ? 'animate-spin' : undefined} aria-hidden="true" />
                {refresh.isPending ? 'Refreshing…' : 'Refresh inventory'}
              </Button>
            ) : undefined
          }>
          {overview.message}
        </AlertMessage>
      )}
      {refresh.isSuccess && overview?.isStale && (
        <AlertMessage title="Inventory refreshed" type="info">
          The manager inventory is up to date. Check Node Agent connections for remaining stale node-local inventory.
        </AlertMessage>
      )}
      {refresh.isError && overview?.isStale && (
        <AlertMessage title="Inventory refresh failed" type="error">
          {refreshProblem?.detail ?? 'Unable to refresh inventory. Check the Swarm manager connection and try again.'}
        </AlertMessage>
      )}
      <div className="grid grid-cols-2 gap-px overflow-hidden rounded-lg border bg-border shadow-xs lg:grid-cols-3 xl:grid-cols-6">
        <SwarmSummaryMetric
          icon={CircleDot}
          iconClassName={categoryColors.emerald.icon}
          label="Managers"
          value={overview?.managerCount ?? <EmptyValue />}
          to={`/platforms/${platformId}/nodes`}
          detail={
            overview?.quorum ? (
              <SwarmQuorumStatus quorum={overview.quorum} managerCount={overview.managerCount} showCounts={false} />
            ) : undefined
          }
        />
        <SwarmSummaryMetric
          icon={Server}
          iconClassName={categoryColors.cyan.icon}
          label="Nodes"
          value={overview?.nodeCount ?? <EmptyValue />}
          to={`/platforms/${platformId}/nodes`}
        />
        <SwarmSummaryMetric
          icon={Boxes}
          iconClassName={resourceColor('services').icon}
          label="Services"
          value={serviceStatusCounts.total}
          to={`/swarm-services?platformId=${platformId}`}
          states={getServiceStates(serviceStatusCounts)}
        />
        <SwarmSummaryMetric
          icon={ListTodo}
          iconClassName={categoryColors.sky.icon}
          label="Running tasks"
          value={overview ? `${overview.runningTaskCount}/${overview.desiredTaskCount}` : <EmptyValue />}
          to={`/platforms/${platformId}/tasks`}
        />
        <SwarmSummaryMetric
          icon={Network}
          iconClassName={resourceColor('networks').icon}
          label="Networks"
          value={overview?.networkCount ?? networkCount}
          to={`/platforms/${platformId}/networks`}
        />
        <SwarmSummaryMetric
          icon={ArchiveRestore}
          iconClassName={PLATFORM_BACKUP_ICON_CLASS_NAME}
          label="Backups"
          value={backupMetric.value}
          to="/backup-policies"
          states={getBackupSourceStates(backupSummary)}
          detail={backupMetric.detail}
          detailTitle={backupMetric.detailTitle}
        />
      </div>
    </section>
  );
};

const SwarmSummaryMetric = ({
  icon: Icon,
  label,
  value,
  to,
  iconClassName,
  states,
  detail,
  detailTitle,
}: SwarmSummaryMetricProps) => {
  const content = (
    <div className="flex min-w-0 items-start gap-2.5">
      <span className="flex h-8 w-8 shrink-0 items-center justify-center rounded-md bg-accent/60">
        <Icon className={cn('h-4 w-4 text-muted-foreground', iconClassName)} />
      </span>
      <div className="min-w-0">
        <div className="truncate text-2xs font-medium uppercase text-muted-foreground">{label}</div>
        <div className="mt-0.5 flex min-w-0 flex-wrap items-center gap-1.5">
          <span className="truncate text-xl font-semibold tabular-nums text-foreground">{value}</span>
          {detail !== undefined && (
            <span className="text-xs leading-tight tabular-nums text-muted-foreground" title={detailTitle}>
              {detail}
            </span>
          )}
        </div>
        {states && (
          <div className="mt-1">
            <WorkloadStatusBreakdown states={states} showSeparator={false} />
          </div>
        )}
      </div>
    </div>
  );

  return (
    <Link
      to={to}
      className="min-w-0 bg-sidebar p-4 transition-colors hover:bg-accent focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring">
      {content}
    </Link>
  );
};

type SwarmSummaryMetricProps = {
  icon: React.ComponentType<{ className?: string }>;
  label: string;
  value: React.ReactNode;
  to: string;
  iconClassName?: string;
  states?: WorkloadState[];
  detail?: React.ReactNode;
  detailTitle?: string;
};
