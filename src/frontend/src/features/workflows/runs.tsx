import { useCallback } from 'react';
import { WorkflowMembership } from './definitions';
import { Link } from 'react-router';
import { useQueryClient } from '@tanstack/react-query';
import { resourceQueryKey } from '@/api/dispatch';
import type { WorkflowRunView } from '@/api/generated/api.types';
import type { ResourceResponse } from '@/api/types';
import { useQueryReconciliation } from '@/hooks/useQueryReconciliation';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { reconcileEventPages } from '@/lib/collection-scope';
import { useRead } from '@/lib/hooks';
import { CitadelIcons } from '@/lib/icons';
import { Button } from '@/components/ui/button';
export function useRuns(activeStackId?: string) {
  const client = useQueryClient();
  const reconcile = useQueryReconciliation();
  const invalidate = useCallback(
    (scope?: unknown) => {
      if (scope === 'WorkflowDefinition') return;
      void reconcileEventPages(client, 'listWorkflowRuns', () => true);
    },
    [client],
  );
  useRealtimeGroup({
    groupName: 'workflow-runs',
    setupEventListeners: useCallback((hub) => hub.on('WorkflowRunsChanged', invalidate), [invalidate]),
    removeEventListeners: useCallback((hub) => hub.off('WorkflowRunsChanged', invalidate), [invalidate]),
  });
  const history = useRead('listWorkflowRuns', activeStackId ? { query: { activeStackId } } : undefined, {
    refetchOnWindowFocus: !activeStackId,
  });
  const accepted = (run: WorkflowRunView) => {
    // The realtime update may already have advanced the run past the response.
    // Only insert a missing run or merge a monotonic cancellation request.
    const update = (key: ReturnType<typeof resourceQueryKey>, insert: boolean) =>
      client.setQueryData<ResourceResponse<'listWorkflowRuns'>>(key, (previous) => {
        if (!previous) return previous;
        const existing = previous.data.find((r) => r.id === run.id);
        if (!existing) return insert ? { ...previous, data: [run, ...previous.data].slice(0, 100) } : previous;
        if (!run.cancelRequested || existing.status !== 'Running' || existing.cancelRequested) return previous;
        return { ...previous, data: previous.data.map((r) => (r.id === run.id ? { ...r, cancelRequested: true } : r)) };
      });
    update(resourceQueryKey('listWorkflowRuns'), !run.cancelRequested);
    update(resourceQueryKey('listWorkflowRuns', { query: { runId: run.id } }), false);
    return reconcile('workflow-runs', 'listWorkflowRuns');
  };
  return { history, accepted };
}

export function useWorkflowHistory(selected: string | null) {
  const { history, accepted } = useRuns();
  const runs = history.isError ? [] : (history.data?.data ?? []);
  const recent = runs.find((r) => r.id === selected);
  const exact = useRead(
    'listWorkflowRuns',
    { query: { runId: selected ?? undefined } },
    {
      enabled: !!selected && !recent && !history.isPending,
      refetchOnWindowFocus: true,
    },
  );
  const run = recent ?? (selected && !exact.isError ? exact.data?.data.find((r) => r.id === selected) : undefined);
  return { history, accepted, runs, exact, run };
}

export function ActiveStackWorkflow({ stackId }: { stackId: string }) {
  const { history } = useRuns(stackId);
  const run = history.data?.data.find((r) => r.stackId === stackId && r.status === 'Running');
  if (!run || history.isError) return <WorkflowMembership stackId={stackId} />;
  return (
    <Button variant="ghost" size="icon" className="size-8 text-primary" asChild>
      <Link
        aria-label="View active workflow"
        title={run.definition?.name ?? 'Back up and deploy'}
        to={'/workflows?run=' + run.id}>
        <CitadelIcons.Workflow className="size-4" />
      </Link>
    </Button>
  );
}
