import { canSelectPageRows, DataTable, pageSelectionState } from '@/components/ui/data-table';
import { AuthorizedCredentialView } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { Checkbox } from '@/components/ui/checkbox';
import { Link } from 'react-router';
import { ActionData } from '@/pages/types';
import { useSelectedResources } from '@/lib/atoms';
import { useMemo, useState } from 'react';
import { RowActionMenu } from '@/components/custom/dropdown-with-dialog';
import { TagChips } from '@/features/tags/components';

const columns = (
  actions: Record<
    string,
    React.FC<{ resource: AuthorizedCredentialView; onAction?: (actionKey: string, actionData?: ActionData) => void }>
  >,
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
          aria-label="Select Credential"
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
      <Link className="hover:underline" to={`/credentials/edit/${row.original.id}`}>
        {row.original.name}
      </Link>
    ),
    sortFn: (rowA: any, rowB: any, _columnId: any): number => rowA.original.name.localeCompare(rowB.original.name),
  },
  {
    accessorKey: 'usage',
    header: ({ column }) => <SortableCell cellName="Usage" column={column} />,
  },
  { accessorKey: 'method', header: ({ column }) => <SortableCell cellName="Method" column={column} /> },
  { accessorKey: 'destination', header: ({ column }) => <SortableCell cellName="Destination" column={column} /> },
  { accessorKey: 'visibleUses', header: ({ column }) => <SortableCell cellName="Visible uses" column={column} /> },
  {
    accessorKey: 'updatedAt',
    header: ({ column }) => <SortableCell cellName="Updated" column={column} />,
    cell: ({ row }) => new Date(row.original.updatedAt).toLocaleString(),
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
  const cols = useMemo(() => columns(actions ?? {}), [actions]);

  const [usage, setUsage] = useState('');
  const [method, setMethod] = useState('');
  const filtered = useMemo(
    () => items.filter((item) => (!usage || usage === item.usage) && (!method || method === item.method)),
    [items, usage, method],
  );
  return (
    <>
      <div className="flex flex-wrap gap-2 mb-3">
        <select
          className="rounded-md border bg-background p-2 text-sm"
          aria-label="Usage"
          value={usage}
          onChange={(event) => setUsage(event.target.value)}>
          <option value="">All usages</option>
          <option>Git</option>
          <option>Registry</option>
        </select>
        <select
          className="rounded-md border bg-background p-2 text-sm"
          aria-label="Method"
          value={method}
          onChange={(event) => setMethod(event.target.value)}>
          <option value="">All methods</option>
          {['Basic', 'Token', 'SshKey', 'DockerHub', 'GitHub', 'Custom'].map((value) => (
            <option key={value}>{value}</option>
          ))}
        </select>
      </div>
      <DataTable
        columns={cols}
        data={filtered}
        isLoading={isLoading}
        enableRowSelection={() => true}
        onSelectionChange={setSelectedResources}
      />
    </>
  );
};
