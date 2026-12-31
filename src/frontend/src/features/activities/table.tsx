import type { ActivityView, PagedActivityView } from '@/api/generated/api.types';
import SortableCell from '@/components/custom/sortable-cell';
import { StockFeatures, ColumnDef, sortFn_basic } from '@tanstack/react-table';
import { useMemo } from 'react';
import { useActivityQuery, useTaskSheet } from '@/lib/atoms';
import { ActorCell, PagedDataTable } from '@/components/custom/common';
import { createResourceTargetColumn } from '@/components/custom/resource-target-column';
import { StateBadge } from '@/components/custom/state-badge';
import { Timestamp } from '@/components/custom/timestamp';
import { parseCitadelDate, type DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { formatActivityTitle } from '@/lib/utils';

const EMPTY_ROWS: ActivityView[] = [];

type ActivitiesTableProps = {
  pagedResult: PagedActivityView | undefined;
  isLoading: boolean;
  displayTarget?: boolean;
  displayPagging?: boolean;
};

export const ActivitiesTable = (props: ActivitiesTableProps) => {
  const [query, setQuery] = useActivityQuery();
  return <ScopedActivitiesTable {...props} query={query} setQuery={setQuery} />;
};

export const ScopedActivitiesTable = ({
  pagedResult,
  isLoading,
  displayTarget = false,
  displayPagging = false,
  query,
  setQuery,
}: ActivitiesTableProps & {
  query: ReturnType<typeof useActivityQuery>[0];
  setQuery: ReturnType<typeof useActivityQuery>[1];
}) => {
  const formatDateTime = useProfileDateTimeFormatter();

  const cols = useMemo(() => columns(displayTarget, formatDateTime), [displayTarget, formatDateTime]);

  return (
    <PagedDataTable
      mobileColumns={['eventType', 'status']}
      columns={cols}
      data={pagedResult?.items ?? EMPTY_ROWS}
      isLoading={isLoading}
      query={query}
      setQuery={setQuery}
      totalCount={pagedResult?.totalCount}
      showPagination={displayPagging}
    />
  );
};

const columns = (
  displayTarget: boolean,
  formatDateTime: DateTimeFormatter,
): ColumnDef<StockFeatures, ActivityView>[] => {
  const cols: ColumnDef<StockFeatures, ActivityView>[] = [
    {
      id: 'eventType',
      accessorFn: formatActivityTitle,
      header: ({ column }) => <SortableCell cellName="Event type" column={column} />,
      cell: ({ row }) => <EventTypeCell activity={row.original} />,
    },
  ];

  if (displayTarget) {
    cols.push(
      createResourceTargetColumn({
        id: 'target',
        header: 'Target',
        getValue: (activity: ActivityView) => ({
          target: {
            resourceType: activity.resourceType,
            resourceId: activity.resourceId ?? undefined,
            resourceName: activity.resourceName,
          },
        }),
      }),
    );
  }

  cols.push(
    {
      accessorKey: 'status',
      header: ({ column }) => <SortableCell cellName="Status" column={column} />,
      cell: ({ row }) => <StateBadge value={row.original.status} kind="activity" />,
    },
    {
      id: 'createdAt',
      accessorFn: (activity) => parseCitadelDate(activity.createdAt)?.getTime(),
      sortFn: sortFn_basic,
      sortUndefined: 'last',
      header: ({ column }) => <SortableCell cellName="Created" column={column} />,
      cell: ({ row }) => {
        return <Timestamp value={row.original.createdAt} formatDateTime={formatDateTime} />;
      },
    },
    {
      id: 'user',
      accessorFn: (activity) => activity.actorName ?? undefined,
      sortUndefined: 'last',
      header: ({ column }) => <SortableCell cellName="User" column={column} />,
      cell: ({ row }) => <ActorCell type={row.original.actorType} name={row.original.actorName ?? ''} />,
    },
  );

  return cols;
};

function EventTypeCell({ activity }: { activity: ActivityView }) {
  const { open } = useTaskSheet('Activity');

  return (
    <button
      type="button"
      onClick={() => open({ kind: 'activity', payload: activity })}
      className="table-link block min-w-0 max-w-96 cursor-pointer overflow-hidden text-left">
      <span className="block truncate">{formatActivityTitle(activity)}</span>
    </button>
  );
}
