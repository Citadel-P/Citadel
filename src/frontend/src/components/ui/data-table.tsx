// This component has been patched:
// - Add className='group/rowid' to customize the copyToCliboard functionality
// - Expose getRowId & onSelectionChange
import {
  StockFeatures,
  ColumnDef,
  ExpandedState,
  RowSelectionState,
  Row,
  SortingState,
  flexRender,
  createExpandedRowModel,
  createSortedRowModel,
  stockFeatures,
  sortFns,
  useTable,
} from '@tanstack/react-table';

import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { useImperativeHandle, useLayoutEffect, useRef, useState } from 'react';
import { useTableSelectionReset } from './table-selection';
import { useLocalStorage } from '@/hooks/useLocalStorage';
import { cn } from '@/lib/utils';
import { TableSkeletonRows } from './table-skeleton';
import { EmptyState, PageEmptyStateProvider, usePageEmptyState, type EmptyStateContent } from './empty-state';

const features = {
  ...stockFeatures,
  sortedRowModel: createSortedRowModel(),
  expandedRowModel: createExpandedRowModel(),
  sortFns,
};

/** Empty state for a table; defaults to the page's empty state (see PageEmptyStateProvider). */
export type DataTableEmptyState = EmptyStateContent;

type SelectableTable = {
  getRowModel: () => { flatRows: { getCanSelect: () => boolean }[] };
  getIsAllPageRowsSelected: () => boolean;
  getIsSomePageRowsSelected: () => boolean;
};

/** Whether any row on the page can be selected; disable "Select all" otherwise. */
export const canSelectPageRows = (table: SelectableTable) =>
  table.getRowModel().flatRows.some((row) => row.getCanSelect());

/** "Select all" checkbox state; unchecked when no row on the page can be selected. */
export const pageSelectionState = (table: SelectableTable): boolean | 'indeterminate' =>
  canSelectPageRows(table) &&
  (table.getIsAllPageRowsSelected() || (table.getIsSomePageRowsSelected() && 'indeterminate'));

