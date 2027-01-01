import { OperationSheetFrame } from '@/components/custom/operation-header';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { BuildRunDetails, BuildDuration, BuildImages, BuildSource } from './run-details';
import { runQueuedColumn, runTriggerColumn, runStatusColumn } from '@/components/custom/run-columns';
import { EmptyValue } from '@/features/tags/components';
import { AuthorizedProject, BuildRunView } from '@/api/generated/api.types';
import { runTableColumnClasses } from '@/components/custom/run-status-badge';
import SortableCell from '@/components/custom/sortable-cell';
import { Button } from '@/components/ui/button';
import { DataTable } from '@/components/ui/data-table';
import { useReconcileBuildRun } from '../cache';
import { useRunHistoryGroup } from '@/hooks/useRunHistoryGroup';
import { useMutate, useRead } from '@/lib/hooks';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { StockFeatures, ColumnDef } from '@tanstack/react-table';
import { useQueryClient } from '@tanstack/react-query';
import { Ban, SquareTerminal } from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { toast } from 'sonner';
import { isActiveBuildRun, pickMostAdvancedBuildRun } from '../build-run-state';
import { useBuildRunQuery } from '../hooks/useBuildRunQuery';

export function BuildRunsTab({ resource }: { resource: AuthorizedProject }) {
  const [selectedId, setSelectedId] = useState<string>();
  const { runId: requestedRunId, clearRunId } = useBuildRunQuery();
  const queryClient = useQueryClient();
  const reconcile = useReconcileBuildRun();
  const {
    mutateAsync: cancelRun,
    isPending: cancelPending,
    isSuccess: cancelRequested,
    variables: cancelTarget,
  } = useMutate('cancelBuildRun', {
    onSuccess: (_, { id }) => reconcile(resource.id, id),
  });
  const formatDateTime = useProfileDateTimeFormatter();
  const readArgs = useMemo(() => ({ query: { projectId: resource.id, limit: 50 } }), [resource.id]);
  const { data, isLoading, isError, error, refetch, isFetching } = useRead('listBuildRuns', readArgs);

  const consumedRunIdRef = useRef<string | undefined>(undefined);
  const selectedRunQuery = useRead(
    'getBuildRun',
    { id: selectedId ?? '' },
    {
      enabled: Boolean(selectedId),
    },
  );

  useEffect(() => {
    if (!requestedRunId) {
      consumedRunIdRef.current = undefined;
      return;
    }

    if (consumedRunIdRef.current === requestedRunId) return;

    consumedRunIdRef.current = requestedRunId;
    setSelectedId(requestedRunId);
  }, [requestedRunId]);

  const visibleRuns = useMemo(() => data?.data.runs ?? [], [data]);
  const selectedRunFromList = visibleRuns.find((run) => run.id === selectedId);
  const detail = selectedRunQuery.data?.data;
  const selectedRun = selectedRunQuery.isError
    ? undefined
    : pickMostAdvancedBuildRun(
        selectedRunFromList,
        detail && detail.id === selectedId && detail.buildProjectId === resource.id ? detail : undefined,
      );
  const displayedRuns = useMemo(
    () => mergeSelectedRun(visibleRuns, selectedRun ?? undefined),
    [selectedRun, visibleRuns],
  );
  const handleBuildRunInfoUpdated = useCallback(
    (run: BuildRunView, action: string, sourceGroup?: string) => {
      if (selectedId !== run.id) return;
      const queryKey = ['getBuildRun', { id: run.id }];
      if (action === 'delete') {
        if (sourceGroup === `build-run:${run.id}`) {
          setSelectedId(undefined);
          clearRunId();
          queryClient.removeQueries({ queryKey, exact: true });
        }
        return;
      }
      void queryClient.cancelQueries({ queryKey, exact: true });
      queryClient.setQueryData<{ data: BuildRunView }>(queryKey, (previous) => ({
        data: pickMostAdvancedBuildRun(previous?.data, run) ?? run,
      }));
      queryClient.invalidateQueries({ queryKey: ['getBuildRunRecovery', { id: run.id }] });
    },
    [clearRunId, selectedId, queryClient],
  );
  const matchesProject = useCallback((run: BuildRunView) => run.buildProjectId === resource.id, [resource.id]);

  useRunHistoryGroup<BuildRunView>({
    groupName: `build-runs:${resource.id}`,
    operation: 'listBuildRuns',
    readArgs,
    eventName: 'BuildRunInfoUpdated',
    matches: matchesProject,
    merge: mergeBuildRun,
    onUpdate: handleBuildRunInfoUpdated,
  });

  const handleCancel = useCallback(
    async (run: BuildRunView) => {
      try {
        await cancelRun({ id: run.id });
        toast.success('Build cancellation requested');
      } catch {
        /**Nope */
      }
    },
    [cancelRun],
  );

  const cancel = resource.capabilities?.canApply === true ? handleCancel : undefined;
  const cancellingId = cancelRequested ? cancelTarget?.id : undefined;
  const columns = useMemo(
    () => runColumns(setSelectedId, cancel, cancelPending, cancellingId, formatDateTime),
    [cancelPending, cancellingId, formatDateTime, cancel],
  );

  return (
    <div className="flex flex-col gap-4">
      {selectedId && !selectedRun && (selectedRunQuery.isError || detail) && (
        <p className="text-sm text-muted-foreground">This run is unavailable for this build project.</p>
      )}
      {isError ? (
        <ResourceReadError error={error} refetch={refetch} isFetching={isFetching} />
      ) : !isLoading && !displayedRuns.length ? (
        <p className="rounded-lg border p-4 text-sm text-muted-foreground">No recent runs.</p>
      ) : (
        <DataTable
          mobileColumns={['status', 'queuedAt']}
          columnClassNames={runTableColumnClasses}
          columns={columns}
          data={displayedRuns}
          isLoading={isLoading}
        />
      )}

      {selectedRun && (
        <OperationSheetFrame
          onClose={() => {
            consumedRunIdRef.current = undefined;
            setSelectedId(undefined);
            clearRunId();
          }}>
          <BuildRunDetails
            key={selectedRun.id}
            run={selectedRun}
            actions={
              cancel &&
              isActiveBuildRun(selectedRun) && (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  disabled={cancelPending || cancellingId === selectedRun.id}
                  onClick={() => cancel(selectedRun)}>
                  <Ban className="size-4" />
                  {cancellingId === selectedRun.id ? 'Cancellation requested' : 'Cancel'}
                </Button>
              )
            }
          />
        </OperationSheetFrame>
      )}
    </div>
  );
}

