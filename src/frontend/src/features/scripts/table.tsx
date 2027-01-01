import { actionsColumn, selectionColumn, tagsColumn } from '@/components/custom/resource-columns';
import { ScriptSummaryView, ResourceControlState } from '@/api/generated/api.types';
import { LastRunCell } from '@/components/custom/last-run-cell';
import { Timestamp } from '@/components/custom/timestamp';
import SortableCell from '@/components/custom/sortable-cell';
import { StateIndicator } from '@/components/custom/state-indicator';
import { DataTable } from '@/components/ui/data-table';
import { parseCitadelDate, type DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { useSetSelectedResources } from '@/lib/atoms';
import { DropdownActionComponent } from '@/pages/types';
import { StockFeatures, ColumnDef, sortFn_basic } from '@tanstack/react-table';
import { CalendarClock } from 'lucide-react';
import { useMemo } from 'react';
import { Link } from 'react-router';

export function ScriptsTable({
  items,
  actions,
  isLoading,
}: {
  items: ScriptSummaryView[];
  isLoading: boolean;
  actions: Record<string, DropdownActionComponent<ScriptSummaryView>>;
}) {
  const setSelectedResources = useSetSelectedResources<ScriptSummaryView>('Script');
  const formatDateTime = useProfileDateTimeFormatter();
  const cols = useMemo(() => columns(actions ?? {}, formatDateTime), [actions, formatDateTime]);

  const newestFirst = useMemo(
    () => [...items].sort((a, b) => Date.parse(b.createdAt) - Date.parse(a.createdAt) || b.id.localeCompare(a.id)),
    [items],
  );
  return <DataTable columns={cols} data={newestFirst} isLoading={isLoading} onSelectionChange={setSelectedResources} />;
}

const columns = (
  actions: Record<string, DropdownActionComponent<ScriptSummaryView>>,
  formatDateTime: DateTimeFormatter,
): ColumnDef<StockFeatures, ScriptSummaryView>[] => [
  selectionColumn<ScriptSummaryView>('Select script'),
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    cell: ({ row }) => <ScriptNameRow script={row.original} />,
    sortFn: (rowA, rowB) => rowA.original.name.localeCompare(rowB.original.name),
  },
  {
    id: 'schedule',
    accessorFn: (script) => (script.scheduleEnabled ? script.scheduleCron : 'Off'),
    header: ({ column }) => <SortableCell cellName="Schedule" column={column} />,
    cell: ({ row }) => <ScheduleCell script={row.original} />,
  },
  {
    id: 'latestRun',
    accessorFn: (script) => parseCitadelDate(script.latestRun?.queuedAt)?.getTime(),
    sortFn: sortFn_basic,
    sortUndefined: 'last',
    header: ({ column }) => <SortableCell cellName="Last run" column={column} />,
    cell: ({ row }) => (
      <LastRunCell status={row.original.latestRun?.status}>
        <Timestamp value={row.original.latestRun?.queuedAt} formatDateTime={formatDateTime} />
      </LastRunCell>
    ),
  },
  tagsColumn<ScriptSummaryView>(),
  actionsColumn(actions),
];

const ScriptNameRow = ({ script }: { script: ScriptSummaryView }) => {
  return (
    <div className="flex min-w-0 items-center gap-1">
      <StateIndicator
        value={script.enabled}
        isProcessing={script.controlState === ResourceControlState.Processing}
        enableLabel
      />
      <Link to={`../scripts/edit/${script.id}`} title={script.name} className="truncate text-sm hover:underline">
        {script.name}
      </Link>
    </div>
  );
};

const ScheduleCell = ({ script }: { script: ScriptSummaryView }) => {
  if (!script.scheduleEnabled) return <span className="text-sm text-muted-foreground">Off</span>;

  return (
    <span className="inline-flex max-w-60 items-center gap-2 truncate text-sm">
      <CalendarClock className="size-3.5 shrink-0 text-muted-foreground" />
      <span className="truncate" title={script.scheduleCron ?? undefined}>
        {script.scheduleCron}
      </span>
    </span>
  );
};
