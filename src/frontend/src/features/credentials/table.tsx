import { actionsColumn, selectionColumn, tagsColumn } from '@/components/custom/resource-columns';
import { DataTable } from '@/components/ui/data-table';
import { AuthorizedCredentialView } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { Link } from 'react-router';
import { DropdownActionComponent } from '@/pages/types';
import { useSetSelectedResources } from '@/lib/atoms';
import { useMemo } from 'react';
import { Timestamp } from '@/components/custom/timestamp';
import type { DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { StateIndicator } from '@/components/custom/state-indicator';
import { methodIcons, methodLabels, usageLabel, usageOptions } from './methods';

const columns = (
  actions: Record<string, DropdownActionComponent<AuthorizedCredentialView>>,
  formatDateTime: DateTimeFormatter,
): ColumnDef<StockFeatures, AuthorizedCredentialView>[] => [
  selectionColumn<AuthorizedCredentialView>((item) => `Select ${item.name}`),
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
    cell: ({ row, getValue }) => {
      const Icon = methodIcons[row.original.method];
      return (
        <span className="inline-flex items-center gap-2">
          <Icon aria-hidden className="size-4 shrink-0" />
          {getValue<string>()}
        </span>
      );
    },
  },
  {
    accessorKey: 'destination',
    header: ({ column }) => <SortableCell cellName="Destination" column={column} />,
    cell: ({ row }) => (
      <span className="font-mono text-xs">
        {[row.original.destination, row.original.project, row.original.environment, row.original.config]
          .filter(Boolean)
          .join(' · ')}
        {row.original.mountPath && ' · ' + row.original.mountPath}
      </span>
    ),
  },
  { accessorKey: 'visibleUses', header: ({ column }) => <SortableCell cellName="Visible uses" column={column} /> },
  {
    accessorKey: 'updatedAt',
    header: ({ column }) => <SortableCell cellName="Updated" column={column} />,
    cell: ({ row }) => <Timestamp value={row.original.updatedAt} formatDateTime={formatDateTime} />,
  },
  tagsColumn<AuthorizedCredentialView>(),
  actionsColumn(actions),
];

export const CredentialsTable = ({
  items,
  actions,
  isLoading,
}: {
  items: AuthorizedCredentialView[];
  isLoading: boolean;
  actions: Record<string, DropdownActionComponent<AuthorizedCredentialView>>;
}) => {
  const setSelectedResources = useSetSelectedResources<AuthorizedCredentialView>('Credential');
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
