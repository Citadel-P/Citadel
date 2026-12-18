import { actionsColumn, selectionColumn, tagsColumn } from '@/components/custom/resource-columns';
import { DataTable } from '@/components/ui/data-table';
import { RegistryStatus, AuthorizedRegistryView } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { sortFns, type ColumnDef, type StockFeatures } from '@tanstack/react-table';
import { Link } from 'react-router';
import { Globe, InfoIcon } from 'lucide-react';
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip';
import { DropdownActionComponent } from '@/pages/types';
import { useSetSelectedResources } from '@/lib/atoms';
import { useMemo } from 'react';
import { DockerIcon, GitHubIcon } from '@/lib/icons';
import { StateIndicator } from '@/components/custom/state-indicator';

// The built-in default registry cannot be changed, so it is never selectable.
const isSelectableRegistry = (registry: AuthorizedRegistryView) => !registry.isDefault;

const providerIcons: Record<string, React.FC<{ className?: string }>> = {
  Custom: Globe,
  DockerHub: DockerIcon,
  GitHub: GitHubIcon,
};

const RenderProvider = ({ registry }: { registry: AuthorizedRegistryView }) => {
  const Icon = providerIcons[registry.type];

  return (
    <div className="flex flex-row gap-1 items-center">
      {Icon && <Icon className="h-4 w-4 text-foreground/50" />}
      {registry.type === 'DockerHub' ? 'Docker Hub' : registry.type}
    </div>
  );
};

const columns = (
  actions: Record<string, DropdownActionComponent<AuthorizedRegistryView>>,
): ColumnDef<StockFeatures, AuthorizedRegistryView>[] => [
  selectionColumn<AuthorizedRegistryView>((item) => (isSelectableRegistry(item) ? 'Select Container Registry' : null)),
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <RegistryNameRow registry={row.original} />,
    sortFn: (rowA: any, rowB: any, _columnId: any): number => rowA.original.name.localeCompare(rowB.original.name),
  },
  {
    id: 'provider',
    accessorKey: 'type',
    header: ({ column }) => <SortableCell cellName="Provider" column={column} />,
    cell: ({ row }) => <RenderProvider registry={row.original} />,
    sortFn: sortFns.text,
  },
  {
    accessorKey: 'registryHost',
    header: ({ column }) => <SortableCell cellName="Host" column={column} />,
    cell: ({ row }) => <div>{row.original.registryHost}</div>,
    sortFn: (rowA: any, rowB: any, _columnId: any): number => {
      return rowA.original.registryHost.localeCompare(rowB.original.registryHost);
    },
  },
  tagsColumn<AuthorizedRegistryView>(),
  actionsColumn(actions, isSelectableRegistry),
];

export const RegistriesTable = ({
  items,
  actions,
  isLoading,
}: {
  items: AuthorizedRegistryView[];
  isLoading: boolean;
  actions: Record<string, DropdownActionComponent<AuthorizedRegistryView>>;
}) => {
  const setSelectedResources = useSetSelectedResources<AuthorizedRegistryView>('Registry');
  const cols = useMemo(() => columns(actions ?? {}), [actions]);

  return (
    <DataTable
      columns={cols}
      data={items}
      isLoading={isLoading}
      enableRowSelection={isSelectableRegistry}
      onSelectionChange={setSelectedResources}
    />
  );
};

const RegistryNameRow = ({ registry }: { registry: AuthorizedRegistryView }) => {
  const isDefault = registry.isDefault;
  const status = isDefault ? RegistryStatus.Active : (registry.status ?? RegistryStatus.Disabled);

  const name = isDefault ? (
    <span>{registry.name}</span>
  ) : (
    <Link to={`../registries/edit/${registry.id}`} className="hover:underline">
      {registry.name}
    </Link>
  );

  return (
    <div className="flex items-center gap-1">
      <StateIndicator value={status} />
      {name}
      {isDefault && (
        <TooltipProvider delayDuration={200}>
          <Tooltip>
            <TooltipTrigger asChild>
              <InfoIcon className="h-3.5 w-3.5 text-foreground/65" />
            </TooltipTrigger>
            <TooltipContent>
              <p>This is the default registry, it can&apos;t be deleted or updated.</p>
            </TooltipContent>
          </Tooltip>
        </TooltipProvider>
      )}
    </div>
  );
};
