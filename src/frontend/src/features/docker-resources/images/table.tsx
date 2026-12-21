import { selectionColumn } from '@/components/custom/resource-columns';
import { ByteSize } from '@/features/tags/components';
import { ImageReferenceDialog, type ImageReferenceAction } from './reference-actions';
import { ImageUpdateStatus, imageUpdateSummary } from './update-status';
import { ImageUsedBy } from './used-by';
import { DataTable } from '@/components/ui/data-table';
import { ImageView, PlatformType, ResourceControlState } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { StockFeatures, ColumnDef, sortFn_basic, type CellContext } from '@tanstack/react-table';
import { truncate } from '@/lib/truncate';
import { useMemo, useState } from 'react';
import { Link, useParams } from 'react-router';
import { CopyToClipboard } from '@/components/custom/copy-to-clipboard';
import { formatId } from '@/lib/utils';
import { RegistryDisplay } from '@/components/custom/registry-display';
import { StateIndicator } from '@/components/custom/state-indicator';
import { useSetSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
import { RowActionMenu } from '@/components/custom/dropdown-with-dialog';
import { Timestamp } from '@/components/custom/timestamp';
import { parseCitadelDate, type DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { usePlatformContext } from '@/lib/context/app-context';
import { createNodeResourceColumn } from '@/components/custom/node-resource-column';
import { useAtomValue } from 'jotai';
import { imageShowRegistryAtom, imageShowCreatedAtom, imageShowIdAtom } from './table-columns';
import { Button } from '@/components/ui/button';
import { Badge } from '@/components/ui/badge';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';

export const ImagesTable = ({
  items,
  isLoading,
  actions,
}: {
  items: ImageView[];
  isLoading: boolean;
  actions: Record<string, DropdownActionComponent<ImageView>>;
}) => {
  const setSelectedResources = useSetSelectedResources<ImageView>('Image');
  const { currentPlatform } = usePlatformContext();
  const formatDateTime = useProfileDateTimeFormatter();
  const [referenceAction, setReferenceAction] = useState<{ image: ImageView; kind: ImageReferenceAction } | null>(null);
  const showRegistry = useAtomValue(imageShowRegistryAtom);
  const showCreated = useAtomValue(imageShowCreatedAtom);
  const showId = useAtomValue(imageShowIdAtom);
  const showNode = currentPlatform?.type === PlatformType.DockerSwarm;
  // Visibility changes must retain cell component identities and their mounted query observers.
  const allColumns = useMemo(
    () => columns(actions ?? {}, formatDateTime, showNode, (image, kind) => setReferenceAction({ image, kind })),
    [actions, formatDateTime, showNode],
  );
  const cols = useMemo(
    () =>
      allColumns.filter(
        (column) =>
          (column.id !== 'registry' || showRegistry) &&
          (column.id !== 'created' || showCreated) &&
          (column.id !== 'dockerImageId' || showId),
      ),
    [allColumns, showRegistry, showCreated, showId],
  );

  return (
    <>
      <DataTable
        memoizeRows
        columns={cols}
        data={items}
        isLoading={isLoading}
        onSelectionChange={setSelectedResources}
      />
      {referenceAction && (
        <ImageReferenceDialog
          image={referenceAction.image}
          kind={referenceAction.kind}
          onClose={() => setReferenceAction(null)}
        />
      )}
    </>
  );
};

const ImageUpdateStatusCell = ({ row }: CellContext<StockFeatures, ImageView, unknown>) => (
  <ImageUpdateStatus updates={row.original.updates} />
);

const columns = (
  actions: Record<string, DropdownActionComponent<ImageView>>,
  formatDateTime: DateTimeFormatter,
  showNode: boolean,
  onReference: (image: ImageView, kind: ImageReferenceAction) => void,
): ColumnDef<StockFeatures, ImageView>[] => [
  selectionColumn<ImageView>('Select image'),
  {
    id: 'name',
    accessorFn: (image) => imageTags(image)[0] ?? (image.name || '<none>'),
    header: ({ column }) => <SortableCell cellName="Image" column={column} />,
    cell: ({ row }) => <ImageNameRow image={row.original} />,
  },
  ...(showNode ? [createNodeResourceColumn<ImageView>()] : []),
  {
    id: 'dockerImageId',
    accessorKey: 'dockerImageId',
    header: ({ column }) => <SortableCell cellName="ID" column={column} />,
    cell: ({ row }) => (
      <CopyToClipboard
        textToCopy={row.original.dockerImageId}
        transform={formatId}
        groupClassName="rowid"
        textClassName="text-sm text-muted-foreground font-mono"
      />
    ),
  },
  {
    id: 'updateStatus',
    accessorFn: (image) => imageUpdateSummary(image.updates).label,
    header: ({ column }) => <SortableCell cellName="Update status" column={column} />,
    cell: ImageUpdateStatusCell,
  },
  {
    id: 'usedBy',
    accessorFn: ({ usedBy }) =>
      usedBy ? usedBy.containers + usedBy.stacks + usedBy.deployments + usedBy.swarmServices : undefined,
    sortFn: sortFn_basic,
    sortUndefined: 'last',
    header: ({ column }) => <SortableCell cellName="Used by" column={column} />,
    cell: ({ row }) => <ImageUsedBy image={row.original} />,
  },
  {
    id: 'registry',
    accessorFn: (image) => image.registry?.name,
    sortUndefined: 'last',
    header: ({ column }) => <SortableCell cellName="Container Registry" column={column} />,
    cell: ({ row }) => <RegistryDisplay registry={row.original.registry ?? undefined} />,
  },
  {
    id: 'created',
    accessorFn: (image) => parseCitadelDate(image.createdAt)?.getTime(),
    sortFn: sortFn_basic,
    sortUndefined: 'last',
    header: ({ column }) => <SortableCell cellName="Created" column={column} />,
    cell: ({ row }) => <Timestamp value={row.original.createdAt} formatDateTime={formatDateTime} />,
  },
  {
    id: 'size',
    accessorFn: (image) => (image.size >= 0 ? image.size : undefined),
    sortFn: sortFn_basic,
    sortUndefined: 'last',
    header: ({ column }) => <SortableCell cellName="Size" column={column} />,
    cell: ({ row }) => <ByteSize value={row.original.size} />,
  },
  {
    id: 'actions',
    cell: ({ row }) => (
      <RowActionMenu
        resource={row.original}
        actions={actions}
        onAction={(action) => {
          if (action.key === 'checkImage') onReference(row.original, 'check');
          if (action.key === 'pullImage') onReference(row.original, 'pull');
        }}
      />
    ),
  },
];

const imageTags = (image: ImageView) => [...new Set(image.tags.filter((tag) => tag && !tag.includes('<')))];

const ImageNameRow = ({ image }: { image: ImageView }) => {
  const { platformId } = useParams<{ platformId: string }>();
  const tags = imageTags(image);
  const reference = tags[0];
  const tagSeparator = reference && !reference.includes('@') ? reference.lastIndexOf(':') : -1;
  const hasTag = !!reference && tagSeparator > reference.lastIndexOf('/');
  const name = reference ? (hasTag ? reference.slice(0, tagSeparator) : reference) : image.name || '<none>';
  const tag = hasTag ? reference.slice(tagSeparator + 1) : undefined;
  const nodeQuery = image.dockerNodeId ? `?dockerNodeId=${encodeURIComponent(image.dockerNodeId)}` : '';
  return (
    <div className="min-w-0 space-y-0.5">
      <div className="flex items-center gap-1 whitespace-nowrap max-md:grid max-md:grid-cols-[auto_minmax(0,1fr)_auto]">
        <StateIndicator
          className="max-md:mr-1"
          value={image.isStale ? 'unknown' : image.isInUse}
          isProcessing={image.controlState === ResourceControlState.Processing}
        />
        <Link
          className="table-link min-w-0 truncate max-w-64 max-md:col-span-2"
          to={`/platforms/${platformId}/images/${formatId(image.dockerImageId)}/${nodeQuery}`}
          title={name}
          aria-label={`Show image details: ${name}`}>
          {name}
        </Link>
        {tag && (
          <Badge
            variant="outline"
            className="border-transparent bg-muted/50 px-1.5 py-0 font-normal text-muted-foreground max-md:col-start-2 max-md:max-w-full"
            title={tag}>
            {truncate(tag, 20)}
          </Badge>
        )}
        {!reference && <span className="text-xs text-muted-foreground max-md:col-start-2">Untagged</span>}
        {tags.length > 1 && (
          <Popover>
            <PopoverTrigger asChild>
              <Button
                variant="ghost"
                size="sm"
                className="h-6 px-1.5 text-xs font-normal text-muted-foreground max-md:col-start-3 max-md:size-9"
                aria-label={`Show all ${tags.length} image tags`}>
                +{tags.length - 1}
              </Button>
            </PopoverTrigger>
            <PopoverContent align="start" collisionPadding={12} className="w-80 max-w-[calc(100vw-2rem)]">
              <p className="mb-2 text-sm font-medium">Image tags</p>
              <ul className="max-h-60 space-y-1 overflow-y-auto text-sm">
                {tags.map((value) => (
                  <li key={value} className="break-all">
                    {value}
                  </li>
                ))}
              </ul>
            </PopoverContent>
          </Popover>
        )}
      </div>
    </div>
  );
};
