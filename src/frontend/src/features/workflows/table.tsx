import { useMemo } from 'react';
import { Link } from 'react-router';
import { CalendarClock, Play, Zap } from 'lucide-react';
import { type ColumnDef, type StockFeatures, sortFn_basic } from '@tanstack/react-table';
import type { WorkflowSummaryView, WorkflowLastRunView, TagView } from '@/api/generated/api.types';
import { StateIndicator } from '@/components/custom/state-indicator';
import SortableCell from '@/components/custom/sortable-cell';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import { DataTable } from '@/components/ui/data-table';
import { actionsColumn, selectionColumn, tagsColumn } from '@/components/custom/resource-columns';
import { useSetSelectedResources } from '@/lib/atoms';
import type { DropdownActionComponent } from '@/pages/types';
import { RecentRuns, RunStatus, latestRun, useStackNames, useWorkflowHistory } from './runs';
import { useWorkflowTargets } from './targets';

export type WorkflowRow = WorkflowSummaryView & {
  tags: TagView[];
  latest?: WorkflowLastRunView | null;
  stack?: string;
};

export function WorkflowsTable({
  items,
  actions,
  isLoading,
}: {
  items: WorkflowRow[];
  actions: Record<string, DropdownActionComponent<WorkflowRow>>;
  isLoading: boolean;
}) {
  const { runs, history } = useWorkflowHistory(null);
  const { stackList } = useWorkflowTargets(items.some((d) => d.stackId) || runs.some((r) => r.stackId), false);
  const stacks = useStackNames(stackList);
  const rows = useMemo(() => {
    const recent = new Map<string, WorkflowLastRunView>();
    for (const run of runs) {
      if (run.definition && !recent.has(run.definition.id)) recent.set(run.definition.id, run);
    }
    return items.map((d) => {
      const latest = latestRun(d.lastRun, recent.get(d.id));
      return { ...d, stack: d.stackId ? (stacks.get(d.stackId) ?? 'Stack unavailable') : undefined, latest };
    });
  }, [items, runs, stacks]);
  const setSelected = useSetSelectedResources<WorkflowRow>('Workflow');
  const cols = useMemo(() => columns(actions), [actions]);
  return (
    <>
      <DataTable
        columns={cols}
        data={rows}
        isLoading={isLoading}
        onSelectionChange={setSelected}
        mobileColumns={['name']}
      />
      <RecentRuns runs={runs} history={history} stacks={stacks} quickLink />
    </>
  );
}

const columns = (
  actions: Record<string, DropdownActionComponent<WorkflowRow>>,
): ColumnDef<StockFeatures, WorkflowRow>[] => [
  selectionColumn<WorkflowRow>('Select Workflow'),
  {
    accessorKey: 'name',
    header: ({ column }) => <SortableCell cellName="Name" column={column} />,
    sortFn: (a, b) => a.original.name.localeCompare(b.original.name),
    cell: ({ row: { original: d } }) => (
      <div className="flex items-center gap-1">
        <StateIndicator
          value={!!(d.schedule || d.event) && (d.enabled ?? true)}
          tooltip={
            d.schedule || d.event ? (d.enabled === false ? 'Automation paused' : 'Automation enabled') : 'Manual only'
          }
        />
        <div className="min-w-0 max-w-72">
          <Link className="block truncate hover:underline" to={'/workflows/edit/' + d.id + '/'} title={d.name}>
            {d.name}
          </Link>
          {(d.description || d.stack) && (
            <div className="truncate text-xs text-muted-foreground">{d.description || d.stack}</div>
          )}
        </div>
      </div>
    ),
  },
  {
    id: 'trigger',
    header: 'Triggers',
    cell: ({ row: { original: d } }) => (
      <div className="space-y-1">
        <span className="flex items-center gap-2">
          <Play className="size-3.5 text-muted-foreground" />
          Manual
        </span>
        {d.schedule && (
          <span className="flex items-center gap-2">
            <CalendarClock className="size-3.5 text-muted-foreground" />
            {d.schedule.cron} · {d.schedule.timeZone}
          </span>
        )}
        {d.event && (
          <span className="flex items-center gap-2">
            <Zap className="size-3.5 text-muted-foreground" />
            Script {d.event.outcome.toLowerCase()}
          </span>
        )}
      </div>
    ),
  },
  {
    id: 'steps',
    accessorFn: (d) => d.stepCount,
    header: ({ column }) => <SortableCell cellName="Steps" column={column} />,
    sortFn: sortFn_basic,
  },
  {
    id: 'latest',
    accessorFn: (d) => (d.latest ? Date.parse(d.latest.startedAt) : undefined),
    header: ({ column }) => <SortableCell cellName="Last run" column={column} />,
    sortUndefined: 'last',
    sortFn: sortFn_basic,
    cell: ({
      row: {
        original: { latest },
      },
    }) =>
      latest ? (
        <Link to={'?run=' + latest.id} className="inline-flex items-center gap-2 hover:underline">
          <RunStatus value={latest.status} />
          <ProfileTimestamp value={latest.startedAt} />
        </Link>
      ) : (
        <span className="text-muted-foreground">—</span>
      ),
  },
  tagsColumn<WorkflowRow>(),
  actionsColumn(actions),
];
