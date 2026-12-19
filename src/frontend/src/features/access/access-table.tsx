import { useMemo } from 'react';
import { Link } from 'react-router';
import type { StockFeatures, ColumnDef } from '@tanstack/react-table';
import type { TeamView, UserView } from '@/api/generated/api.types';
import { PagedDataTable } from '@/components/custom/common';
import { actionsColumn, selectionColumn } from '@/components/custom/resource-columns';
import SortableCell from '@/components/custom/sortable-cell';
import { StateIndicator } from '@/components/custom/state-indicator';
import { EmptyValue } from '@/features/tags/components';
import { useSetSelectedResources, type useTeamQuery, type useUserQuery } from '@/lib/atoms';
import type { DropdownActionComponent } from '@/pages/types';

type Member = TeamView | UserView;
export type AccessTableProps<T extends Member> = {
  items?: { items: T[]; totalCount: number | string };
  actions: Record<string, DropdownActionComponent<T>>;
  isLoading: boolean;
};

const EMPTY_ROWS: never[] = [];

export function AccessTable<T extends Member>({
  type,
  items,
  actions,
  isLoading,
  pagination: [query, setQuery],
  columns,
}: AccessTableProps<T> & {
  type: 'Team' | 'User';
  pagination: ReturnType<typeof useTeamQuery | typeof useUserQuery>;
  columns: ColumnDef<StockFeatures, T>[];
}) {
  const setSelectedResources = useSetSelectedResources<T>(type);
  const tableColumns = useMemo<ColumnDef<StockFeatures, T>[]>(
    () => [
      selectionColumn<T>(`Select ${type.toLowerCase()}`),
      {
        accessorKey: 'name',
        header: ({ column }) => <SortableCell cellName="Name" column={column} />,
        cell: ({ row: { original } }) => (
          <div className="flex items-center gap-1">
            <StateIndicator enableLabel={original.isEnabled} value={original.isEnabled} />
            <Link
              to={`../access/${type === 'User' ? 'users' : 'teams'}/edit/${original.id}`}
              className="hover:underline">
              {original.name}
            </Link>
          </div>
        ),
        sortFn: (a, b) => a.original.name.localeCompare(b.original.name),
      },
      ...columns,
      {
        id: 'roles',
        accessorFn: (item) => item.roles?.map((entry) => entry.name).join(' + ') ?? '',
        header: ({ column }) => <SortableCell cellName="Roles" column={column} />,
        cell: ({ getValue }) => (
          <span className="text-sm">{getValue<string>() || (type === 'User' && <EmptyValue />)}</span>
        ),
      },
      actionsColumn(actions ?? {}),
    ],
    [type, columns, actions],
  );
  return (
    <PagedDataTable
      columns={tableColumns}
      data={items?.items ?? EMPTY_ROWS}
      isLoading={isLoading}
      query={query}
      setQuery={setQuery}
      totalCount={items?.totalCount}
      onSelectionChange={setSelectedResources}
    />
  );
}
