import { ByteSize } from '@/features/tags/components';
import { ImageLayer, ImageInspectionView } from '@/api/generated/api.types';
import { DataTable } from '@/components/ui/data-table';
import { truncate } from '@/lib/truncate';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';

const columns: ColumnDef<StockFeatures, ImageLayer & { rowId: string }>[] = [
  {
    accessorKey: 'stage',
    header: () => <span>Stage</span>,
    cell: ({ row }) => <span>{truncate(row.original.createdBy, 120)} </span>,
  },
  {
    accessorKey: 'size',
    header: () => <span>Size</span>,
    cell: ({ row }) => <ByteSize value={row.original.size} />,
  },
];

export const ImageLayerTable = ({ image }: { image: ImageInspectionView | undefined }) => {
  if (!image) return <></>;
  const layersWithId = (image.layers ?? []).map((layer, index) => ({
    ...layer,
    rowId: index.toString(),
  }));
  return (
    <div className="min-w-0">
      <DataTable columns={columns} data={layersWithId} isLoading={false} getRowId={(row) => row.rowId} />
    </div>
  );
};
