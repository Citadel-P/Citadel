import { EmptyValue } from '@/features/tags/components';
import { PagedResultUserView, UserView } from '@/api/generated/api.types';
import { PagedDataTable } from '@/components/custom/common';
import SortableCell from '@/components/custom/sortable-cell';
import { useSelectedResources, useUserQuery } from '@/lib/atoms';
import { ActionData, DropdownActionComponent } from '@/pages/types';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { useMemo } from 'react';
import { Checkbox } from '@/components/ui/checkbox';
import { RowActionMenu } from '@/components/custom/dropdown-with-dialog';
import { StateIndicator } from '@/components/custom/state-indicator';
import { Link } from 'react-router';
import { canSelectPageRows, pageSelectionState } from '@/components/ui/data-table';

export const Users = ({
  items,
  actions,
  isLoading,
}: {
  items: PagedResultUserView;
  actions: Record<string, DropdownActionComponent>;
  isLoading: boolean;
}) => <UsersTable pagedResult={items} isLoading={isLoading} actions={actions} />;

const EMPTY_ROWS: UserView[] = [];

export const UsersTable = ({
  pagedResult,
  actions,
  isLoading,
}: {
  pagedResult: PagedResultUserView | undefined;
  isLoading: boolean;
  actions: Record<
    string,
    React.FC<{ resource: UserView; onAction?: (actionKey: string, actionData?: ActionData) => void }>
  >;
}) => {
  const [query, setQuery] = useUserQuery();
  const [_, setSelectedResources] = useSelectedResources<UserView>('User');
  const cols = useMemo(() => columns(actions ?? {}), [actions]);

  return (
    <PagedDataTable
      columns={cols}
      data={pagedResult?.items ?? EMPTY_ROWS}
      isLoading={isLoading}
      query={query}
      setQuery={setQuery}
      totalCount={pagedResult?.totalCount}
      onSelectionChange={setSelectedResources}
    />
  );
};

const columns = (
  actions: Record<
    string,
    React.FC<{ resource: UserView; onAction?: (actionKey: string, actionData?: ActionData) => void }>
  >,
): ColumnDef<StockFeatures, UserView>[] => [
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
    cell: ({ row }) => (
      <Checkbox
        checked={row.getIsSelected()}
        onCheckedChange={(value) => row.toggleSelected(!!value)}
        aria-label="Select user"
      />
    ),
    enableSorting: false,
    enableHiding: false,
  },
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <UserNameRow user={row.original} />,
    sortFn: (rowA, rowB) => String(rowA.original.name).localeCompare(String(rowB.original.name)),
  },
  {
    accessorKey: 'email',
    header: ({ column }) => <SortableCell cellName="Email" column={column} />,
    cell: ({ row }) => <>{row.original.email}</>,
    sortFn: (rowA, rowB) => String(rowA.original.email).localeCompare(String(rowB.original.email)),
  },
  {
    accessorKey: 'teams',
    header: ({ column }) => <SortableCell cellName="Teams" column={column} />,
    cell: ({ row }) => (
      <span className="text-sm">{row.original.teams?.map((s) => s.name).join(', ') || <EmptyValue />}</span>
    ),
  },
  {
    accessorKey: 'roles',
    header: ({ column }) => <SortableCell cellName="Roles" column={column} />,
    cell: ({ row }) => (
      <span className="text-sm">{row.original.roles?.map((s) => s.name).join(' + ') || <EmptyValue />}</span>
    ),
  },
  {
    id: 'actions',
    cell: ({ row }) => <RowActionMenu resource={row.original} actions={actions} />,
  },
];

const UserNameRow = ({ user }: { user: UserView }) => {
  return (
    <div className="flex items-center gap-1">
      <StateIndicator enableLabel={user.isEnabled} value={user.isEnabled} />
      <Link to={`../access/users/edit/${user.id}`} className="hover:underline">
        {user.name}
      </Link>
    </div>
  );
};
