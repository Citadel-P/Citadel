import { WorkflowRunAnchor } from '@/components/custom/sheet-link-actions';
import { LastRunCell } from '@/components/custom/last-run-cell';
import { useMemo } from 'react';
import { Clock } from 'lucide-react';
import type { ColumnDef, StockFeatures } from '@tanstack/react-table';
import type { WorkflowRunView } from '@/api/generated/api.types';
import { DataTable } from '@/components/ui/data-table';
import { runTriggerColumn } from '@/components/custom/run-columns';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { Timestamp } from '@/components/custom/timestamp';
import type { DateTimeFormatter } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import SortableCell from '@/components/custom/sortable-cell';
import { useRead } from '@/lib/hooks';
import { progress, nodeTitle } from '../nodes';
import { Elapsed } from '../runs';

function runRow(run: WorkflowRunView) {
  const status = run.cancelRequested && run.status === 'Running' ? 'Cancelling' : run.status;
  const nodes = run.definition?.nodes ?? [];
  const states = nodes.map((_, index) => progress(index, run));
  const succeeded = states.filter((state) => state === 'Succeeded').length;
  const skipped = states.filter((state) => state === 'Skipped').length;
  const matches = states.filter((state) => state === status).length;
  const index = states.indexOf(status);
  const detail =
    status === 'Succeeded' || index < 0
      ? undefined
      : matches > 1
        ? `${matches} steps ${status.toLowerCase()}`
        : `Step ${index + 1} · ${nodeTitle(nodes[index])}`;
  return {
    id: run.id,
    status,
    detail,
    succeeded,
    skipped,
    total: nodes.length,
    startedAt: run.startedAt,
    finishedAt: run.finishedAt,
    trigger: run.trigger === 'Event' ? 'Script event' : run.trigger || 'Manual',
  };
}
type RunRow = ReturnType<typeof runRow>;

const columns = (format: DateTimeFormatter): ColumnDef<StockFeatures, RunRow>[] => [
  {
    id: 'run',
    accessorKey: 'status',
    header: ({ column }) => <SortableCell column={column} cellName="Run" />,
    sortFn: (a, b) => a.original.status.localeCompare(b.original.status),
    cell: ({ row: { original: r } }) => (
      <WorkflowRunAnchor
        className="inline-flex flex-col items-start gap-1 hover:underline"
        aria-label={`View ${r.status.toLowerCase()} run, ${format(r.startedAt, 'exact')}${r.detail ? ', ' + r.detail : ''}`}
        runId={r.id}>
        <LastRunCell status={r.status} labelPrefix="Run">
          {r.status}
        </LastRunCell>
        {r.detail && <span className="pl-5.5 text-xs text-muted-foreground">{r.detail}</span>}
      </WorkflowRunAnchor>
    ),
  },
  runTriggerColumn<RunRow>(),
  {
    id: 'steps',
    header: 'Steps',
    cell: ({ row: { original: r } }) => (
      <span className="tabular-nums">
        {r.succeeded}/{r.total} succeeded
        {r.skipped > 0 && <span className="text-muted-foreground"> · {r.skipped} skipped</span>}
      </span>
    ),
  },
  {
    id: 'duration',
    header: 'Duration',
    cell: ({ row: { original: r } }) =>
      r.finishedAt || r.status === 'Running' || r.status === 'Cancelling' ? (
        <span className="inline-flex items-center gap-1.5">
          <Clock aria-hidden className="size-3.5 text-muted-foreground" />
          <Elapsed start={r.startedAt} end={r.finishedAt} />
        </span>
      ) : (
        '—'
      ),
  },
  {
    accessorKey: 'startedAt',
    header: ({ column }) => <SortableCell column={column} cellName="Started" />,
    sortFn: (a, b) => Date.parse(a.original.startedAt) - Date.parse(b.original.startedAt),
    cell: ({ row: { original: r } }) => <Timestamp value={r.startedAt} formatDateTime={format} />,
  },
];

// The editor's workflow-runs subscription also patches this page on each committed change.
export function WorkflowRunsTab({ id }: { id: string }) {
  const history = useRead('listWorkflowRuns', { query: { definitionId: id, summary: true } });
  const format = useProfileDateTimeFormatter();
  const cols = useMemo(() => columns(format), [format]);
  const runs = useMemo(
    () => (history.data?.data ?? []).filter((r) => r.definition?.id === id).map(runRow),
    [history.data, id],
  );
  if (history.isError)
    return <ResourceReadError error={history.error} refetch={history.refetch} isFetching={history.isFetching} />;
  if (!history.isPending && !runs.length)
    return <p className="rounded-lg border p-4 text-sm text-muted-foreground">No recent runs.</p>;
  return (
    <DataTable
      data={runs}
      columns={cols}
      isLoading={history.isPending}
      mobileColumns={['run', 'startedAt']}
      columnClassNames={{ run: 'max-md:w-1/2' }}
    />
  );
}
