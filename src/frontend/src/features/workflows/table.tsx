import { WorkflowRunAnchor } from '@/components/custom/sheet-link-actions';
import { useMemo } from 'react';
import { Link } from 'react-router';
import { CalendarClock, TriangleAlert, Zap } from 'lucide-react';
import { type ColumnDef, type StockFeatures, sortFn_basic } from '@tanstack/react-table';
import type { WorkflowSummaryView, TagView } from '@/api/generated/api.types';
import { StateIndicator } from '@/components/custom/state-indicator';
import SortableCell from '@/components/custom/sortable-cell';
import { LastRunCell } from '@/components/custom/last-run-cell';
import { ProfileTimestamp, Timestamp } from '@/components/custom/timestamp';
import { Button } from '@/components/ui/button';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { parseCitadelDate, type DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { DataTable } from '@/components/ui/data-table';
import { actionsColumn, selectionColumn, tagsColumn } from '@/components/custom/resource-columns';
import { useSetSelectedResources } from '@/lib/atoms';
import type { DropdownActionComponent } from '@/pages/types';
import { useWorkflowRunEvents } from './hooks/useWorkflowRunsGroup';

export type WorkflowRow = WorkflowSummaryView & { tags: TagView[] };

export function WorkflowsTable({
  items,
  actions,
  isLoading,
}: {
  items: WorkflowRow[];
  actions: Record<string, DropdownActionComponent<WorkflowRow>>;
  isLoading: boolean;
}) {
  useWorkflowRunEvents();
  const formatDateTime = useProfileDateTimeFormatter();
  const setSelected = useSetSelectedResources<WorkflowRow>('Workflow');
  const cols = useMemo(() => columns(actions, formatDateTime), [actions, formatDateTime]);
  return <DataTable columns={cols} data={items} isLoading={isLoading} onSelectionChange={setSelected} />;
}

function triggerLabel({ schedule, event }: WorkflowRow) {
  if (schedule) return schedule.cron + ' · ' + schedule.timeZone;
  if (event) return event.outcome === 'Succeeded' ? 'On Script success' : 'On Script failure';
  return 'Manual';
}

function TriggerCell({ workflow }: { workflow: WorkflowRow }) {
  if (!workflow.schedule && !workflow.event) return <span className="text-sm text-muted-foreground">Manual</span>;
  const Icon = workflow.schedule ? CalendarClock : Zap;
  const label = triggerLabel(workflow);
  const rejection = workflow.lastTriggerRejection;
  return (
    <div className="flex flex-col items-start">
      <span className="inline-flex max-w-60 items-center gap-2 text-sm">
        <Icon aria-hidden className="size-3.5 shrink-0 text-muted-foreground" />
        <span className="truncate" title={label}>
          {label}
        </span>
        {workflow.enabled === false && <span className="text-xs text-muted-foreground">Paused</span>}
      </span>
      {rejection && (
        <Popover>
          <PopoverTrigger asChild>
            <Button variant="link" size="xs" className="font-normal text-status-warning-foreground has-[>svg]:px-0">
              <TriangleAlert aria-hidden />
              Automatic start blocked
            </Button>
          </PopoverTrigger>
          <PopoverContent align="start" aria-label="Automatic start blocked" className="space-y-2 text-sm">
            <div className="flex items-center justify-between gap-2">
              <span className="font-medium">Last blocked start</span>
              <ProfileTimestamp value={rejection.rejectedAt} className="text-xs text-muted-foreground" />
            </div>
            <p>{rejection.reason}</p>
            <Link className="inline-block text-primary hover:underline" to={`/workflows/edit/${workflow.id}/#config`}>
              Review workflow
            </Link>
          </PopoverContent>
        </Popover>
      )}
    </div>
  );
}

const columns = (
  actions: Record<string, DropdownActionComponent<WorkflowRow>>,
  formatDateTime: DateTimeFormatter,
): ColumnDef<StockFeatures, WorkflowRow>[] => [
  selectionColumn<WorkflowRow>('Select Workflow'),
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    sortFn: (a, b) => a.original.name.localeCompare(b.original.name),
    cell: ({ row: { original: d } }) => (
      <div className="flex min-w-0 items-center gap-1">
        <StateIndicator
          value={!!(d.schedule || d.event) && (d.enabled ?? true)}
          tooltip={
            d.schedule || d.event ? (d.enabled === false ? 'Automation paused' : 'Automation enabled') : 'Manual only'
          }
        />
        <Link className="truncate text-sm hover:underline" to={'/workflows/edit/' + d.id + '/'} title={d.name}>
          {d.name}
        </Link>
      </div>
    ),
  },
  {
    id: 'trigger',
    accessorFn: triggerLabel,
    header: ({ column }) => <SortableCell cellName="Trigger" column={column} />,
    cell: ({ row }) => <TriggerCell workflow={row.original} />,
  },
  {
    id: 'steps',
    accessorFn: (d) => d.stepCount,
    header: ({ column }) => <SortableCell cellName="Steps" column={column} />,
    sortFn: sortFn_basic,
  },
  {
    id: 'latestRun',
    accessorFn: (d) => parseCitadelDate(d.lastRun?.startedAt)?.getTime(),
    header: ({ column }) => <SortableCell cellName="Last run" column={column} />,
    sortUndefined: 'last',
    sortFn: sortFn_basic,
    cell: ({ row }) => {
      const run = row.original.lastRun;
      if (!run) return <LastRunCell />;
      return (
        <WorkflowRunAnchor runId={run.id} className="inline-flex hover:underline">
          <LastRunCell status={run.status}>
            <Timestamp value={run.startedAt} formatDateTime={formatDateTime} />
          </LastRunCell>
        </WorkflowRunAnchor>
      );
    },
  },
  tagsColumn<WorkflowRow>(),
  actionsColumn(actions),
];