interface DataTableProps<TData extends Identifiable> {
  columns: ColumnDef<StockFeatures, TData>[];
  data: TData[];
  isLoading: boolean;
  getRowId?: (row: TData) => string;
  getRowClassName?: (row: Row<StockFeatures, TData>) => string | undefined;
  columnClassNames?: Record<string, string>;
  expansionStorageKey?: string;
  getSubRows?: (row: TData) => TData[] | undefined;
  enableRowSelection?: (row: TData) => boolean;
  enableSubRowSelection?: boolean;
  onSelectionChange?: (selectedRows: TData[]) => void;
  emptyState?: DataTableEmptyState;
}
interface Identifiable {
  id?: string | null;
}
export function DataTable<TData extends Identifiable>({
  columns,
  data,
  isLoading,
  getRowId,
  getSubRows,
  getRowClassName,
  columnClassNames,
  expansionStorageKey,
  enableRowSelection,
  enableSubRowSelection,
  onSelectionChange,
  emptyState,
}: DataTableProps<TData>) {
  const pageEmptyState = usePageEmptyState();
  const empty = emptyState ?? pageEmptyState;
  const [sorting, setSorting] = useState<SortingState>([]);
  const [rowSelection, setRowSelection] = useState<RowSelectionState>({});
  const [expanded, setExpanded] = useLocalStorage<ExpandedState>(expansionStorageKey, {}, normalizeExpandedRows);
  const lastSelectionRef = useRef<{ ids?: string; rows?: TData[] }>({});
  const onSelectionChangeRef = useRef(onSelectionChange);

  const table = useTable({
    features,
    data,
    columns,
    getRowId: (row) => (getRowId ? getRowId(row) : row.id!),
    getSubRows,
    enableRowSelection: enableRowSelection ? (row) => enableRowSelection(row.original) : undefined,
    enableSubRowSelection,
    autoResetExpanded: false,
    onRowSelectionChange: setRowSelection,
    onSortingChange: setSorting,
    onExpandedChange: setExpanded,
    state: {
      sorting,
      rowSelection,
      expanded,
    },
  });

  const selectedModelRows = table.getSelectedRowModel().flatRows;
  const reset = useTableSelectionReset();
  useImperativeHandle(
    onSelectionChange && selectedModelRows.length ? reset : null,
    () => () => setRowSelection({}),
    [],
  );
  const visibleColumns = table.getVisibleLeafColumns();
  const selectionIndex = visibleColumns.findIndex((column) => column.id === 'select');
  const afterSelection = selectionIndex >= 0 ? visibleColumns[selectionIndex + 1]?.id : undefined;
  const columnClassName = (id: string) =>
    cn(
      id === 'select' && 'w-px pr-0',
      id === afterSelection && 'pl-5',
      id === 'actions' && 'w-px pr-6 text-right',
      columnClassNames?.[id],
    );

  useLayoutEffect(() => {
    onSelectionChangeRef.current = onSelectionChange;
  }, [onSelectionChange]);

  useLayoutEffect(() => {
    const handleSelectionChange = onSelectionChangeRef.current;
    if (handleSelectionChange) {
      const selectedRowIds = selectedModelRows.map((r) => r.id).join('\u001f');
      const selectedRows = selectedModelRows.map((r) => r.original);
      const lastSelection = lastSelectionRef.current;
      const rowsUnchanged =
        lastSelection.rows?.length === selectedRows.length &&
        lastSelection.rows.every((row, index) => row === selectedRows[index]);
      if (selectedRowIds === lastSelection.ids && rowsUnchanged) return;

      lastSelectionRef.current = { ids: selectedRowIds, rows: selectedRows };
      handleSelectionChange(selectedRows);
    }
  }, [selectedModelRows]);

  return (
    <PageEmptyStateProvider value={undefined}>
      <div data-slot="data-table" data-table-actions={reset && onSelectionChange ? true : undefined}>
        {isLoading && !data.length && (
          <span role="status" className="sr-only">
            Loading rows…
          </span>
        )}
        <Table aria-busy={isLoading && !data.length}>
          <TableHeader>
            {table.getHeaderGroups().map((headerGroup) => (
              <TableRow key={headerGroup.id}>
                {headerGroup.headers.map((header) => {
                  return (
                    <TableHead key={header.id} className={columnClassName(header.column.id)}>
                      {header.isPlaceholder ? null : flexRender(header.column.columnDef.header, header.getContext())}
                    </TableHead>
                  );
                })}
              </TableRow>
            ))}
          </TableHeader>
          <TableBody>
            {table.getRowModel().rows?.length ? (
              table.getRowModel().rows.map((row) => (
                <TableRow
                  key={row.id}
                  data-state={row.getIsSelected() && 'selected'}
                  className={cn('group/rowid', getRowClassName?.(row))}>
                  {row.getVisibleCells().map((cell) => (
                    <TableCell key={cell.id} className={columnClassName(cell.column.id)}>
                      {flexRender(cell.column.columnDef.cell, cell.getContext())}
                    </TableCell>
                  ))}
                </TableRow>
              ))
            ) : isLoading ? (
              <TableSkeletonRows columns={table.getVisibleLeafColumns().length} />
            ) : (
              <TableRow className="group">
                <TableCell colSpan={columns.length} className="h-24 border-0 px-3 text-sm whitespace-normal">
                  <EmptyState {...(empty ?? { title: 'No results.' })} />
                </TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
      </div>
    </PageEmptyStateProvider>
  );
}

function normalizeExpandedRows(value: unknown): ExpandedState {
  if (value === true) return true;
  if (value && typeof value === 'object' && !Array.isArray(value)) {
    return Object.fromEntries(Object.entries(value).filter(([, expanded]) => expanded === true));
  }
  return {};
}
