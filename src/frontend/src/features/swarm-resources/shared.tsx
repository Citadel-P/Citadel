import {
  ContainerStateStatus,
  ContainerStatView,
  PlatformCapabilitiesView,
  PlatformStatus,
  ProblemDetails,
  StackReleaseStatus,
  SwarmServiceOwnership,
  SwarmServiceView,
} from '@/api/generated/api.types';
import { sortFn_basic, type StockFeatures, type ColumnDef } from '@tanstack/react-table';
import SortableCell from '@/components/custom/sortable-cell';
import { CPUCell, MemoryUsageCell } from '@/components/custom/common';
import { EmptyValue } from '@/features/tags/components';
import { AlertMessage } from '@/components/custom/alert-message';
import { Badge } from '@/components/ui/badge';
import { PlatformContext, PlatformInventoryContext } from '@/lib/context/app-context';
import { useRead } from '@/lib/hooks';
import { ReactNode, use, useContext, useMemo } from 'react';
import { LogViewer } from '@/components/custom/log-viewer';
import { parseServiceLogs } from './service-logs';

export const NoResourceActions = () => null;

export const StaleBadge = ({ resource }: { resource: { isStale: boolean } }) =>
  resource.isStale ? <Badge variant="secondary">Stale</Badge> : null;

export const StaleWarning = ({ resource }: { resource: { isStale: boolean } }) =>
  resource.isStale ? (
    <AlertMessage title="Last-known state" type="warning">
      Citadel could not complete the latest Swarm inventory read. This information may be out of date.
    </AlertMessage>
  ) : null;

export const Details = ({ items }: { items: { label: string; value: ReactNode; title?: string }[] }) => (
  <section className="grid gap-x-8 gap-y-4 rounded-md border border-border p-4 sm:grid-cols-2 lg:grid-cols-3">
    {items.map((item) => (
      <Detail key={item.label} {...item} />
    ))}
  </section>
);

export const Detail = ({ label, value, title }: { label: string; value: ReactNode; title?: string }) => (
  <div className="min-w-0">
    <div className="mb-1.5 text-xs font-medium text-muted-foreground">{label}</div>
    <div className="truncate text-sm font-medium text-foreground" title={title}>
      {value}
    </div>
  </div>
);

const NO_TASKS: Parameters<typeof parseServiceLogs>[1] = [];

export const SwarmLogs = ({
  platformId,
  resourceId,
  resource,
  tasks = NO_TASKS,
  capabilities,
}: {
  platformId: string;
  resourceId: string;
  resource: 'service' | 'task';
  tasks?: Parameters<typeof parseServiceLogs>[1];
  capabilities?: PlatformCapabilitiesView | null;
}) => {
  const currentPlatform = useContext(PlatformContext)?.currentPlatform;
  const canViewLogs = capabilities?.canViewLogs === true;
  const platform =
    currentPlatform?.id === platformId
      ? currentPlatform
      : use(PlatformInventoryContext)?.platforms?.find((candidate) => candidate.id === platformId);
  const isOnline = platform?.status === undefined || platform.status === PlatformStatus.Online;
  const serviceLogs = useRead(
    'getSwarmServiceLogs',
    { platformId, resourceId, query: { tail: 100 } },
    { enabled: resource === 'service' && canViewLogs && isOnline },
  );
  const taskLogs = useRead(
    'getSwarmTaskLogs',
    { platformId, resourceId, query: { tail: 100 } },
    { enabled: resource === 'task' && canViewLogs && isOnline },
  );

  const query = resource === 'service' ? serviceLogs : taskLogs;
  const lines = query.data?.data.lines;
  const logs = useMemo(() => parseServiceLogs(lines ?? [], tasks, resource === 'service'), [lines, resource, tasks]);

  if (!canViewLogs || !isOnline) return null;

  const problem = (query.error as { error?: ProblemDetails } | undefined)?.error;
  if (problem) {
    return (
      <AlertMessage title={problem.title ?? 'Unable to load logs'} type="error">
        {problem.detail ?? 'Docker could not return logs for this resource.'}
      </AlertMessage>
    );
  }

  return (
    <>
      <LogViewer
        logs={logs}
        autoScroll={false}
        allowWrap
        timeStamps
        enableContainerFilter={logs.length > 0 && logs.every((entry) => entry.labelled)}
      />
      {query.data?.data.truncated && (
        <p className="mt-2 text-xs text-muted-foreground">The response reached the 1 MiB safety limit.</p>
      )}
    </>
  );
};

export const imageReference = (image: string) => image.split('@sha256:')[0];

export const displayList = (values: string[]) => (values.length ? values.join(', ') : '-');

export const swarmOwnershipLabel = (value: SwarmServiceOwnership) => {
  if (value === SwarmServiceOwnership.System) return 'System';
  if (value === SwarmServiceOwnership.CitadelStack) return 'Citadel Stack';
  if (value === SwarmServiceOwnership.DockerStackExternal) return 'External Docker Stack';
  if (value === SwarmServiceOwnership.CitadelService) return 'Citadel Service';
  if (value === SwarmServiceOwnership.OwnershipConflict) return 'Ownership Conflict';
  return 'Unmanaged';
};

export const isServiceUpdatePaused = (updateState: string) => updateState.toLowerCase().includes('paused');

export const getServiceAvailability = (
  service: Pick<SwarmServiceView, 'desiredTaskCount' | 'isStale' | 'runningTaskCount' | 'updateState'>,
) => {
  const running = Number(service.runningTaskCount);
  const desired = Number(service.desiredTaskCount);
  const tasks = `${running}/${desired} tasks running`;

  if (service.isStale) return { status: StackReleaseStatus.Unknown, tooltip: `Last-known state: ${tasks}` };
  if (desired === 0) return { status: StackReleaseStatus.Stopped, tooltip: 'No active tasks requested' };
  if (running >= desired) return { status: StackReleaseStatus.Healthy, tooltip: tasks };
  if (isServiceUpdatePaused(service.updateState)) {
    return { status: StackReleaseStatus.Degraded, tooltip: `Service update paused; ${tasks}` };
  }
  if (running > 0) return { status: StackReleaseStatus.Degraded, tooltip: tasks };
  return { status: StackReleaseStatus.Failed, tooltip: tasks };
};

export type TaskMetrics = { stats?: Partial<ContainerStatView> | null };

export function taskMetricColumns<T extends TaskMetrics>(): ColumnDef<StockFeatures, T>[] {
  return [
    {
      id: 'cpu',
      accessorFn: (row) => row.stats?.cpuUsage,
      sortFn: sortFn_basic,
      sortUndefined: 'last',
      header: ({ column }) => <SortableCell cellName="CPU" column={column} />,
      cell: ({ row }) =>
        row.original.stats ? (
          <CPUCell state={ContainerStateStatus.Running} stats={row.original.stats} />
        ) : (
          <EmptyValue />
        ),
    },
    {
      id: 'memory',
      accessorFn: (row) => row.stats?.memoryActive,
      sortFn: sortFn_basic,
      sortUndefined: 'last',
      header: ({ column }) => <SortableCell cellName="Memory" column={column} />,
      cell: ({ row }) =>
        row.original.stats ? (
          <MemoryUsageCell state={ContainerStateStatus.Running} stats={row.original.stats} />
        ) : (
          <EmptyValue />
        ),
    },
  ];
}
