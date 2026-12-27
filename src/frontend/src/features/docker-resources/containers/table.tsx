import { actionsColumn, selectionColumn } from '@/components/custom/resource-columns';
import { EmptyValue } from '@/features/tags/components';
import { memoryBreakdown } from '@/lib/memory-stats';
import { healthOrder } from '@/components/custom/health-status';
import type { ContainerGroupHealth, ContainerHealthItem } from './group-health';
import { ContainerGroupHealthCell } from './group-health-cell';
import { currentHealth } from './health';
import { ContainerTableHealth } from './container-info/container-health-card';
import { backupColumn } from '@/features/backup-policies/table-coverage';
import { DataTable } from '@/components/ui/data-table';
import { StockFeatures, ColumnDef, Row, sortFn_basic, sortFn_alphanumeric } from '@tanstack/react-table';
import {
  ContainerView,
  ContainerStateStatus,
  ContainerStatView,
  PlatformType,
  ResourceControlState,
  StackReleaseStatus,
} from '@/api/generated/api.types';
import { truncate } from '@/lib/truncate';
import { cn, formatId } from '@/lib/utils';
import SortableCell from '@/components/custom/sortable-cell';
import { Link } from 'react-router';
import { CopyToClipboard } from '@/components/custom/copy-to-clipboard';
import { getPublishedPorts, PortsDisplay } from '@/components/custom/ports-display';
import { ImageName } from './container-info/image-name';
import { StateIndicator } from '@/components/custom/state-indicator';
import { useCallback, useMemo, useRef } from 'react';
import { useAtomValue } from 'jotai';
import { containerColumnsAtom } from './table-columns';
import { useSetSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
import { CPUCell, MemoryUsageCell, UnmanagedResourceIcon } from '@/components/custom/common';
import { ChevronDown, ChevronRight } from 'lucide-react';
import {
  ContainerActionResource,
  ContainerStackGroupResource,
  isContainerAdoptionAvailable,
  isContainerStackGroup,
} from './actions';
import { usePlatformContext } from '@/lib/context/app-context';
import { SystemContainerBadge } from './system-container-badge';
import { isVisibleContainer, normalizeContainerSelection } from './selection';
import { stackBackupTarget } from '@/features/stacks/backup-cell';
import { groupBackupCoverage } from './group-backup-coverage';

type ContainerTableRow =
  | ContainerView
  | (ContainerStackGroupResource & {
      stackBackupCoverage?: ContainerView['backupCoverage'];
      healthSummary?: ContainerGroupHealth;
    });
type PlatformResourceLimits = {
  memoryTotal: number;
  cpuCount: number;
};

export const ContainersTable = ({
  items,
  isLoading,
  actions,
}: {
  items: ContainerHealthItem[];
  isLoading: boolean;
  actions: Record<string, DropdownActionComponent<ContainerActionResource>>;
}) => {
  const { currentPlatform } = usePlatformContext();
  const setSelectedResources = useSetSelectedResources<ContainerActionResource>('Container');
  const lastSelectionKeyRef = useRef('');
  const memoryTotal = toNumber(currentPlatform?.memTotal);
  const cpuCount = toNumber(currentPlatform?.cpuCount);
  const rows = useMemo(() => buildContainerRows(items, { memoryTotal, cpuCount }), [items, memoryTotal, cpuCount]);
  const visibleColumns = useAtomValue(containerColumnsAtom);
  const cols = useMemo(
    () =>
      columns(
        actions ?? {},
        currentPlatform?.type,
        currentPlatform?.type === PlatformType.DockerSwarm ? undefined : currentPlatform?.memTotal,
      ).filter((column) => {
        const id = column.id ?? ('accessorKey' in column ? String(column.accessorKey) : '');
        return (
          !['containerId', 'image', 'health', 'CPU', 'memory', 'ports'].includes(id) || visibleColumns[id] !== false
        );
      }),
    [actions, currentPlatform?.type, currentPlatform?.memTotal, visibleColumns],
  );
  const getSubRows = useCallback(
    (row: ContainerTableRow) => (isContainerStackGroup(row) ? row.containers : undefined),
    [],
  );
  const handleSelectionChange = useCallback(
    (selectedRows: ContainerTableRow[]) => {
      const selectedResources = normalizeContainerSelection(selectedRows);
      const selectionKey = selectedResources.map(getSelectionSignature).sort().join('|');

      if (selectionKey === lastSelectionKeyRef.current) return;

      lastSelectionKeyRef.current = selectionKey;
      setSelectedResources(selectedResources);
    },
    [setSelectedResources],
  );

  return (
    <DataTable
      memoizeRows
      columnClassNames={NUMERIC_COLUMNS}
      expansionStorageKey={currentPlatform?.id ? `containers-expanded:${currentPlatform.id}` : undefined}
      columns={cols}
      data={rows}
      isLoading={isLoading}
      getSubRows={getSubRows}
      getRowClassName={(row) =>
        cn(
          row.depth > 0 && 'bg-muted/30 even:bg-muted/30 hover:bg-muted/50 data-[state=selected]:bg-muted/60',
          !isContainerStackGroup(row.original) && isStopped(row.original.state) && STOPPED_ROW,
        )
      }
      onSelectionChange={handleSelectionChange}
    />
  );
};

const STOPPED_ROW = 'md:[&>td:not(:first-child):not(:nth-child(2)):not(:last-child)]:opacity-50';
const isStopped = (state: ContainerStateStatus) =>
  [ContainerStateStatus.Created, ContainerStateStatus.Exited, ContainerStateStatus.Dead].includes(state);

const NUMERIC =
  'text-right tabular-nums [&_button]:[text-align:inherit] [&>div]:flex-row-reverse [&>div_svg]:mr-2 [&>div_svg]:ml-0';
const NUMERIC_COLUMNS = { CPU: NUMERIC, memory: NUMERIC };

const currentStats = (row: ContainerTableRow) =>
  row.state === ContainerStateStatus.Running && !row.projectionStaleSince ? row.lastStats : undefined;

const formatPublishedPorts = (count: number) => (count ? `${count} ${count === 1 ? 'port' : 'ports'}` : '-');

const getSelectionSignature = (resource: ContainerActionResource): string => {
  return [
    resource.id,
    resource.platformId,
    resource.containerId,
    resource.name,
    resource.stack,
    resource.stackId,
    !isContainerStackGroup(resource) && resource.projectStackId,
    !isContainerStackGroup(resource) && resource.canImportStack,
    resource.deploymentId,
    resource.state,
    resource.controlState,
    resource.isSystem,
    resource.isSwarmTask,
    resource.projectionStaleSince,
    resource.capabilities?.canRead,
    resource.capabilities?.canWrite,
    resource.capabilities?.canExecute,
    resource.capabilities?.canInspect,
    isContainerStackGroup(resource) ? resource.containers.map(getSelectionSignature).sort().join(',') : '',
  ].join(':');
};

const columns = (
  actions: Record<string, DropdownActionComponent<ContainerActionResource>>,
  platformType?: PlatformType,
  hostMemory?: number,
): ColumnDef<StockFeatures, ContainerTableRow>[] => {
  const result: ColumnDef<StockFeatures, ContainerTableRow>[] = [
    selectionColumn<ContainerTableRow>('Select row'),
    {
      id: 'name',
      accessorFn: getDisplayName,
      sortFn: sortFn_alphanumeric,
      header: ({ column }) => <SortableCell cellName="Name" column={column} />,
      cell: ({ row }) => (
        <ContainerNameCell row={row.original} depth={row.depth} tableRow={row} platformType={platformType} />
      ),
    },
    {
      id: 'image',
      accessorFn: (row) => (isContainerStackGroup(row) ? undefined : row.imageView?.name),
      sortUndefined: 'last',
      header: ({ column }) => <SortableCell cellName="Image" column={column} />,
      cell: ({ row }) =>
        isContainerStackGroup(row.original) || !row.original.imageView ? (
          <EmptyValue />
        ) : (
          <ImageName image={row.original.imageView} />
        ),
    },
    {
      id: 'health',
      sortFn: (a, b) => healthOrder.indexOf(a.getValue('health')) - healthOrder.indexOf(b.getValue('health')),
      accessorFn: (row) => (isContainerStackGroup(row) ? (row.healthSummary?.status ?? 'Unknown') : currentHealth(row)),
      header: ({ column }) => <SortableCell cellName="Health" column={column} />,
      cell: ({ row }) =>
        isContainerStackGroup(row.original) ? (
          <ContainerGroupHealthCell name={row.original.name} summary={row.original.healthSummary} />
        ) : (
          <ContainerTableHealth container={row.original} />
        ),
    },
    {
      id: 'containerId',
      accessorFn: (row) => (isContainerStackGroup(row) ? undefined : row.containerId),
      sortUndefined: 'last',
      header: ({ column }) => <SortableCell cellName="ID" column={column} />,
      cell: ({ row }) =>
        isContainerStackGroup(row.original) ? (
          <EmptyValue />
        ) : (
          <CopyToClipboard
            textToCopy={row.original.containerId}
            transform={() => row.original.containerId?.slice(0, 12)}
            groupClassName="rowid"
            textClassName="text-sm text-muted-foreground"
          />
        ),
    },
    ...(platformType === PlatformType.DockerSwarm
      ? [
          {
            id: 'nodeHostname',
            accessorFn: (row) =>
              isContainerStackGroup(row)
                ? 'Multiple nodes'
                : row.dockerNodeId
                  ? (row.nodeHostname ?? formatId(row.dockerNodeId))
                  : 'Manager',
            header: ({ column }: any) => <SortableCell cellName="Node" column={column} />,
            cell: ({ row }: any) => {
              if (isContainerStackGroup(row.original))
                return <span className="text-sm text-muted-foreground">Multiple nodes</span>;
              const nodeId = row.original.dockerNodeId;
              return nodeId ? (
                <Link
                  to={`../nodes/${nodeId}`}
                  className="table-link truncate"
                  title={row.original.nodeHostname ?? nodeId}>
                  {row.original.nodeHostname ?? formatId(nodeId)}
                </Link>
              ) : (
                <span className="text-sm text-muted-foreground">Manager</span>
              );
            },
          } as ColumnDef<StockFeatures, ContainerTableRow>,
        ]
      : []),
    {
      id: 'CPU',
      accessorFn: (row) => currentStats(row)?.cpuUsage,
      sortFn: sortFn_basic,
      sortUndefined: 'last',
      header: ({ column }) => <SortableCell cellName="CPU" column={column} />,
      cell: ({ row }) => {
        const stats = currentStats(row.original);
        return stats ? <CPUCell className="text-sm" state={row.original.state} stats={stats} /> : <EmptyValue />;
      },
    },
    {
      id: 'memory',
      accessorFn: (row) => currentStats(row)?.memoryActive,
      sortFn: sortFn_basic,
      sortUndefined: 'last',
      header: ({ column }) => <SortableCell cellName="Memory" column={column} />,
      cell: ({ row }) => {
        const stats = currentStats(row.original);
        return stats ? (
          <MemoryUsageCell className="text-sm" hostMemory={hostMemory} state={row.original.state} stats={stats} />
        ) : (
          <EmptyValue />
        );
      },
    },
    {
      id: 'ports',
      accessorFn: publishedPorts,
      sortFn: (a, b, id) => {
        const left = a.getValue<number[]>(id);
        const right = b.getValue<number[]>(id);
        return left.length - right.length || (left[0] ?? 0) - (right[0] ?? 0);
      },
      header: ({ column }) => <SortableCell cellName="Ports" column={column} />,
      cell: ({ row }) =>
        isContainerStackGroup(row.original) ? (
          <span className="text-sm text-muted-foreground">
            {formatPublishedPorts(row.getValue<number[]>('ports').length)}
          </span>
        ) : (
          <PortsDisplay ports={row.original.ports} compact maxVisible={1} className="text-sm" empty={<EmptyValue />} />
        ),
    },
    backupColumn<ContainerTableRow>((row) => {
      if (!isContainerStackGroup(row))
        return {
          coverage: row.backupCoverage,
          source: { $type: 'Container', containerId: row.containerId, platformId: row.platformId },
          returnTo: `/platforms/${row.platformId}/containers/${row.id}`,
        };
      if (row.stackId) return stackBackupTarget(row.stackId, row.stackBackupCoverage);
      return {
        coverage: groupBackupCoverage(row.containers),
        source: { $type: 'ContainerGroup', platformId: row.platformId },
        returnTo: `/platforms/${row.platformId}/containers`,
      };
    }),
    actionsColumn(actions),
  ];

  return result;
};

const ContainerNameCell = ({
  row,
  depth,
  tableRow,
  platformType,
}: {
  row: ContainerTableRow;
  depth: number;
  tableRow: Row<StockFeatures, ContainerTableRow>;
  platformType?: PlatformType;
}) => {
  if (isContainerStackGroup(row)) {
    const expanded = tableRow.getIsExpanded();

    return (
      <div className="flex min-w-0 items-center gap-2 max-md:flex-wrap">
        <button
          type="button"
          onClick={tableRow.getToggleExpandedHandler()}
          className="inline-flex size-5 max-md:size-8 shrink-0 items-center justify-center rounded-full text-muted-foreground hover:bg-accent/70 hover:text-foreground"
          aria-label={expanded ? 'Collapse stack' : 'Expand stack'}>
          {expanded ? <ChevronDown className="h-3.5 w-3.5" /> : <ChevronRight className="h-3.5 w-3.5" />}
        </button>
        <StateIndicator
          value={row.displayStatus === StackReleaseStatus.Healthy ? ContainerStateStatus.Running : row.displayStatus}
          kind={row.displayStatus === StackReleaseStatus.Healthy ? 'container' : undefined}
          tooltip={
            row.displayStatus === StackReleaseStatus.Healthy
              ? 'All containers are running. Health is shown on each container.'
              : undefined
          }
          isProcessing={row.controlState === ResourceControlState.Processing}
        />
        <button
          type="button"
          onClick={tableRow.getToggleExpandedHandler()}
          className="truncate cursor-pointer text-left text-sm font-medium text-foreground hover:underline"
          title={row.name}>
          {truncate(row.name, 28)}
        </button>
        <span className="shrink-0 text-xs tabular-nums text-muted-foreground max-md:basis-full max-md:pl-10">
          {row.containers.length} {row.containers.length === 1 ? 'container' : 'containers'}
        </span>
        {row.isSystem ? (
          <SystemContainerBadge stack />
        ) : (
          !row.stackId && (
            <UnmanagedResourceIcon title={row.isSwarmTask ? 'Unmanaged Swarm Stack' : 'Unmanaged stack'} />
          )
        )}
      </div>
    );
  }

  return (
    <div className={cn('flex min-w-0 items-center gap-2', depth > 0 && 'pl-7')}>
      <StateIndicator
        value={row.projectionStaleSince ? ContainerStateStatus.Unknown : (row.state ?? ContainerStateStatus.Exited)}
        isProcessing={row.controlState === ResourceControlState.Processing}
        kind="container"
        tooltip={
          row.projectionStaleSince
            ? (row.projectionStaleReason ?? 'Last-known state; the owning Node Agent is unavailable.')
            : undefined
        }
      />
      <Link to={`./${row.id}`} className="table-link block truncate font-normal" title={row.name}>
        {truncate(getDisplayName(row), 32)}
      </Link>
      {row.isSystem ? (
        <SystemContainerBadge role={row.systemRole} />
      ) : !row.isSwarmTask ? (
        isContainerAdoptionAvailable(row, platformType) && <UnmanagedResourceIcon title="Unmanaged Container" />
      ) : null}
    </div>
  );
};

export const buildContainerRows = (
  containers: ContainerHealthItem[],
  platformLimits: PlatformResourceLimits,
): ContainerTableRow[] => {
  const stackGroups = new Map<string, ContainerHealthItem[]>();
  const orderedRows: Array<{ type: 'stack'; stackName: string } | { type: 'container'; container: ContainerView }> = [];

  for (const container of containers) {
    if (!isVisibleContainer(container)) continue;

    const stackName = container.stack?.trim();

    if (!stackName) {
      orderedRows.push({ type: 'container', container });
      continue;
    }

    if (!stackGroups.has(stackName)) {
      stackGroups.set(stackName, []);
      orderedRows.push({ type: 'stack', stackName });
    }

    stackGroups.get(stackName)?.push(container);
  }

  return orderedRows.flatMap<ContainerTableRow>((row) => {
    if (row.type === 'container') return [row.container];

    const groupContainers = stackGroups.get(row.stackName) ?? [];
    if (groupContainers.length === 0) return [];

    return [createStackGroup(row.stackName, groupContainers, platformLimits)];
  });
};

const createStackGroup = (
  stackName: string,
  containers: ContainerHealthItem[],
  platformLimits: PlatformResourceLimits,
): ContainerStackGroupResource & {
  stackBackupCoverage?: ContainerView['backupCoverage'];
  healthSummary?: ContainerGroupHealth;
} => {
  const firstContainer = containers[0];
  const stackIds = Array.from(new Set(containers.map((container) => container.stackId).filter(Boolean)));
  const stackId = stackIds.length === 1 ? stackIds[0] : null;

  return {
    id: `stack:${stackId ?? stackName}`,
    platformId: firstContainer.platformId,
    name: stackName,
    containerId: `stack:${stackId ?? stackName}`,
    state: getStackState(containers),
    controlState: containers.some((container) => container.controlState === ResourceControlState.Processing)
      ? ResourceControlState.Processing
      : ResourceControlState.Idle,
    stackId,
    stack: stackName,
    lastStats: aggregateStats(containers, platformLimits),
    ports: {},
    deploymentId: null,
    isSystem: containers.some((container) => container.isSystem),
    isSwarmTask: containers.length > 0 && containers.every((container) => container.isSwarmTask),
    systemRole: null,
    imageView: null,
    displayStatus: getStackDisplayStatus(containers),
    healthSummary: firstContainer.stackHealth,
    stackBackupCoverage: containers.find((c) => c.stackId === stackId)?.stackBackupCoverage,
    capabilities: firstContainer.capabilities,
    projectionStaleSince: containers.some((container) => container.projectionStaleSince)
      ? (containers.find((container) => container.projectionStaleSince)?.projectionStaleSince ?? null)
      : null,
    containers,
    isStackGroup: true,
  };
};

const getStackDisplayStatus = (containers: ContainerView[]) => {
  if (containers.length === 0) return StackReleaseStatus.Unknown;
  if (containers.some((container) => container.projectionStaleSince)) return StackReleaseStatus.Degraded;
  if (containers.every((container) => container.state === ContainerStateStatus.Running))
    return StackReleaseStatus.Healthy;
  if (containers.every((container) => container.state === ContainerStateStatus.Paused))
    return StackReleaseStatus.Paused;
  if (
    containers.every((container) =>
      [ContainerStateStatus.Exited, ContainerStateStatus.Offline].includes(container.state),
    )
  ) {
    return StackReleaseStatus.Stopped;
  }
  if (
    containers.some((container) => [ContainerStateStatus.Dead, ContainerStateStatus.Offline].includes(container.state))
  ) {
    return StackReleaseStatus.Failed;
  }
  if (
    containers.some((container) =>
      [ContainerStateStatus.Restarting, ContainerStateStatus.Removing, ContainerStateStatus.Created].includes(
        container.state,
      ),
    )
  ) {
    return StackReleaseStatus.Pending;
  }

  return StackReleaseStatus.Degraded;
};

const getStackState = (containers: ContainerView[]) => {
  if (containers.some((container) => container.state === ContainerStateStatus.Running))
    return ContainerStateStatus.Running;
  if (containers.some((container) => container.state === ContainerStateStatus.Restarting)) {
    return ContainerStateStatus.Restarting;
  }
  if (containers.every((container) => container.state === ContainerStateStatus.Paused))
    return ContainerStateStatus.Paused;
  if (containers.some((container) => container.state === ContainerStateStatus.Paused))
    return ContainerStateStatus.Paused;
  if (containers.every((container) => container.state === ContainerStateStatus.Exited))
    return ContainerStateStatus.Exited;
  if (containers.every((container) => container.state === ContainerStateStatus.Offline))
    return ContainerStateStatus.Offline;
  if (containers.some((container) => container.state === ContainerStateStatus.Removing))
    return ContainerStateStatus.Removing;
  if (containers.some((container) => container.state === ContainerStateStatus.Dead)) return ContainerStateStatus.Dead;
  if (containers.some((container) => container.state === ContainerStateStatus.Created))
    return ContainerStateStatus.Created;

  return containers[0]?.state ?? ContainerStateStatus.Unknown;
};

const aggregateStats = (
  containers: ContainerHealthItem[],
  platformLimits: PlatformResourceLimits,
): ContainerStackGroupResource['lastStats'] => {
  containers = containers.filter((container) => !container.projectionStaleSince);
  if (!containers.some((container) => container.lastStats)) return null;
  const memoryLimit = getAggregateMemoryLimit(containers, platformLimits.memoryTotal);
  const breakdowns = containers.map((container) =>
    container.lastStats ? memoryBreakdown(container.lastStats) : undefined,
  );
  const activeCache =
    breakdowns.length > 0 && breakdowns.every((stat) => stat?.activeCache != null)
      ? breakdowns.reduce((total, stat) => total + stat!.activeCache!, 0)
      : null;
  const cpuLimit = platformLimits.cpuCount > 0 ? platformLimits.cpuCount * 100 : 0;

  return {
    memoryActive: clampToLimit(sumStat(containers, 'memoryActive'), memoryLimit),
    memoryCache: clampToLimit(sumStat(containers, 'memoryCache'), memoryLimit),
    memoryActiveCache: activeCache == null ? null : clampToLimit(activeCache, memoryLimit),
    cpuUsage: clampToLimit(sumStat(containers, 'cpuUsage'), cpuLimit),
    memoryLimit,
    rxBytes: sumStat(containers, 'rxBytes'),
    txBytes: sumStat(containers, 'txBytes'),
  };
};

const getAggregateMemoryLimit = (containers: ContainerView[], platformMemoryTotal: number) => {
  const limits = containers.map((container) => toNumber(container.lastStats?.memoryLimit)).filter((limit) => limit > 0);

  if (limits.length === 0) return platformMemoryTotal;

  if (platformMemoryTotal > 0) {
    const sumEffectiveLimits = limits.reduce((sum, limit) => sum + Math.min(limit, platformMemoryTotal), 0);
    return Math.min(sumEffectiveLimits, platformMemoryTotal);
  }

  const firstLimit = limits[0];
  const allLimitsMatch = limits.every((limit) => limit === firstLimit);
  return allLimitsMatch ? firstLimit : limits.reduce((sum, limit) => sum + limit, 0);
};

const clampToLimit = (value: number, limit: number) => (limit > 0 ? Math.min(value, limit) : value);

const sumStat = (containers: ContainerView[], key: keyof ContainerStatView) =>
  containers.reduce((sum, container) => sum + toNumber(container.lastStats?.[key]), 0);

const toNumber = (value: number | string | null | undefined) => {
  if (typeof value === 'number') return value;
  if (typeof value === 'string') {
    const parsed = Number(value);
    return Number.isFinite(parsed) ? parsed : 0;
  }

  return 0;
};

const getDisplayName = (row: ContainerTableRow) =>
  isContainerStackGroup(row) ? row.name : (row.name?.replace(/^\//, '') ?? '');

const publishedPorts = (row: ContainerTableRow) =>
  (isContainerStackGroup(row) ? row.containers : [row])
    .flatMap((container) => getPublishedPorts(container.ports).map((port) => Number(port.hostPort)))
    .sort((a, b) => a - b);