function mergeBuildRun(previous: BuildRunView, incoming: BuildRunView) {
  return pickMostAdvancedBuildRun(previous, incoming) ?? incoming;
}

function sortRuns(runs: BuildRunView[]) {
  return [...runs].sort((a, b) => String(b.queuedAt).localeCompare(String(a.queuedAt)));
}

function mergeSelectedRun(runs: BuildRunView[], selectedRun?: BuildRunView) {
  if (!selectedRun) return runs;

  const index = runs.findIndex((run) => run.id === selectedRun.id);
  if (index === -1) return sortRuns([selectedRun, ...runs]);

  const merged = pickMostAdvancedBuildRun(runs[index], selectedRun);
  if (!merged || merged === runs[index]) return runs;

  const updated = [...runs];
  updated[index] = merged;
  return sortRuns(updated);
}

const runColumns = (
  onSelectLog: (id: string) => void,
  onCancel: ((run: BuildRunView) => void) | undefined,
  cancelPending: boolean,
  cancellingId: string | undefined,
  formatDateTime: ReturnType<typeof useProfileDateTimeFormatter>,
): ColumnDef<StockFeatures, BuildRunView>[] => [
  runStatusColumn((run) => onSelectLog(run.id)),
  {
    accessorKey: 'branch',
    header: ({ column }) => <SortableCell cellName="Source" column={column} />,
    cell: ({ row: { original: run } }) => (
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm">
        <BuildSource run={run} />
        {!run.branch && !run.resolvedCommitSha && <EmptyValue />}
      </div>
    ),
  },
  {
    accessorKey: 'imageReferences',
    header: ({ column }) => <SortableCell cellName="Image" column={column} />,
    cell: ({ row: { original: run } }) =>
      run.imageReferences?.length ? (
        <div className="max-w-72">
          <BuildImages images={run.imageReferences} />
        </div>
      ) : (
        <EmptyValue />
      ),
    sortFn: (a, b) => (a.original.imageReferences[0] ?? '').localeCompare(b.original.imageReferences[0] ?? ''),
  },
  runTriggerColumn(),
  {
    id: 'duration',
    header: 'Duration',
    cell: ({ row }) => <BuildDuration run={row.original} />,
  },
  runQueuedColumn(formatDateTime),
  {
    id: 'actions',
    cell: ({ row }) => {
      const cancellable = isActiveBuildRun(row.original);
      return (
        <div className="flex justify-end gap-1">
          <Button
            type="button"
            size="icon-sm"
            variant="ghost"
            onClick={() => onSelectLog(row.original.id)}
            aria-label="View logs"
            title="View logs">
            <SquareTerminal className="size-3.5" />
          </Button>
          {onCancel && cancellable && (
            <Button
              type="button"
              size="icon-sm"
              variant="ghost"
              disabled={cancelPending || cancellingId === row.original.id}
              onClick={() => onCancel(row.original)}
              aria-label="Cancel build"
              title="Cancel build">
              <Ban className="size-3.5" />
            </Button>
          )}
        </div>
      );
    },
  },
];
