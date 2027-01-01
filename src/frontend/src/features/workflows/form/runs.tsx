import { useMemo } from 'react';
import { Link } from 'react-router';
import type { ColumnDef, StockFeatures } from '@tanstack/react-table';
import type { WorkflowRunView } from '@/api/generated/api.types';
import { DataTable } from '@/components/ui/data-table';
import { runTriggerColumn } from '@/components/custom/run-columns';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import SortableCell from '@/components/custom/sortable-cell';
import { useRead } from '@/lib/hooks';
import { RunStatus, Elapsed } from '../runs';

type RunRow = WorkflowRunView & { trigger: string };

const columns: ColumnDef<StockFeatures, RunRow>[] = [
  {
    accessorKey: 'status',
    header: ({ column }) => <SortableCell column={column} cellName="Run" />,
    sortFn: (a, b) => a.original.status.localeCompare(b.original.status),
    cell: ({ row: { original: r } }) => (
      <Link className="inline-flex items-center gap-2 hover:underline" to={'/workflows?run=' + r.id}>
        <RunStatus value={r.status} />
        <span className="text-muted-foreground">Revision {r.definition?.version}</span>
      </Link>
    ),
  },
  runTriggerColumn<RunRow>(),
  { id: 'steps', header: 'Steps', cell: ({ row: { original: r } }) => r.definition?.nodes.length },
  {
    id: 'duration',
    header: 'Duration',
    cell: ({ row: { original: r } }) => <Elapsed start={r.startedAt} end={r.finishedAt} />,
  },
  {
    accessorKey: 'startedAt',
    header: ({ column }) => <SortableCell column={column} cellName="Started" />,
    sortFn: (a, b) => Date.parse(a.original.startedAt) - Date.parse(b.original.startedAt),
    cell: ({ row: { original: r } }) => <ProfileTimestamp value={r.startedAt} />,
  },
];

// The editor's workflow-runs subscription also patches this page on each committed change.
export function WorkflowRunsTab({ id }: { id: string }) {
  const history = useRead('listWorkflowRuns', { query: { definitionId: id } });
  const runs = useMemo(
    () =>
      (history.data?.data ?? [])
        .filter((r) => r.definition?.id === id)
        .map((r) => ({ ...r, trigger: r.trigger === 'Event' ? 'Script event' : (r.trigger ?? 'Manual') })),
    [history.data, id],
  );
  if (history.isError)
    return <ResourceReadError error={history.error} refetch={history.refetch} isFetching={history.isFetching} />;
  if (!history.isPending && !runs.length)
    return <p className="rounded-lg border p-4 text-sm text-muted-foreground">No recent runs.</p>;
  return (
    <DataTable data={runs} columns={columns} isLoading={history.isPending} mobileColumns={['status', 'startedAt']} />
  );
}
