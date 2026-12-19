import { actionsColumn, selectionColumn } from '@/components/custom/resource-columns';
import { OidcProviderView } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { StateIndicator } from '@/components/custom/state-indicator';
import { DataTable } from '@/components/ui/data-table';
import { useSetSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { useMemo } from 'react';
import { Link } from 'react-router';

export function OidcProvidersTable({
  items,
  actions,
  isLoading,
}: {
  items: OidcProviderView[];
  isLoading: boolean;
  actions: Record<string, DropdownActionComponent<OidcProviderView>>;
}) {
  const setSelectedResources = useSetSelectedResources<OidcProviderView>('OidcProvider');
  const cols = useMemo(() => columns(actions ?? {}), [actions]);

  return <DataTable columns={cols} data={items} isLoading={isLoading} onSelectionChange={setSelectedResources} />;
}

const columns = (
  actions: Record<string, DropdownActionComponent<OidcProviderView>>,
): ColumnDef<StockFeatures, OidcProviderView>[] => [
  selectionColumn<OidcProviderView>('Select OIDC provider'),
  {
    accessorKey: 'displayName',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <ProviderNameRow provider={row.original} />,
    sortFn: (rowA, rowB) => rowA.original.displayName.localeCompare(rowB.original.displayName),
  },
  {
    accessorKey: 'issuer',
    header: ({ column }) => <SortableCell cellName="Issuer" column={column} />,
    cell: ({ row }) => <span className="block max-w-85 truncate text-sm">{row.original.issuer}</span>,
    sortFn: (rowA, rowB) => rowA.original.issuer.localeCompare(rowB.original.issuer),
  },
  {
    accessorKey: 'clientId',
    header: ({ column }) => <SortableCell cellName="Client ID" column={column} />,
    cell: ({ row }) => <span className="block max-w-60 truncate text-sm">{row.original.clientId}</span>,
    sortFn: (rowA, rowB) => rowA.original.clientId.localeCompare(rowB.original.clientId),
  },
  {
    accessorKey: 'scopes',
    header: ({ column }) => <SortableCell cellName="Scopes" column={column} />,
    cell: ({ row }) => <span className="block max-w-64 truncate text-sm">{row.original.scopes}</span>,
    sortFn: (rowA, rowB) => rowA.original.scopes.localeCompare(rowB.original.scopes),
  },
  actionsColumn(actions),
];

const ProviderNameRow = ({ provider }: { provider: OidcProviderView }) => (
  <div className="flex min-w-0 items-center gap-1">
    <div className="mt-1.5">
      <StateIndicator value={provider.enabled} enableLabel={true} />
    </div>
    <div className="min-w-0">
      <Link to={`../oidc-providers/edit/${provider.id}`} className="truncate text-sm font-medium hover:underline">
        {provider.displayName}
      </Link>
      <div className="truncate text-xs text-muted-foreground">{provider.name}</div>
    </div>
  </div>
);
