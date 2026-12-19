// This component has been patched:
// - Add className='group/rowid' to customize the copyToCliboard functionality
// - Expose getRowId & onSelectionChange
import {
  StockFeatures,
  ColumnDef,
  Cell,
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

import {
  Table,
  TableBody,
  TableCell,
  TableDetailLabelContext,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table';
import { ChevronDown } from 'lucide-react';
import { Button } from './button';
import { useIsMobile } from '@/hooks/use-mobile';
import { Fragment, memo, useImperativeHandle, useLayoutEffect, useRef, useState } from 'react';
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
  /** Cells depend only on immutable row data, columns and this row's selection/expansion. */
  memoizeRows?: boolean;
  columns: ColumnDef<StockFeatures, TData>[];
  data: TData[];
  isLoading: boolean;
  getRowId?: (row: TData) => string;
  getRowClassName?: (row: Row<StockFeatures, TData>) => string | undefined;
  /** Primary fields to keep alongside selection and actions on narrow screens. */
  mobileColumns?: string[];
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
  memoizeRows,
  data,
  isLoading,
  getRowId,
  getSubRows,
  getRowClassName,
  mobileColumns,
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
  const mobile = useIsMobile();
  const [detailId, setDetailId] = useState<string>();
  const headerGroups = table.getHeaderGroups();
  // Resource lists already put their identifying column immediately after selection.
  const primary = mobileColumns ?? (afterSelection ? [afterSelection, 'status'] : undefined);
  const compact = mobile && primary !== undefined && headerGroups.length === 1;
  const secondary = compact
    ? headerGroups[0].headers.filter(
        ({ column }) => column.id !== 'actions' && column.id !== 'select' && !primary.includes(column.id),
      )
    : [];
  const detailIds = new Set(secondary.map(({ column }) => column.id));
  const columnClassName = (id: string) =>
    cn(
      id === 'select' && 'w-px pr-0',
      id === afterSelection && 'pl-5',
      id === 'actions' && 'w-px pr-6 text-right',
      columnClassNames?.[id],
      compact && 'px-1 whitespace-normal wrap-anywhere',
      compact && id === 'select' && 'w-9 pl-3',
      compact && id === 'actions' && 'w-10 px-0',
      compact && id === 'status' && (afterSelection ? 'w-24 px-0' : 'w-25'),
      compact && id !== 'select' && id !== 'actions' && 'mobile-table-value',
    );

  const classes = new Map(visibleColumns.map(({ id }) => [id, columnClassName(id)]));
  const hasDetails = secondary.length > 0;
  const span = visibleColumns.length - secondary.length + Number(hasDetails);
  const BodyCell = memoizeRows ? MemoizedCell : DataCell;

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
      <div
        data-slot="data-table"
        className={cn('min-w-0', !data.length && '@container')}
        data-table-actions={reset && onSelectionChange ? true : undefined}>
        {isLoading && !data.length && (
          <span role="status" className="sr-only">
            Loading rows…
          </span>
        )}
        <Table className={compact ? 'table-fixed' : undefined} aria-busy={isLoading && !data.length}>
          <TableHeader>
            {headerGroups.map((headerGroup) => (
              <TableRow key={headerGroup.id}>
                {headerGroup.headers.map((header) => {
                  if (detailIds.has(header.column.id)) return null;
                  const sort = header.column.getIsSorted();
                  return (
                    <TableHead
                      key={header.id}
                      className={columnClassName(header.column.id)}
                      aria-sort={sort === 'asc' ? 'ascending' : sort === 'desc' ? 'descending' : undefined}>
                      {header.isPlaceholder ? null : flexRender(header.column.columnDef.header, header.getContext())}
                    </TableHead>
                  );
                })}
                {hasDetails && (
                  <TableHead className="w-10 px-0">
                    <span className="sr-only">Details</span>
                  </TableHead>
                )}
              </TableRow>
            ))}
          </TableHeader>
          <TableBody>
            {table.getRowModel().rows?.length ? (
              table.getRowModel().rows.map((row) => {
                const showingDetails = hasDetails && detailId === row.id;
                const selected = row.getIsSelected();
                const expanded = memoizeRows && row.getIsExpanded();
                const cells = row.getVisibleCells();
                return (
                  <Fragment key={row.id}>
                    <TableRow data-state={selected && 'selected'} className={cn('group/rowid', getRowClassName?.(row))}>
                      {cells.map((cell) =>
                        !detailIds.has(cell.column.id) ? (
                          <BodyCell
                            key={cell.id}
                            cell={cell}
                            className={classes.get(cell.column.id)}
                            selected={cell.column.id === 'select' && selected}
                            selectable={cell.column.id === 'select' && memoizeRows && row.getCanSelect()}
                            expanded={expanded}
                          />
                        ) : null,
                      )}
                      {hasDetails && (
                        <TableCell className="px-0">
                          <Button
                            type="button"
                            size="icon-sm"
                            variant="ghost"
                            aria-expanded={showingDetails}
                            aria-label={showingDetails ? 'Hide row details' : 'Show row details'}
                            onClick={() => setDetailId(showingDetails ? undefined : row.id)}>
                            <ChevronDown className={showingDetails ? 'rotate-180' : undefined} />
                          </Button>
                        </TableCell>
                      )}
                    </TableRow>
                    {showingDetails && (
                      <TableRow className="group/rowid bg-muted/15">
                        <TableCell colSpan={span} className="py-1 whitespace-normal">
                          <dl className="divide-y">
                            {secondary.map((header) => {
                              const cell = cells[header.index];
                              return (
                                <div
                                  key={header.id}
                                  className="grid min-h-10 grid-cols-[fit-content(32%)_minmax(0,1fr)] items-center gap-3 py-1.5">
                                  <dt className="text-xs font-medium wrap-anywhere text-muted-foreground">
                                    <TableDetailLabelContext value>
                                      {flexRender(header.column.columnDef.header, header.getContext())}
                                    </TableDetailLabelContext>
                                  </dt>
                                  <dd className="mobile-table-value min-w-0 max-w-full justify-self-end text-right wrap-anywhere">
                                    {flexRender(cell.column.columnDef.cell, cell.getContext())}
                                  </dd>
                                </div>
                              );
                            })}
                          </dl>
                        </TableCell>
                      </TableRow>
                    )}
                  </Fragment>
                );
              })
            ) : isLoading ? (
              <TableSkeletonRows columns={span} />
            ) : (
              <TableRow className="group">
                <TableCell colSpan={span} className="h-24 border-0 px-3 text-sm whitespace-normal">
                  <EmptyState
                    className="sticky left-3 max-w-[calc(100cqw-1.5rem)]"
                    {...(empty ?? { title: 'No results.' })}
                  />
                </TableCell>
              </TableRow>
            )}
          </TableBody>
        </Table>
      </div>
    </PageEmptyStateProvider>
  );
}

function DataCell<T extends Identifiable>({
  cell,
  className,
}: {
  cell: Cell<StockFeatures, T, unknown>;
  className?: string;
  selected: boolean;
  expanded?: boolean;
  selectable?: boolean;
}) {
  return <TableCell className={className}>{flexRender(cell.column.columnDef.cell, cell.getContext())}</TableCell>;
}

// TanStack recreates cell wrappers. Compare immutable inputs and the row state captured before render.
const MemoizedCell = memo(
  DataCell,
  (a, b) =>
    a.cell.row.original === b.cell.row.original &&
    a.cell.column.columnDef === b.cell.column.columnDef &&
    a.className === b.className &&
    a.selected === b.selected &&
    a.expanded === b.expanded &&
    a.selectable === b.selectable,
) as typeof DataCell;

function normalizeExpandedRows(value: unknown): ExpandedState {
  if (value === true) return true;
  if (value && typeof value === 'object' && !Array.isArray(value)) {
    return Object.fromEntries(Object.entries(value).filter(([, expanded]) => expanded === true));
  }
  return {};
}
