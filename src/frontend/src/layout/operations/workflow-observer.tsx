import { lazy, Suspense, useContext, useEffect, useRef } from 'react';
import { OperationSheet } from '@/components/custom/task-sheet';
import { SheetDescription, SheetTitle } from '@/components/ui/sheet';
import { Button } from '@/components/ui/button';
import Loader from '@/components/ui/loader';
import { useRead } from '@/lib/hooks';
import { canShowCachedResource } from '@/lib/request-error';
import { OperationScope } from '@/lib/operations';
import { active, type Row } from './model';

const RunSheet = lazy(() => import('@/features/workflows/run-sheet'));

type Props = { row: Row; id: string; refresh: number; connection?: string; remove: () => void };

export function WorkflowObserver({ row, id, refresh, connection, remove }: Props) {
  const { selected, report, close, minimize } = useContext(OperationScope)!;
  const following = active(row) || !row.settled;
  const { data, error, refetch } = useRead(
    'listWorkflowRuns',
    { query: { runId: id } },
    {
      enabled: following || selected || !!row.minimized,
      retry: false,
      gcTime: 0,
      meta: { suppressErrorToast: true },
    },
  );
  const run = data?.data.find((item) => item.id === id);
  const denied =
    !canShowCachedResource(error) || (!!data && (!run || (!!row.ownerId && run.definition?.id !== row.ownerId)));
  const last = useRef({ refresh, connection });
  useEffect(() => {
    const before = last.current;
    last.current = { refresh, connection };
    if (!following || denied) return;
    if (
      (connection === 'Connected' && before.connection !== connection) ||
      (refresh !== before.refresh && (connection !== 'Connected' || error))
    ) {
      void refetch({ cancelRefetch: false });
    }
  }, [refresh, connection, error, following, denied, refetch]);

  useEffect(() => {
    if (denied) remove();
    else if (error) report({ status: 'Unconfirmed', settled: false });
    else if (run)
      report({
        name: run.definition?.name ?? 'Back up and deploy',
        status: run.status === 'Running' && run.cancelRequested ? 'Cancelling' : run.status,
        stage: run.status === 'Running' ? run.step : undefined,
        started: Date.parse(run.startedAt),
        finished: run.finishedAt ? Date.parse(run.finishedAt) : undefined,
        settled: run.status !== 'Running',
      });
  }, [denied, error, run, remove, report]);

  if (!selected || denied) return null;
  const loading = (
    <div className="p-4">
      <SheetTitle>Workflow run</SheetTitle>
      <SheetDescription>{error ? 'Run status could not be confirmed.' : 'Loading run…'}</SheetDescription>
      {error ? (
        <Button variant="outline" size="sm" onClick={() => void refetch()}>
          Retry
        </Button>
      ) : (
        <Loader />
      )}
    </div>
  );
  const fallback = <OperationSheet>{loading}</OperationSheet>;
  return run && !error ? (
    <Suspense fallback={fallback}>
      <RunSheet run={run} close={close} minimize={minimize} />
    </Suspense>
  ) : (
    fallback
  );
}
