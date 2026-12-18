import { actionsColumn, platformColumn, selectionColumn, tagsColumn } from '@/components/custom/resource-columns';
import { parseCitadelDate } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { Timestamp } from '@/components/custom/timestamp';
import { workloadHealthColumn, useHealthColumn } from '@/features/workload-health/table';
import { backupColumn } from '@/features/backup-policies/table-coverage';
import { DataTable, DataTableEmptyState } from '@/components/ui/data-table';
import { AutoUpdateStatus, DeploymentView, ResourceControlState } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { sortFns, type ColumnDef, type StockFeatures } from '@tanstack/react-table';
import { useMemo } from 'react';
import { Link, useNavigate } from 'react-router';
import { StateIndicator } from '@/components/custom/state-indicator';
import { useSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
import { HardDrive } from 'lucide-react';
import { formatId } from '@/lib/utils';
import { UPDATE_STATUS_UI, UpdateStatusIcon } from '@/components/custom/common';
import { HoverCard, HoverCardContent, HoverCardTrigger } from '@/components/ui/hover-card';
import { truncate } from '@/lib/truncate';
import { EmptyValue } from '@/features/tags/components';

export const DeploymentsTable = ({
  items,
  actions,
  isLoading,
  emptyState,
}: {
  items: DeploymentView[];
  isLoading: boolean;
  emptyState?: DataTableEmptyState;
  actions: Record<string, DropdownActionComponent<DeploymentView>>;
}) => {
  const [_, setSelectedResources] = useSelectedResources<DeploymentView>('Deployment');
  const showHealth = useHealthColumn('Deployment');
  const cols = useMemo(
    () => columns(actions ?? {}).filter((column) => showHealth || column.id !== 'probeHealth'),
    [actions, showHealth],
  );

  return (
    <DataTable
      columns={cols}
      data={items}
      isLoading={isLoading}
      emptyState={emptyState}
      onSelectionChange={setSelectedResources}
    />
  );
};

const columns = (
  actions: Record<string, DropdownActionComponent<DeploymentView>>,
): ColumnDef<StockFeatures, DeploymentView>[] => [
  selectionColumn<DeploymentView>('Select deployment'),
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <DeploymentNameRow deployment={row.original} />,
    sortFn: (rowA: any, rowB: any): number => rowA.original?.name?.localeCompare(rowB.original?.name),
  },
  {
    id: 'image',
    accessorFn: (row) => row.imageName ?? '',
    header: ({ column }) => <SortableCell cellName="Image" column={column} />,
    cell: ({ row }) => {
      if (!row.original.imageName) return <EmptyValue />;
      return (
        <div className="flex flex-row items-center gap-2">
          <HardDrive width={13} height={13} className="text-foreground/80" />
          <Link
            to={`/platforms/${row.original.platformId}/images/${formatId(row.original.dockerImageId ?? '')}`}
            title={row.original.imageName}
            className="table-link">
            {truncate(row.original.imageName, 32)}
          </Link>
        </div>
      );
    },
    sortFn: sortFns.text,
  },
  {
    id: 'updateStatus',
    accessorFn: (row) => row.autoUpdateState?.status ?? AutoUpdateStatus.Unknown,
    header: ({ column }) => <SortableCell cellName="Update status" column={column} />,
    cell: ({ row }) => <DeploymentUpdateStatusCell deployment={row.original} />,
    sortFn: sortFns.text,
  },
  platformColumn<DeploymentView>(),
  tagsColumn<DeploymentView>(),
  workloadHealthColumn('Deployment'),
  backupColumn<DeploymentView>((row) => ({
    coverage: row.backupCoverage,
    source: { $type: 'Deployment', deploymentId: row.id },
    returnTo: `/deployments/edit/${row.id}/`,
  })),
  actionsColumn(actions),
];

const DeploymentNameRow = ({ deployment }: { deployment: DeploymentView }) => {
  const navigate = useNavigate();
  function onClick() {
    navigate(`/deployments/edit/${deployment.id}/`);
  }
  return (
    <div className="flex items-center whitespace-nowrap">
      <div className="flex items-center">
        <StateIndicator
          value={deployment.status}
          isProcessing={deployment.controlState === ResourceControlState.Processing}
        />
      </div>
      <span
        className="cursor-pointer hover:underline"
        onClick={onClick}
        title={deployment.name}
        onKeyDown={(e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            onClick();
          }
        }}
        tabIndex={0}
        role="button"
        aria-label="Show deployment details">
        {truncate(deployment.name ?? '', 32, 'right')}
      </span>
    </div>
  );
};

const DeploymentUpdateStatusCell = ({ deployment }: { deployment: DeploymentView }) => {
  const formatDateTime = useProfileDateTimeFormatter();
  const state = deployment.autoUpdateState;
  if (!state) return <span className="text-muted-foreground text-sm">Not checked</span>;
  const status = state.status;
  const { label } = UPDATE_STATUS_UI[status];
  if (state.status === AutoUpdateStatus.Unknown) {
    return <span className="text-muted-foreground text-sm">Not checked</span>;
  }
  const trigger = (
    <div className="flex items-center gap-2">
      <UpdateStatusIcon updateStatus={status} />
      <span>{label}</span>
    </div>
  );

  const isUpdateAvailable = status === AutoUpdateStatus.UpdateAvailable;

  return (
    <HoverCard openDelay={150} closeDelay={150}>
      <HoverCardTrigger asChild>
        <div className="inline-flex cursor-default items-center">{trigger}</div>
      </HoverCardTrigger>
      <HoverCardContent align="start" className="w-72 p-4 shadow-lg border-border">
        <div className="flex justify-between items-start mb-4">
          <div className="space-y-1">
            <h4 className="text-sm font-medium leading-none text-foreground">{deployment.imageName}</h4>
            <p className="text-xs text-muted-foreground">
              {parseCitadelDate(state.lastCheckedAt) ? (
                <>
                  Checked{' '}
                  <Timestamp
                    value={state.lastCheckedAt}
                    formatDateTime={formatDateTime}
                    className="text-xs text-inherit"
                  />
                </>
              ) : status === AutoUpdateStatus.UpToDate ? (
                'Not checked since deployment'
              ) : (
                'No update check recorded'
              )}
            </p>
          </div>
          <UpdateStatusIcon updateStatus={status} />
        </div>

        <div className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2.5 text-sm">
          <span className="text-muted-foreground text-xs">Current</span>
          <span className="font-mono text-xs text-foreground/80 truncate" title={state.currentDigest ?? undefined}>
            {formatId(state.currentDigest ?? undefined)}
          </span>

          {isUpdateAvailable && (
            <>
              <span className="text-muted-foreground text-xs">Available</span>
              <span
                className="font-mono text-xs text-status-warning-foreground truncate"
                title={state.remoteDigest ?? undefined}>
                {formatId(state.remoteDigest ?? undefined)}
              </span>
            </>
          )}
        </div>
      </HoverCardContent>
    </HoverCard>
  );
};
