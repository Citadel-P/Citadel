import { EmptyValue } from '@/features/tags/components';
import { SwarmConfigView } from '@/api/generated/api.types';
import { Timestamp } from '@/components/custom/timestamp';
import { DataTable } from '@/components/ui/data-table';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { useMemo } from 'react';

export const ConfigInfoTable = ({ config }: { config: SwarmConfigView }) => {
  const formatDateTime = useProfileDateTimeFormatter();
  const columns = useMemo<ColumnDef<StockFeatures, SwarmConfigView>[]>(
    () => [
      {
        accessorKey: 'templatingDriver',
        header: 'Templating driver',
        cell: ({ row }) => row.original.templatingDriver ?? <EmptyValue />,
      },
      { accessorKey: 'versionIndex', header: 'Version' },
      {
        accessorKey: 'createdAt',
        header: 'Created',
        cell: ({ row }) => <Timestamp value={row.original.createdAt} formatDateTime={formatDateTime} />,
      },
      {
        accessorKey: 'updatedAt',
        header: 'Updated',
        cell: ({ row }) => <Timestamp value={row.original.updatedAt} formatDateTime={formatDateTime} />,
      },
    ],
    [formatDateTime],
  );

  return (
    <div>
      <DataTable columns={columns} data={[config]} isLoading={false} />
    </div>
  );
};
