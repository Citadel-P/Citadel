import { canSelectPageRows, DataTable, pageSelectionState } from '@/components/ui/data-table';
import { AuthorizedCredentialView } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { Checkbox } from '@/components/ui/checkbox';
import { Link } from 'react-router';
import { ActionData } from '@/pages/types';
import { useSelectedResources } from '@/lib/atoms';
import { useMemo } from 'react';
import { RowActionMenu } from '@/components/custom/dropdown-with-dialog';
import { TagChips } from '@/features/tags/components';
import { Timestamp } from '@/components/custom/timestamp';
import type { DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { StateIndicator } from '@/components/custom/state-indicator';
import { methodLabels, usageLabel, usageOptions } from './methods';

const columns = (
  actions: Record<
    string,
    React.FC<{ resource: AuthorizedCredentialView; onAction?: (actionKey: string, actionData?: ActionData) => void }>
  >,
  formatDateTime: DateTimeFormatter,
): ColumnDef<StockFeatures, AuthorizedCredentialView>[] => [
  {
    id: 'select',
    header: ({ table }) => (
      <Checkbox
        checked={pageSelectionState(table)}
        disabled={!canSelectPageRows(table)}
        onCheckedChange={(value) => table.toggleAllPageRowsSelected(!!value)}
        aria-label="Select all"
      />
    ),
    cell: ({ row }) => {
      return (
        <Checkbox
          checked={row.getIsSelected()}
          onCheckedChange={(value) => row.toggleSelected(!!value)}
          aria-label={`Select ${row.original.name}`}
        />
      );
    },

    enableSorting: false,
    enableHiding: false,
  },
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => (
      <div className="flex items-center">
        <StateIndicator
          value={row.original.configured}
          tooltip={row.original.configured ? 'Configured' : 'Missing material'}
        />
        <Link className="font-medium hover:underline" to={`/credentials/edit/${row.original.id}`}>
          {row.original.name}
        </Link>
      </div>
    ),
    sortFn: (rowA, rowB): number => rowA.original.name.localeCompare(rowB.original.name),
  },
  {
    id: 'usage',
    accessorFn: (item) => usageLabel(item.usage),
    header: ({ column }) => <SortableCell cellName="Resource type" column={column} />,
    cell: ({ row, getValue }) => {
      const Icon = usageOptions.find(({ value }) => value === row.original.usage)?.icon;
      return (
        <span className="inline-flex items-center gap-2">
          {Icon && <Icon aria-hidden className="size-4 text-muted-foreground" />}
          {getValue<string>()}
        </span>
      );
    },
  },
  {
    id: 'method',
    accessorFn: (item) => methodLabels[item.method],
    header: ({ column }) => <SortableCell cellName="Method" column={column} />,
  },
  {
    accessorKey: 'destination',
    header: ({ column }) => <SortableCell cellName="Destination" column={column} />,
    cell: ({ row }) => <span className="font-mono text-xs">{row.original.destination}</span>,
  },
  { accessorKey: 'visibleUses', header: ({ column }) => <SortableCell cellName="Visible uses" column={column} /> },
  {
    accessorKey: 'updatedAt',
    header: ({ column }) => <SortableCell cellName="Updated" column={column} />,
    cell: ({ row }) => <Timestamp value={row.original.updatedAt} formatDateTime={formatDateTime} />,
  },
  {
    accessorKey: 'tags',
    header: ({ column }) => <SortableCell cellName="Tags" column={column} />,
    cell: ({ row }) => <TagChips tags={row.original.tags} />,
    sortFn: (rowA, rowB) =>
      (rowA.original.tags?.map((tag) => tag.name).join(',') ?? '').localeCompare(
        rowB.original.tags?.map((tag) => tag.name).join(',') ?? '',
      ),
  },
  {
    id: 'actions',
    cell: ({ row }) => {
      return <RowActionMenu resource={row.original} actions={actions} />;
    },
  },
];

export const CredentialsTable = ({
  items,
  actions,
  isLoading,
}: {
  items: AuthorizedCredentialView[];
  isLoading: boolean;
  actions: Record<
    string,
    React.FC<{ resource: AuthorizedCredentialView; onAction?: (actionKey: string, actionData?: ActionData) => void }>
  >;
}) => {
  const [_, setSelectedResources] = useSelectedResources<AuthorizedCredentialView>('Credential');
  const formatDateTime = useProfileDateTimeFormatter();
  const cols = useMemo(() => columns(actions ?? {}, formatDateTime), [actions, formatDateTime]);
  return (
    <DataTable
      columns={cols}
      data={items}
      isLoading={isLoading}
      enableRowSelection={() => true}
      onSelectionChange={setSelectedResources}
    />
  );
};
