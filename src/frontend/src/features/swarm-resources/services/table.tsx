import { EmptyValue } from '@/features/tags/components';
import { WorkloadServiceHealthCard, WorkloadTaskHealthCard } from '@/features/workload-health/service-card';
import type { HealthResource } from '@/features/workload-health/health';
import {
  ContainerRuntimeView,
  ContainerStateStatus,
  ContainerStatView,
  SwarmTaskView,
} from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { StateBadge } from '@/components/custom/state-badge';
import { StateIndicator } from '@/components/custom/state-indicator';
import { Badge } from '@/components/ui/badge';
import { Checkbox } from '@/components/ui/checkbox';
import { DataTable, canSelectPageRows, pageSelectionState } from '@/components/ui/data-table';
import { RowActionMenu } from '@/components/custom/dropdown-with-dialog';
import { getSwarmTaskIdFromContainerName, getTaskName } from '@/lib/utils';
import { useSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
import { StockFeatures, CellContext, ColumnDef, Row } from '@tanstack/react-table';
import { ChevronDown, ChevronRight } from 'lucide-react';
import { useCallback, useMemo } from 'react';
import { Link, useParams } from 'react-router';
import { getServiceAvailability, imageReference, isServiceUpdatePaused, swarmOwnershipLabel } from '../shared';
import { SwarmServiceListView } from './hooks/useServicesGroup';
import { CPUCell, MemoryUsageCell, UnmanagedResourceIcon } from '@/components/custom/common';
import { getServiceViewRoute } from './actions';

type HealthRowContext = { healthResource?: HealthResource; platformId: string };

type ServiceRow = HealthRowContext & {
  id: string;
  kind: 'service';
  service: SwarmServiceListView;
  tasks: TaskRow[];
};

type TaskRow = HealthRowContext & {
  id: string;
  kind: 'task';
  task: SwarmTaskView;
};

type ServiceTableRow = ServiceRow | TaskRow;

const isServiceRow = (row: ServiceTableRow): row is ServiceRow => row.kind === 'service';

const ServiceHealthCell = ({ row }: CellContext<StockFeatures, ServiceTableRow, unknown>) => {
  const { healthResource, platformId } = row.original;
  if (!healthResource) return null;
  return isServiceRow(row.original) ? (
    <WorkloadServiceHealthCard resource={healthResource} service={row.original.service} platformId={platformId} />
  ) : (
    <WorkloadTaskHealthCard resource={healthResource} task={row.original.task} platformId={platformId} />
  );
};

export const ServicesTable = ({
  items,
  isLoading,
  actions,
  platformId: platformIdProp,
  selectable = true,
  showActions = true,
  emptyState,
  taskContainers,
  healthResource,
}: {
  items: SwarmServiceListView[];
  isLoading: boolean;
  actions: Record<string, DropdownActionComponent<SwarmServiceListView>>;
  platformId?: string;
  selectable?: boolean;
  showActions?: boolean;
  emptyState?: { title: string; description: string };
  taskContainers?: ContainerRuntimeView[];
  healthResource?: HealthResource;
}) => {
  const { platformId: routePlatformId = '' } = useParams<{ platformId: string }>();
  const platformId = platformIdProp ?? routePlatformId;
  const [, setSelectedResources] = useSelectedResources<SwarmServiceListView>('Service');
  const rows = useMemo<ServiceTableRow[]>(
    () =>
      items.map((service) => ({
        id: `service:${service.id}`,
        kind: 'service',
        service,
        healthResource,
        platformId,
        tasks: service.tasks.map((task) => ({ id: `task:${task.id}`, kind: 'task', task, healthResource, platformId })),
      })),
    [items, healthResource, platformId],
  );
  const getSubRows = useCallback((row: ServiceTableRow) => (isServiceRow(row) ? row.tasks : undefined), []);
  const taskContainersById = useMemo(() => mapTaskContainers(items, taskContainers), [items, taskContainers]);
  const serviceStatsById = useMemo(() => mapServiceStats(items, taskContainersById), [items, taskContainersById]);
  const columns = useMemo<ColumnDef<StockFeatures, ServiceTableRow>[]>(() => {
    const allColumns: ColumnDef<StockFeatures, ServiceTableRow>[] = [
      {
        id: 'select',
        header: ({ table }) => (
          <Checkbox
            checked={pageSelectionState(table)}
            disabled={!canSelectPageRows(table)}
            onCheckedChange={(value) => table.toggleAllPageRowsSelected(!!value)}
            aria-label="Select all Services"
          />
        ),
        cell: ({ row }) =>
          isServiceRow(row.original) ? (
            <Checkbox
              checked={row.getIsSelected()}
              onCheckedChange={(value) => row.toggleSelected(!!value)}
              aria-label={`Select Service ${row.original.service.name}`}
            />
          ) : null,
        enableSorting: false,
        enableHiding: false,
      },
      {
        id: 'name',
        accessorFn: (row) => (isServiceRow(row) ? row.service.name : getTaskName(row.task)),
        header: ({ column }) => <SortableCell cellName="Service" column={column} />,
        cell: ({ row }) => <ServiceNameCell row={row} platformId={platformId} />,
      },
      {
        id: 'mode',
        accessorFn: (row) => (isServiceRow(row) ? row.service.mode : 'Task'),
        header: ({ column }) => <SortableCell cellName="Mode" column={column} />,
        cell: ({ row }) => (isServiceRow(row.original) ? row.original.service.mode : 'Task'),
      },
      {
        id: 'runtime',
        header: 'Runtime',
        cell: ({ row }) =>
          isServiceRow(row.original) ? (
            <div className="flex items-center gap-2">
              <span>
                {row.original.service.runningTaskCount}/{row.original.service.desiredTaskCount} replicas
              </span>
              {isServiceUpdatePaused(row.original.service.updateState) && (
                <StateBadge value={row.original.service.updateState} />
              )}
            </div>
          ) : (
            <StateBadge value={row.original.task.desiredState} kind="swarmTask" />
          ),
      },
      {
        id: 'node',
        header: 'Node',
        cell: ({ row }) => {
          if (isServiceRow(row.original)) return <EmptyValue />;
          const task = row.original.task;
          return task.nodeId ? (
            <Link className="table-link" to={`/platforms/${platformId}/nodes/${task.nodeId}`}>
              {task.nodeHostname || task.nodeId.slice(0, 12)}
            </Link>
          ) : (
            <EmptyValue />
          );
        },
      },
      {
        id: 'image',
        accessorFn: (row) => (isServiceRow(row) ? row.service.image : row.task.image),
        header: 'Image',
        cell: ({ row }) => {
          const image = isServiceRow(row.original) ? row.original.service.image : row.original.task.image;
          return (
            <span className="block max-w-72 truncate" title={image}>
              {imageReference(image)}
            </span>
          );
        },
      },
      {
        id: 'health',
        header: 'Health',
        enableSorting: false,
        cell: ServiceHealthCell,
      },
      {
        id: 'cpu',
        header: 'CPU',
        cell: ({ row }) => {
          if (isServiceRow(row.original)) {
            const stats = serviceStatsById.get(row.original.service.id);
            return stats ? <CPUCell state={ContainerStateStatus.Running} stats={stats} /> : <EmptyValue />;
          }

          const container = taskContainersById.get(row.original.task.id);
          return container ? <CPUCell state={container.state} stats={container.containerStat} /> : <EmptyValue />;
        },
      },
      {
        id: 'memory',
        header: 'Memory',
        cell: ({ row }) => {
          if (isServiceRow(row.original)) {
            const stats = serviceStatsById.get(row.original.service.id);
            return stats ? <MemoryUsageCell state={ContainerStateStatus.Running} stats={stats} /> : <EmptyValue />;
          }

          const container = taskContainersById.get(row.original.task.id);
          return container ? (
            <MemoryUsageCell state={container.state} stats={container.containerStat} />
          ) : (
            <EmptyValue />
          );
        },
      },
      {
        id: 'ownership',
        accessorFn: (row) => (isServiceRow(row) ? swarmOwnershipLabel(row.service.ownership) : ''),
        header: ({ column }) => <SortableCell cellName="Ownership" column={column} />,
        cell: ({ row }) =>
          isServiceRow(row.original) ? (
            <span title={row.original.service.ownershipDiagnostic ?? undefined}>
              {swarmOwnershipLabel(row.original.service.ownership)}
              {row.original.service.ownershipDiagnostic ? ' (orphaned)' : ''}
            </span>
          ) : (
            <EmptyValue />
          ),
      },
      {
        id: 'actions',
        cell: ({ row }) =>
          isServiceRow(row.original) ? <RowActionMenu resource={row.original.service} actions={actions} /> : null,
      },
    ];

    return allColumns.filter((column) => {
      if (column.id === 'health') return healthResource !== undefined;
      if (column.id === 'select') return selectable;
      if (column.id === 'actions') return showActions;
      if (column.id === 'cpu' || column.id === 'memory') return taskContainers !== undefined;
      return true;
    });
  }, [
    actions,
    healthResource,
    platformId,
    selectable,
    serviceStatsById,
    showActions,
    taskContainers,
    taskContainersById,
  ]);

  return (
    <DataTable
      columns={columns}
      data={rows}
      isLoading={isLoading}
      getSubRows={getSubRows}
      enableRowSelection={selectable ? (row) => isServiceRow(row) : undefined}
      enableSubRowSelection={false}
      onSelectionChange={
        selectable
          ? (selected) => setSelectedResources(selected.filter(isServiceRow).map((row) => row.service))
          : undefined
      }
      emptyState={emptyState}
    />
  );
};

const mapTaskContainers = (services: SwarmServiceListView[], containers?: ContainerRuntimeView[]) => {
  const result = new Map<string, ContainerRuntimeView>();
  if (!containers?.length) return result;

  const taskIds = new Set(services.flatMap((service) => service.tasks.map((task) => task.id)));
  for (const container of containers) {
    const taskId = getSwarmTaskIdFromContainerName(container.name);
    if (taskId && taskIds.has(taskId)) result.set(taskId, container);
  }

  return result;
};

const mapServiceStats = (services: SwarmServiceListView[], containers: Map<string, ContainerRuntimeView>) => {
  const result = new Map<string, Omit<ContainerStatView, 'containerId'>>();
  for (const service of services) {
    const stats = aggregateTaskStats(service, containers);
    if (stats) result.set(service.id, stats);
  }

  return result;
};

const aggregateTaskStats = (
  service: SwarmServiceListView,
  containers: Map<string, ContainerRuntimeView>,
): Omit<ContainerStatView, 'containerId'> | undefined => {
  const stats = service.tasks
    .map((task) => containers.get(task.id))
    .filter((container): container is ContainerRuntimeView => container?.state === ContainerStateStatus.Running)
    .map((container) => container.containerStat)
    .filter((stat): stat is ContainerStatView => stat !== null && stat !== undefined);
  if (stats.length === 0) return undefined;

  return stats.reduce<Omit<ContainerStatView, 'containerId'>>(
    (total, stat) => ({
      memoryActive: Number(total.memoryActive) + Number(stat.memoryActive ?? 0),
      memoryCache: Number(total.memoryCache) + Number(stat.memoryCache ?? 0),
      cpuUsage: Number(total.cpuUsage) + Number(stat.cpuUsage ?? 0),
      memoryLimit: Number(total.memoryLimit) + Number(stat.memoryLimit ?? 0),
      rxBytes: Number(total.rxBytes) + Number(stat.rxBytes ?? 0),
      txBytes: Number(total.txBytes) + Number(stat.txBytes ?? 0),
      created: Math.max(Number(total.created), Number(stat.created ?? 0)),
    }),
    {
      memoryActive: 0,
      memoryCache: 0,
      cpuUsage: 0,
      memoryLimit: 0,
      rxBytes: 0,
      txBytes: 0,
      created: 0,
    },
  );
};

const ServiceNameCell = ({ row, platformId }: { row: Row<StockFeatures, ServiceTableRow>; platformId: string }) => {
  if (!isServiceRow(row.original)) {
    const task = row.original.task;
    return (
      <div className="flex min-w-0 items-center gap-2 pl-7">
        <StateIndicator value={task.state} kind="swarmTask" />
        <Link
          className="table-link truncate"
          to={`/platforms/${platformId}/tasks/${task.id}`}
          title={getTaskName(task)}>
          {getTaskName(task)}
        </Link>
        {task.isStale && <Badge variant="secondary">Stale</Badge>}
      </div>
    );
  }

  const service = row.original.service;
  const availability = service.isManagedDraft
    ? { status: 'Unknown', tooltip: 'This managed Service has not been deployed yet.' }
    : getServiceAvailability(service);
  const expanded = row.getIsExpanded();
  return (
    <div className="flex min-w-0 items-center gap-2">
      {row.getCanExpand() ? (
        <button
          type="button"
          onClick={row.getToggleExpandedHandler()}
          className="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-full text-muted-foreground hover:bg-accent/70 hover:text-foreground"
          aria-label={expanded ? `Collapse service ${service.name}` : `Expand service ${service.name}`}>
          {expanded ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
        </button>
      ) : (
        <span className="h-5 w-5 shrink-0" />
      )}
      <StateIndicator value={availability.status} tooltip={availability.tooltip} />

      <Link className="table-link truncate" to={getServiceViewRoute(service, platformId)}>
        {service.name || service.id.slice(0, 12)}
      </Link>
      {!service.managedServiceId && service.ownership === 'Unmanaged' && (
        <UnmanagedResourceIcon title={'Unmanaged Service'} />
      )}
      {service.isStale && <Badge variant="secondary">Stale</Badge>}
    </div>
  );
};
