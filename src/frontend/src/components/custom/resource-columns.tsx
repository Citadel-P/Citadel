import { sortFns, type ColumnDef, type StockFeatures } from '@tanstack/react-table';
import type { PlatformStatus, ResourcesTagsTagSummary } from '@/api/generated/api.types';
import { Checkbox } from '@/components/ui/checkbox';
import { canSelectPageRows, pageSelectionState } from '@/components/ui/data-table';
import { EmptyValue, TagChips } from '@/features/tags/components';
import type { DropdownActionComponent } from '@/pages/types';
import { PlatformStatusCell } from './common';
import { RowActionMenu } from './dropdown-with-dialog';
import SortableCell from './sortable-cell';

export function selectionColumn<T extends object>(
  label: string | ((item: T) => string | null),
  selectAllLabel = 'Select all',
): ColumnDef<StockFeatures, T> {
  return {
    id: 'select',
    header: ({ table }) => (
      <Checkbox
        checked={pageSelectionState(table)}
        disabled={!canSelectPageRows(table)}
        onCheckedChange={(checked) => table.toggleAllPageRowsSelected(checked === true)}
        aria-label={selectAllLabel}
      />
    ),
    cell: ({ row }) => {
      const rowLabel = typeof label === 'function' ? label(row.original) : label;
      if (rowLabel === null) return null;
      return (
        <Checkbox
          checked={row.getIsSelected()}
          disabled={!row.getCanSelect()}
          onCheckedChange={(checked) => row.toggleSelected(checked === true)}
          aria-label={rowLabel}
        />
      );
    },
    enableSorting: false,
    enableHiding: false,
  };
}

export function actionsColumn<T extends { id: string }>(
  actions: Record<string, DropdownActionComponent<T>>,
  visible?: (item: T) => boolean,
): ColumnDef<StockFeatures, T> {
  return {
    id: 'actions',
    cell: ({ row }) =>
      visible && !visible(row.original) ? null : <RowActionMenu resource={row.original} actions={actions} />,
  };
}

export function tagsColumn<T extends { tags?: ResourcesTagsTagSummary[] | null }>(): ColumnDef<StockFeatures, T> {
  return {
    id: 'tags',
    accessorFn: (item) => item.tags?.map((tag) => tag.name).join(',') ?? '',
    header: ({ column }) => <SortableCell cellName="Tags" column={column} />,
    cell: ({ row }) => <TagChips tags={row.original.tags} />,
    sortFn: (a, b, id) => a.getValue<string>(id).localeCompare(b.getValue<string>(id)),
  };
}

export function platformColumn<
  T extends {
    platformId: string | null;
    platformName?: string | null;
    platformStatus: PlatformStatus;
  },
>(): ColumnDef<StockFeatures, T> {
  return {
    id: 'platform',
    accessorFn: (item) => item.platformName ?? '',
    header: ({ column }) => <SortableCell cellName="Platform" column={column} />,
    cell: ({ row: { original } }) =>
      original.platformId ? (
        <PlatformStatusCell
          status={original.platformStatus}
          id={original.platformId}
          name={original.platformName ?? ''}
        />
      ) : (
        <EmptyValue />
      ),
    sortFn: sortFns.text,
  };
}
