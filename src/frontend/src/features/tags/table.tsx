import { TagView } from '@/api/generated/api.types';
import { RowActionMenu } from '@/components/custom/dropdown-with-dialog';
import SortableCell from '@/components/custom/sortable-cell';
import { Checkbox } from '@/components/ui/checkbox';
import { DataTable, canSelectPageRows, pageSelectionState } from '@/components/ui/data-table';
import { Timestamp } from '@/components/custom/timestamp';
import type { DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { useSelectedResources } from '@/lib/atoms';
import { ActionData } from '@/pages/types';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { useEffect, useMemo, useState } from 'react';
import { subscribeTagPageActions, TagPageAction } from './actions';
import { TagFormDialog } from './dialogs';
import { TagDot } from './components';
import { getTagColorLabel, tagTint } from './tag-colors';

export function TagsTable({
  items,
  actions,
  isLoading,
}: {
  items: TagView[];
  isLoading: boolean;
  actions: Record<
    string,
    React.FC<{ resource: TagView; onAction?: (actionKey: string, actionData?: ActionData) => void }>
  >;
}) {
  const [_, setSelectedResources] = useSelectedResources<TagView>('Tag');
  const formatDateTime = useProfileDateTimeFormatter();
  const [editingTag, setEditingTag] = useState<TagView | null>(null);
  const cols = useMemo(() => columns(actions ?? {}, formatDateTime), [actions, formatDateTime]);

  useEffect(() => {
    return subscribeTagPageActions((action: TagPageAction) => {
      if (action.type === 'edit-tag') setEditingTag(action.tag);
    });
  }, []);

  return (
    <>
      <DataTable columns={cols} data={items} isLoading={isLoading} onSelectionChange={setSelectedResources} />
      <TagFormDialog
        mode="edit"
        tag={editingTag ?? undefined}
        open={editingTag !== null}
        onOpenChange={(open) => !open && setEditingTag(null)}
      />
    </>
  );
}

const columns = (
  actions: Record<
    string,
    React.FC<{ resource: TagView; onAction?: (actionKey: string, actionData?: ActionData) => void }>
  >,
  formatDateTime: DateTimeFormatter,
): ColumnDef<StockFeatures, TagView>[] => [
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
        aria-label="Select tag"
      />
    ),
    enableSorting: false,
    enableHiding: false,
  },
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <TagName tag={row.original} />,
    sortFn: (rowA, rowB) => rowA.original.name.localeCompare(rowB.original.name),
  },
  {
    accessorKey: 'color',
    header: ({ column }) => <SortableCell cellName="Color Name" column={column} />,
    cell: ({ row }) => <span className="text-sm">{getTagColorLabel(row.original.color)}</span>,
    sortFn: (rowA, rowB) => getTagColorLabel(rowA.original.color).localeCompare(getTagColorLabel(rowB.original.color)),
  },
  {
    accessorKey: 'usageCount',
    header: ({ column }) => <SortableCell cellName="Resources you can access" column={column} />,
    cell: ({ row }) => <span className="text-sm tabular-nums">{row.original.usageCount}</span>,
    sortFn: (rowA, rowB) => Number(rowA.original.usageCount) - Number(rowB.original.usageCount),
  },
  {
    accessorKey: 'updatedAt',
    header: ({ column }) => <SortableCell cellName="Updated" column={column} />,
    cell: ({ row }) => <Timestamp value={row.original.updatedAt} formatDateTime={formatDateTime} />,
    sortFn: (rowA, rowB) => String(rowA.original.updatedAt).localeCompare(String(rowB.original.updatedAt)),
  },
  {
    id: 'actions',
    cell: ({ row }) => <RowActionMenu resource={row.original} actions={actions} />,
  },
];

function TagName({ tag }: { tag: TagView }) {
  return (
    <div className="flex min-w-0 items-center">
      <div
        className="inline-flex h-6 max-w-64 items-center gap-1.5 rounded-sm border px-2 text-xs font-medium"
        style={tagTint(tag.color)}>
        <TagDot color={tag.color} />
        <span className="truncate">{tag.name}</span>
      </div>
    </div>
  );
}
