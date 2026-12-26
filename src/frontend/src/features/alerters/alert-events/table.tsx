import { actionsColumn, selectionColumn } from '@/components/custom/resource-columns';
import { useMemo } from 'react';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import SortableCell from '@/components/custom/sortable-cell';
import { PagedDataTable } from '@/components/custom/common';
import { createResourceTargetColumn } from '@/components/custom/resource-target-column';
import { StateBadge } from '@/components/custom/state-badge';
import type { AlertEventView, AlertEventPage } from '@/api/generated/api.types';
import { useAlertEventQuery, useSetSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
import { Timestamp } from '@/components/custom/timestamp';
import type { DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { formatActivityEvent } from '@/lib/utils';
import { useOpenAlertEventSheet } from './alert-task-sheet';

const EMPTY_ROWS: AlertEventView[] = [];

export const AlertEventsTable = ({
  canManage,
  pagedResult,
  actions,
  isLoading,
}: {
  canManage: boolean;
  pagedResult: AlertEventPage;
  isLoading: boolean;
  actions: Record<string, DropdownActionComponent<AlertEventView>>;
}) => {
  const [query, setQuery] = useAlertEventQuery();
  const setSelectedResources = useSetSelectedResources<AlertEventView>('Alert');
  const formatDateTime = useProfileDateTimeFormatter();
  const cols = useMemo(() => columns(actions ?? {}, formatDateTime, canManage), [actions, formatDateTime, canManage]);

  return (
    <PagedDataTable
      mobileColumns={['type', 'severity']}
      columns={cols}
      data={pagedResult?.items ?? EMPTY_ROWS}
      isLoading={isLoading}
      query={query}
      setQuery={setQuery}
      totalCount={pagedResult?.totalCount}
      onSelectionChange={setSelectedResources}
    />
  );
};

const columns = (
  actions: Record<string, DropdownActionComponent<AlertEventView>>,
  formatDateTime: DateTimeFormatter,
  canManage: boolean,
): ColumnDef<StockFeatures, AlertEventView>[] => [
  ...(canManage ? [selectionColumn<AlertEventView>('Select alert event')] : []),
  {
    accessorKey: 'type',
    header: ({ column }) => <SortableCell cellName="Alert type" column={column} />,
    cell: ({ row }) => <AlertTypeCell event={row.original} />,
    sortFn: (rowA, rowB) => rowA.original.type.localeCompare(rowB.original.type),
  },
  createResourceTargetColumn({
    id: 'target',
    header: 'Target',
    getValue: (event: AlertEventView) => ({
      target: {
        resourceType: event.resourceType,
        resourceId: event.resourceId ?? undefined,
        resourceName: event.resourceName,
        resourcePath: event.resourcePath,
      },
    }),
  }),
  {
    accessorKey: 'severity',
    header: ({ column }) => <SortableCell cellName="Severity" column={column} />,
    cell: ({ row }) => <StateBadge value={row.original.severity} kind="alertSeverity" />,
    sortFn: (rowA, rowB) => rowA.original.severity.localeCompare(rowB.original.severity),
  },
  {
    accessorKey: 'status',
    header: ({ column }) => <SortableCell cellName="Status" column={column} />,
    cell: ({ row }) => <StateBadge value={row.original.status} kind="alertEvent" />,
    sortFn: (rowA, rowB) => rowA.original.status.localeCompare(rowB.original.status),
  },
  {
    accessorKey: 'createdAt',
    header: ({ column }) => <SortableCell cellName="Created" column={column} />,
    cell: ({ row }) => <Timestamp value={row.original.createdAt} formatDateTime={formatDateTime} />,
    sortFn: (rowA, rowB) => String(rowA.original.createdAt).localeCompare(String(rowB.original.createdAt)),
  },
  ...(canManage ? [actionsColumn(actions)] : []),
];

function AlertTypeCell({ event }: { event: AlertEventView }) {
  const openAlertSheet = useOpenAlertEventSheet();

  return (
    <button type="button" onClick={() => openAlertSheet(event.id)} className="cursor-pointer table-link">
      <span>{formatActivityEvent(event.type)}</span>
    </button>
  );
}
