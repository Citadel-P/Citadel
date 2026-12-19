import { EmptyValue } from '@/features/tags/components';
import type { UserView } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { useUserQuery } from '@/lib/atoms';
import type { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { AccessTable, type AccessTableProps } from '../access-table';

const columns: ColumnDef<StockFeatures, UserView>[] = [
  {
    accessorKey: 'email',
    header: ({ column }) => <SortableCell cellName="Email" column={column} />,
    cell: ({ row }) => <>{row.original.email}</>,
    sortFn: (rowA, rowB) => String(rowA.original.email).localeCompare(String(rowB.original.email)),
  },
  {
    id: 'teams',
    accessorFn: (item) => item.teams?.map((entry) => entry.name).join(', ') ?? '',
    header: ({ column }) => <SortableCell cellName="Teams" column={column} />,
    cell: ({ getValue }) => <span className="text-sm">{getValue<string>() || <EmptyValue />}</span>,
  },
];

export const Users = (props: AccessTableProps<UserView>) => {
  const pagination = useUserQuery();
  return <AccessTable {...props} type="User" pagination={pagination} columns={columns} />;
};
