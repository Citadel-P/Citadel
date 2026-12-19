import type { TeamView } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { useTeamQuery } from '@/lib/atoms';
import type { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { AccessTable, type AccessTableProps } from '../access-table';

const columns: ColumnDef<StockFeatures, TeamView>[] = [
  {
    id: 'members',
    accessorKey: 'totalMembers',
    header: ({ column }) => <SortableCell cellName="Members" column={column} />,
    cell: ({ row }) => <span className="text-sm">{row.original.totalMembers}</span>,
  },
];

export const Teams = (props: AccessTableProps<TeamView>) => {
  const pagination = useTeamQuery();
  return <AccessTable {...props} type="Team" pagination={pagination} columns={columns} />;
};
