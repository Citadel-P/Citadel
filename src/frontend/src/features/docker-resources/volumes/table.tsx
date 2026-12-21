import { selectionColumn } from '@/components/custom/resource-columns';
import { ByteSize } from '@/features/tags/components';
import { DataTable } from '@/components/ui/data-table';
import { backupCoverageRank } from '@/features/backup-policies/coverage';
import { VolumeView, PlatformType } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { StockFeatures, ColumnDef, sortFn_basic } from '@tanstack/react-table';
import { useMemo, useState } from 'react';
import { Timestamp } from '@/components/custom/timestamp';
import { parseCitadelDate, type DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { useNavigate, useParams } from 'react-router';
import { StateIndicator } from '@/components/custom/state-indicator';
import { useSetSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
import { RowActionMenu } from '@/components/custom/dropdown-with-dialog';
import { truncate } from '@/lib/truncate';
import { VolumeBackupCoverage } from './volume-backup-coverage';
import { usePlatformContext } from '@/lib/context/app-context';
import { VolumeBrowserSheet } from './volume-browser-sheet';
import { volumeUsage } from './volume-usage';
import { createNodeResourceColumn } from '@/components/custom/node-resource-column';
import { SystemBadge } from '@/components/custom/system-badge';

export const VolumesTable = ({
  items,
  actions,
  isLoading,
}: {
  items: VolumeView[];
  isLoading: boolean;
  actions: Record<string, DropdownActionComponent<VolumeView>>;
}) => {
  const setSelectedResources = useSetSelectedResources<VolumeView>('Volume');
  const formatDateTime = useProfileDateTimeFormatter();
  const { currentPlatform } = usePlatformContext();
  const [browsingVolume, setBrowsingVolume] = useState<VolumeView | null>(null);
  const showNode = currentPlatform?.type === PlatformType.DockerSwarm;
  const cols = useMemo(
    () => columns(actions ?? {}, setBrowsingVolume, showNode, formatDateTime),
    [actions, showNode, formatDateTime],
  );

  return (
    <>
      <DataTable
        memoizeRows
        key={currentPlatform?.id}
        getRowId={(volume) => JSON.stringify([volume.dockerNodeId ?? null, volume.id])}
        columns={cols}
        data={items}
        isLoading={isLoading}
        onSelectionChange={setSelectedResources}
      />
      <VolumeBrowserSheet
        open={!!browsingVolume}
        onOpenChange={(open) => !open && setBrowsingVolume(null)}
        volume={browsingVolume}
        platformId={currentPlatform?.id}
      />
    </>
  );
};

const columns = (
  actions: Record<string, DropdownActionComponent<VolumeView>>,
  onBrowse: (volume: VolumeView) => void,
  showNode: boolean,
  formatDateTime: DateTimeFormatter,
): ColumnDef<StockFeatures, VolumeView>[] => [
  selectionColumn<VolumeView>('Select volume'),
  {
    id: 'name',
    accessorFn: (volume) => volume.id,
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <VolumeNameRow volume={row.original} />,
  },
  ...(showNode ? [createNodeResourceColumn<VolumeView>()] : []),
  {
    id: 'created',
    accessorFn: (volume) => parseCitadelDate(volume.createdAt)?.getTime(),
    sortFn: sortFn_basic,
    sortUndefined: 'last',
    header: ({ column }) => <SortableCell cellName="Created" column={column} />,
    cell: ({ row }) => <Timestamp value={row.original.createdAt} formatDateTime={formatDateTime} />,
  },
  {
    id: 'backup',
    accessorFn: (volume) => backupCoverageRank(volume.backupCoverage),
    sortFn: sortFn_basic,
    sortUndefined: 'last',
    header: ({ column }) => <SortableCell cellName="Backup" column={column} />,
    cell: ({ row }) => <VolumeBackupCoverage volume={row.original} compact />,
  },
  {
    accessorKey: 'driver',
    header: ({ column }) => <SortableCell cellName="Driver" column={column} />,
    cell: ({ row }) => <span className="">{row.original.driver}</span>,
  },
  {
    accessorKey: 'scope',
    header: ({ column }) => <SortableCell cellName="Scope" column={column} />,
    cell: ({ row }) => <span className="">{row.original.scope}</span>,
  },
  {
    id: 'size',
    accessorFn: ({ usageData }) => (usageData && usageData.size >= 0 ? usageData.size : undefined),
    sortFn: sortFn_basic,
    sortUndefined: 'last',
    header: ({ column }) => <SortableCell cellName="Size" column={column} />,
    cell: ({ row }) => <ByteSize value={row.original.usageData?.size} />,
  },
  {
    id: 'actions',
    cell: ({ row }) => (
      <RowActionMenu
        resource={row.original}
        actions={actions}
        onAction={(action) => {
          if (action.key === 'browse') onBrowse(row.original);
        }}
      />
    ),
  },
];

const VolumeNameRow = ({ volume }: { volume: VolumeView }) => {
  const { platformId } = useParams<{ platformId: string }>();
  const navigate = useNavigate();
  function onClick() {
    const nodeQuery = volume.dockerNodeId ? `?dockerNodeId=${encodeURIComponent(volume.dockerNodeId)}` : '';
    navigate(`/platforms/${platformId}/volumes/${volume.id}/${nodeQuery}`);
  }
  return (
    <div className="flex items-center whitespace-nowrap">
      <div className="flex items-center">
        <StateIndicator value={volumeUsage(volume)} />
      </div>
      <span
        className="cursor-pointer hover:underline"
        onClick={onClick}
        title={volume.id}
        onKeyDown={(e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            onClick();
          }
        }}
        tabIndex={0}
        role="button"
        aria-label="Show volume details">
        {truncate(volume.id ?? '', 32, 'right')}
      </span>
      {volume.isSystem && (
        <span className="ml-2">
          <SystemBadge description="Citadel system volume" />
        </span>
      )}
    </div>
  );
};
