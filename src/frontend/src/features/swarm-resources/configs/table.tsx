import { SwarmConfigView } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { Timestamp } from '@/components/custom/timestamp';
import { Badge } from '@/components/ui/badge';
import { DataTable, canSelectPageRows, pageSelectionState } from '@/components/ui/data-table';
import { Checkbox } from '@/components/ui/checkbox';
import { StateIndicator } from '@/components/custom/state-indicator';
import { RowActionMenu } from '@/components/custom/dropdown-with-dialog';
import { useSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { useMemo } from 'react';
import { Link, useParams } from 'react-router';
import { displayList } from '../shared';
import { SwarmResourceEditDialog } from '../resource-edit-dialog';
import { useState } from 'react';

export const ConfigsTable = ({
  items,
  actions,
  isLoading,
}: {
  items: SwarmConfigView[];
  actions: Record<string, DropdownActionComponent<SwarmConfigView>>;
  isLoading: boolean;
}) => {
  const { platformId = '' } = useParams<{ platformId: string }>();
  const [, setSelectedResources] = useSelectedResources<SwarmConfigView>('Config');
  const [editing, setEditing] = useState<SwarmConfigView | null>(null);
  const formatDateTime = useProfileDateTimeFormatter();
  const columns = useMemo<ColumnDef<StockFeatures, SwarmConfigView>[]>(
    () => [
      {
        id: 'select',
        header: ({ table }) => (
          <Checkbox
            checked={pageSelectionState(table)}
            disabled={!canSelectPageRows(table)}
            onCheckedChange={(value) => table.toggleAllPageRowsSelected(!!value)}
            aria-label="Select all configs"
          />
        ),
        cell: ({ row }) => (
          <Checkbox
            checked={row.getIsSelected()}
            onCheckedChange={(value) => row.toggleSelected(!!value)}
            aria-label={`Select ${row.original.name}`}
          />
        ),
        enableSorting: false,
        enableHiding: false,
      },
      {
        accessorKey: 'name',
        header: ({ column }) => <SortableCell cellName="Name" column={column} />,
        cell: ({ row }) => (
          <div className="flex min-w-0 items-center gap-2">
            <StateIndicator value={row.original.inUse} />
            <Link className="table-link truncate" to={`/platforms/${platformId}/configs/${row.original.id}`}>
              {row.original.name || row.original.id.slice(0, 12)}
            </Link>
            {row.original.isStale && <Badge variant="secondary">Stale</Badge>}
          </div>
        ),
      },
      {
        accessorKey: 'templatingDriver',
        header: ({ column }) => <SortableCell cellName="Templating" column={column} />,
        cell: ({ row }) => row.original.templatingDriver ?? '-',
      },
      { id: 'services', header: 'Used by', cell: ({ row }) => displayList(row.original.serviceNames) },
      {
        accessorKey: 'createdAt',
        header: ({ column }) => <SortableCell cellName="Created" column={column} />,
        cell: ({ row }) => <Timestamp value={row.original.createdAt} formatDateTime={formatDateTime} />,
      },
      {
        id: 'actions',
        cell: ({ row }) => (
          <RowActionMenu
            resource={row.original}
            actions={actions}
            onAction={({ key }) => key === 'edit' && setEditing(row.original)}
          />
        ),
        enableSorting: false,
        enableHiding: false,
      },
    ],
    [actions, formatDateTime, platformId],
  );
  return (
    <>
      <DataTable
        columns={columns}
        data={items}
        isLoading={isLoading}
        onSelectionChange={setSelectedResources}
        emptyState={{ title: 'No configs found.', description: 'No configs were returned by the Swarm manager.' }}
      />
      {editing && (
        <SwarmResourceEditDialog
          resource={editing}
          kind="config"
          open
          onOpenChange={(open) => !open && setEditing(null)}
        />
      )}
    </>
  );
};
