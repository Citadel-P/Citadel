import type { ColumnDef, StockFeatures } from '@tanstack/react-table';
import type { DateTimeFormatter } from '@/lib/date-time';
import { RunDetailsButton, type RunStatus } from './run-status-badge';
import SortableCell from './sortable-cell';
import { Timestamp } from './timestamp';

export function runTriggerColumn<T extends { trigger: string }>(): ColumnDef<StockFeatures, T> {
  return {
    accessorKey: 'trigger',
    header: ({ column }) => <SortableCell cellName="Trigger" column={column} />,
    cell: ({ row }) => <span className="text-sm">{row.original.trigger}</span>,
    sortFn: (rowA, rowB) => rowA.original.trigger.localeCompare(rowB.original.trigger),
  };
}

export function runStatusColumn<T extends { status: RunStatus }>(
  onSelect: (run: T) => void,
): ColumnDef<StockFeatures, T> {
  return {
    accessorKey: 'status',
    header: ({ column }) => <SortableCell cellName="Status" column={column} />,
    cell: ({ row }) => <RunDetailsButton status={row.original.status} onClick={() => onSelect(row.original)} />,
    sortFn: (rowA, rowB) => rowA.original.status.localeCompare(rowB.original.status),
  };
}

export function runQueuedColumn<T extends { queuedAt: string }>(
  formatDateTime: DateTimeFormatter,
): ColumnDef<StockFeatures, T> {
  return {
    accessorKey: 'queuedAt',
    header: ({ column }) => <SortableCell cellName="Queued" column={column} />,
    cell: ({ row }) => <Timestamp value={row.original.queuedAt} formatDateTime={formatDateTime} />,
    sortFn: (rowA, rowB) => String(rowA.original.queuedAt).localeCompare(String(rowB.original.queuedAt)),
  };
}
