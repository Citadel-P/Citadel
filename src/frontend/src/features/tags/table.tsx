import { actionsColumn, selectionColumn } from '@/components/custom/resource-columns';
import { TagView } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { DataTable } from '@/components/ui/data-table';
import { Timestamp } from '@/components/custom/timestamp';
import type { DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { useSetSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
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
  actions: Record<string, DropdownActionComponent<TagView>>;
}) {
  const setSelectedResources = useSetSelectedResources<TagView>('Tag');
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
  actions: Record<string, DropdownActionComponent<TagView>>,
  formatDateTime: DateTimeFormatter,
): ColumnDef<StockFeatures, TagView>[] => [
  selectionColumn<TagView>('Select tag'),
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <TagName tag={row.original} />,
    sortFn: (rowA, rowB) => rowA.original.name.localeCompare(rowB.original.name),
  },
  {
    accessorKey: 'color',
    header: ({ column }) => <SortableCell cellName="Color name" column={column} />,
    cell: ({ row }) => <span className="text-sm">{getTagColorLabel(row.original.color)}</span>,
    sortFn: (rowA, rowB) => getTagColorLabel(rowA.original.color).localeCompare(getTagColorLabel(rowB.original.color)),
  },
  {
    accessorKey: 'usageCount',
    header: ({ column }) => <SortableCell cellName="Resources you can access" column={column} />,
    cell: ({ row }) => <span className="text-sm">{row.original.usageCount}</span>,
    sortFn: (rowA, rowB) => Number(rowA.original.usageCount) - Number(rowB.original.usageCount),
  },
  {
    accessorKey: 'updatedAt',
    header: ({ column }) => <SortableCell cellName="Updated" column={column} />,
    cell: ({ row }) => <Timestamp value={row.original.updatedAt} formatDateTime={formatDateTime} />,
    sortFn: (rowA, rowB) => String(rowA.original.updatedAt).localeCompare(String(rowB.original.updatedAt)),
  },
  actionsColumn(actions),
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
