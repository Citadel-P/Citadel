import { EmptyValue } from '@/features/tags/components';
import { imageReference, taskMetricColumns, type TaskMetrics } from '../shared';
import { ContainerStateStatus, ContainerView, SwarmTaskView } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { parseCitadelDate } from '@/lib/date-time';
import { StateIndicator } from '@/components/custom/state-indicator';
import { StateBadge } from '@/components/custom/state-badge';
import { Timestamp } from '@/components/custom/timestamp';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { Badge } from '@/components/ui/badge';
import { DataTable } from '@/components/ui/data-table';
import { getSwarmTaskIdFromContainerName, getTaskName } from '@/lib/utils';
import { StockFeatures, ColumnDef, sortFn_basic, sortFn_alphanumeric } from '@tanstack/react-table';
import { useMemo } from 'react';
import { Link, useParams } from 'react-router';

type TaskRow = SwarmTaskView & TaskMetrics;

export const TasksTable = ({
  items,
  isLoading,
  showService = true,
  showNode = true,
  platformId: platformIdOverride,
  taskContainers,
}: {
  items: SwarmTaskView[];
  isLoading: boolean;
  showService?: boolean;
  showNode?: boolean;
  platformId?: string;
  taskContainers?: ContainerView[];
}) => {
  const { platformId: routePlatformId = '' } = useParams<{ platformId: string }>();
  const platformId = platformIdOverride ?? routePlatformId;
  const formatDateTime = useProfileDateTimeFormatter();
  const showMetrics = taskContainers !== undefined;
  const rows = useMemo<TaskRow[]>(() => {
    if (!taskContainers) return items;
    const result = new Map<string, ContainerView>();
    for (const container of taskContainers) {
      const taskId = getSwarmTaskIdFromContainerName(container.name);
      if (taskId) result.set(taskId, container);
    }
    return items.map((task) => {
      const container = result.get(task.id);
      const stats = container?.state === ContainerStateStatus.Running ? container.lastStats : undefined;
      return { ...task, stats };
    });
  }, [items, taskContainers]);
  const columns = useMemo<ColumnDef<StockFeatures, TaskRow>[]>(() => {
    const result: ColumnDef<StockFeatures, TaskRow>[] = [
      {
        id: 'name',
        accessorFn: getTaskName,
        sortFn: sortFn_alphanumeric,
        header: ({ column }) => <SortableCell cellName="Task" column={column} />,
        cell: ({ row }) => (
          <div className="flex min-w-0 items-center gap-2">
            <StateIndicator value={row.original.state} kind="swarmTask" />
            <Link
              to={`/platforms/${platformId}/tasks/${row.original.id}`}
              className="table-link truncate"
              title={getTaskName(row.original)}>
              {getTaskName(row.original)}
            </Link>
            {row.original.isStale && <Badge variant="secondary">Stale</Badge>}
          </div>
        ),
      },
    ];

    if (showService) {
      result.push({
        id: 'serviceName',
        accessorFn: (task) => (task.serviceId ? task.serviceName || task.serviceId.slice(0, 12) : undefined),
        sortUndefined: 'last',
        header: ({ column }) => <SortableCell cellName="Service" column={column} />,
        cell: ({ row }) =>
          row.original.serviceId ? (
            <Link className="table-link" to={`/platforms/${platformId}/services/${row.original.serviceId}`}>
              {row.original.serviceName || row.original.serviceId.slice(0, 12)}
            </Link>
          ) : (
            <EmptyValue />
          ),
      });
    }

    if (showNode) {
      result.push({
        id: 'nodeHostname',
        accessorFn: (task) => (task.nodeId ? task.nodeHostname || task.nodeId.slice(0, 12) : undefined),
        sortUndefined: 'last',
        header: ({ column }) => <SortableCell cellName="Node" column={column} />,
        cell: ({ row }) =>
          row.original.nodeId ? (
            <Link className="table-link" to={`/platforms/${platformId}/nodes/${row.original.nodeId}`}>
              {row.original.nodeHostname || row.original.nodeId.slice(0, 12)}
            </Link>
          ) : (
            <EmptyValue />
          ),
      });
    }

    result.push(
      {
        accessorKey: 'desiredState',
        header: ({ column }) => <SortableCell cellName="Desired" column={column} />,
        cell: ({ row }) => <StateBadge value={row.original.desiredState} kind="swarmTask" />,
      },
      {
        id: 'image',
        accessorFn: (task) => imageReference(task.image),
        header: ({ column }) => <SortableCell cellName="Image" column={column} />,
        cell: ({ row }) => (
          <span className="block max-w-64 truncate" title={row.original.image}>
            {imageReference(row.original.image)}
          </span>
        ),
      },
    );

    if (showMetrics) result.push(...taskMetricColumns<TaskRow>());

    result.push({
      id: 'statusTimestamp',
      accessorFn: (task) => parseCitadelDate(task.statusTimestamp)?.getTime(),
      sortFn: sortFn_basic,
      sortUndefined: 'last',
      header: ({ column }) => <SortableCell cellName="Updated" column={column} />,
      cell: ({ row }) => <Timestamp value={row.original.statusTimestamp} formatDateTime={formatDateTime} />,
    });
    return result;
  }, [platformId, showNode, showService, showMetrics, formatDateTime]);

  return <DataTable mobileColumns={['name', 'desiredState']} columns={columns} data={rows} isLoading={isLoading} />;
};
