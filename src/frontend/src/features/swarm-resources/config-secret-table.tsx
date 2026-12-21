import { selectionColumn } from '@/components/custom/resource-columns';
import { EmptyValue } from '@/features/tags/components';
import type { SwarmConfigView, SwarmSecretView } from '@/api/generated/api.types';
import { DockerLabelsSection, Section } from '@/components/custom/common';
import { Boxes, Info } from 'lucide-react';
import { ReferencingServices } from './resource-references';
import SortableCell from '@/components/custom/sortable-cell';
import { Timestamp } from '@/components/custom/timestamp';
import { Badge } from '@/components/ui/badge';
import { DataTable } from '@/components/ui/data-table';
import { StateIndicator } from '@/components/custom/state-indicator';
import { RowActionMenu } from '@/components/custom/dropdown-with-dialog';
import { useSetSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { parseCitadelDate } from '@/lib/date-time';
import { StockFeatures, ColumnDef, sortFn_basic } from '@tanstack/react-table';
import { useMemo, useState } from 'react';
import { Link, useParams } from 'react-router';
import { displayList } from './shared';
import { SwarmResourceEditDialog } from './resource-edit-dialog';

type Resource = SwarmConfigView | SwarmSecretView;
type Kind = 'config' | 'secret';

export type ConfigSecretTableProps<T extends Resource> = {
  items: T[];
  actions: Record<string, DropdownActionComponent<T>>;
  isLoading: boolean;
};

function driverColumn<T extends Resource>(kind: Kind, sortable: boolean): ColumnDef<StockFeatures, T> {
  const title = kind === 'secret' ? 'Driver' : sortable ? 'Templating' : 'Templating driver';
  return {
    id: kind === 'config' ? 'templatingDriver' : 'driver',
    accessorFn: (item) =>
      'templatingDriver' in item ? (item.templatingDriver ?? undefined) : (item.driver ?? 'Swarm'),
    sortUndefined: 'last',
    header: sortable ? ({ column }) => <SortableCell cellName={title} column={column} /> : title,
    cell: ({ getValue }) => getValue<string | undefined>() ?? <EmptyValue />,
  };
}

export function ConfigSecretTable<T extends Resource>({
  kind,
  items,
  actions,
  isLoading,
}: ConfigSecretTableProps<T> & { kind: Kind }) {
  const { platformId = '' } = useParams<{ platformId: string }>();
  const setSelectedResources = useSetSelectedResources<T>(kind === 'config' ? 'Config' : 'Secret');
  const [editing, setEditing] = useState<T | null>(null);
  const formatDateTime = useProfileDateTimeFormatter();
  const columns = useMemo<ColumnDef<StockFeatures, T>[]>(
    () => [
      selectionColumn<T>((item) => `Select ${item.name}`, `Select all ${kind}s`),
      {
        id: 'name',
        accessorFn: (resource) => resource.name || resource.id.slice(0, 12),
        header: ({ column }) => <SortableCell cellName="Name" column={column} />,
        cell: ({ row }) => (
          <div className="flex min-w-0 items-center gap-2">
            <StateIndicator value={row.original.inUse} />
            <Link className="table-link truncate" to={`/platforms/${platformId}/${kind}s/${row.original.id}`}>
              {row.original.name || row.original.id.slice(0, 12)}
            </Link>
            {row.original.isStale && <Badge variant="secondary">Stale</Badge>}
          </div>
        ),
      },
      driverColumn<T>(kind, true),
      {
        id: 'services',
        accessorFn: (resource) => resource.serviceNames.length,
        sortFn: (a, b, id) =>
          a.getValue<number>(id) - b.getValue<number>(id) ||
          displayList(a.original.serviceNames).localeCompare(displayList(b.original.serviceNames)),
        header: ({ column }) => <SortableCell cellName="Used by" column={column} />,
        cell: ({ row }) => displayList(row.original.serviceNames),
      },
      {
        id: 'createdAt',
        accessorFn: (resource) => parseCitadelDate(resource.createdAt)?.getTime(),
        sortUndefined: 'last',
        sortFn: sortFn_basic,
        header: ({ column }) => <SortableCell cellName="Created" column={column} />,
        cell: ({ row }) => <Timestamp value={row.original.createdAt} formatDateTime={formatDateTime} />,
      },
      {
        id: 'actions',
        cell: ({ row }) => (
          <RowActionMenu
            resource={row.original}
            actions={actions}
            onAction={({ key }) => key === 'edit' && setEditing(row.original)}
          />
        ),
        enableSorting: false,
        enableHiding: false,
      },
    ],
    [actions, formatDateTime, platformId, kind],
  );
  return (
    <>
      <DataTable columns={columns} data={items} isLoading={isLoading} onSelectionChange={setSelectedResources} />
      {editing && (
        <SwarmResourceEditDialog
          resource={editing}
          kind={kind}
          open
          onOpenChange={(open) => !open && setEditing(null)}
        />
      )}
    </>
  );
}

export function ConfigSecretInspect({ resource }: { resource: Resource & { platformId: string } }) {
  const kind = 'templatingDriver' in resource ? 'config' : 'secret';
  const formatDateTime = useProfileDateTimeFormatter();
  const columns = useMemo<ColumnDef<StockFeatures, Resource>[]>(
    () => [
      driverColumn<Resource>(kind, false),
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
    [formatDateTime, kind],
  );

  return (
    <div className="flex flex-col gap-8">
      <Section title="Details" Icon={Info}>
        <div>
          <DataTable columns={columns} data={[resource]} isLoading={false} />
        </div>
      </Section>
      {resource.serviceNames.length > 0 && (
        <Section title={`Services using this ${kind}`} Icon={Boxes}>
          <ReferencingServices resource={resource} />
        </Section>
      )}
      <DockerLabelsSection labels={resource.labels} />
    </div>
  );
}
