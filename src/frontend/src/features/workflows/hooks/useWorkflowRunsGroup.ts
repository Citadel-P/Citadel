import { createContext, useCallback, useContext } from 'react';
import { useQueryClient, type Query, type QueryClient } from '@tanstack/react-query';
import { resourceQueryKey } from '@/api/dispatch';
import type { WorkflowLastRunView, WorkflowRunView } from '@/api/generated/api.types';
import type { ResourceArgs, ResourceResponse } from '@/api/types';
import { useQueryReconciliation } from '@/hooks/useQueryReconciliation';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { reconcileEventPages } from '@/lib/collection-scope';
import { useRead } from '@/lib/hooks';
import { stackTargets } from '../nodes';

type RunChange = 'snapshot' | 'start' | 'cancel';

function olderProgress(existing: WorkflowRunView, next: WorkflowRunView) {
  // Native operation IDs and settled steps cannot disappear. Parallel runs
  // rotate their dispatch cursor, so compare each step instead of the cursor.
  if ((existing.backupRunId && !next.backupRunId) || (existing.operationId && !next.operationId)) return true;
  if (Object.keys(existing.nodeOperations ?? {}).some((key) => !next.nodeOperations?.[key])) return true;
  if (existing.steps?.length)
    return existing.steps.some((step, index) => {
      const after = next.steps?.[index];
      if (!after || after.id !== step.id) return true;
      if (step.status === 'Waiting') return false;
      if (step.status === 'Running')
        return after.status === 'Waiting' || (!!step.resumeAt && after.status === 'Running' && !after.resumeAt);
      return step.status !== after.status;
    });
  if (existing.definition) return (existing.cursor ?? 0) > (next.cursor ?? 0);
  const stackSteps = ['Backup', 'Deploy', 'Health'];
  return stackSteps.indexOf(existing.step) > stackSteps.indexOf(next.step);
}

function mergeRun(existing: WorkflowRunView | undefined, run: WorkflowRunView, source: RunChange) {
  if (!existing) return source === 'cancel' ? undefined : run;
  // A mutation response or a snapshot crossing an HTTP read may already
  // have been overtaken by settlement or committed alert evaluation.
  if (existing.status !== 'Running') {
    if (source !== 'snapshot' || run.status !== existing.status) return;
    if (existing.alertStatus && existing.alertStatus !== 'Pending' && run.alertStatus !== existing.alertStatus) return;
  }
  if (source !== 'snapshot' && run.status === 'Running')
    return run.cancelRequested && !existing.cancelRequested ? { ...existing, cancelRequested: true } : undefined;
  if (existing.cancelRequested && !run.cancelRequested) return;
  if (run.status === 'Running' && olderProgress(existing, run)) return;
  return run;
}

// Match the authorized recent window in WorkflowRepository.list. A step
// notification must not move an old run ahead of a more recent one.
function compareRuns(a: WorkflowRunView, b: WorkflowRunView) {
  return (
    Number(b.status === 'Running') - Number(a.status === 'Running') ||
    Date.parse(b.startedAt) - Date.parse(a.startedAt) ||
    b.id.localeCompare(a.id)
  );
}

// A catalog read can race a live update or the recent page. A late
// Running snapshot never replaces a settled result for the same run.
function latestRun(saved: WorkflowLastRunView | undefined | null, incoming?: WorkflowLastRunView) {
  if (!incoming) return saved;
  if (!saved) return incoming;
  if (saved.id === incoming.id) return saved.status === 'Running' && incoming.status !== 'Running' ? incoming : saved;
  return (Date.parse(incoming.startedAt) - Date.parse(saved.startedAt) || incoming.id.localeCompare(saved.id)) > 0
    ? incoming
    : saved;
}

// A scoped event cannot replace an initial or reconnect page. Merge into
// the same successful query only after its pending read has settled.
async function patchPage<T>(client: QueryClient, page: Query | undefined, merge: (previous: T) => T | undefined) {
  if (!page) return;
  if (page.state.fetchStatus === 'fetching') {
    try {
      await page.promise;
    } catch {
      return;
    }
  }
  if (client.getQueryCache().get(page.queryHash) !== page || page.state.status !== 'success') return;
  client.setQueryData<T>(page.queryKey, (previous) => (previous === undefined ? undefined : merge(previous)));
}

type Catalog = ResourceResponse<'listWorkflowDefinitions'>;
// Active-only reads remember settlements until the next authoritative read.
// Keep IDs, so a delayed start cannot restore a finished run or retain its payload.
type RunPage = ResourceResponse<'listWorkflowRuns'> & { settled?: WorkflowLastRunView; settledIds?: string[] };

function summary({ id, startedAt, status }: WorkflowRunView): WorkflowLastRunView {
  return { id, startedAt, status };
}

function updateStack(page: RunPage, run: WorkflowRunView, source: RunChange) {
  const active = page.data[0];
  const previous = active ?? page.settled;
  if (previous && previous.id !== run.id && latestRun(previous, run) === previous) return;
  if (run.status !== 'Running') return { ...page, data: [], settled: summary(run) };
  if (page.settled?.id === run.id) return;
  const next = mergeRun(active?.id === run.id ? active : undefined, run, source);
  if (next) return { ...page, data: [next] };
}

export function runStacks(run: WorkflowRunView) {
  return stackTargets(run.definition?.nodes, run.stackId);
}

// Realtime sends one exact run. Keep large payloads out of table and admission caches.
function compactRun(run: WorkflowRunView): WorkflowRunView {
  return {
    ...run,
    snapshotIds: [],
    snapshotCount: undefined,
    definition: run.definition && { ...run.definition, graph: undefined, positions: undefined },
    steps: run.steps?.map(({ output: _output, ...step }) => step),
  };
}

function applyRun(client: QueryClient, run: WorkflowRunView, source: RunChange) {
  const cache = client.getQueryCache();
  const definitionId = run.definition?.id;
  const update = (query?: ResourceArgs<'listWorkflowRuns'>['query']) => {
    const key = resourceQueryKey('listWorkflowRuns', query && { query });
    return patchPage<RunPage>(client, cache.find({ queryKey: key, exact: true }), (page) => {
      if (query?.activeStackId) return updateStack(page, run, source);
      const activeOnly = query?.summary && !query.definitionId;
      if (activeOnly && page.settledIds?.includes(run.id)) return;
      const next = mergeRun(
        page.data.find((r) => r.id === run.id),
        run,
        source,
      );
      if (!next) return;
      if (query?.runId) return { ...page, data: [next] };
      const data = page.data.filter((r) => r.id !== run.id);
      if (activeOnly && next.status !== 'Running') {
        return { ...page, data, settledIds: [next.id, ...(page.settledIds ?? [])].slice(0, 100) };
      }
      data.push(query?.summary ? compactRun(next) : next);
      return { ...page, data: data.sort(compareRuns).slice(0, 100) };
    });
  };
  const writes = [update(), update({ summary: true }), update({ runId: run.id })];
  for (const activeStackId of runStacks(run)) writes.push(update({ activeStackId }));
  if (definitionId) {
    writes.push(update({ definitionId, summary: true }));
    for (const page of cache.findAll({ queryKey: ['listWorkflowDefinitions'], type: 'active' })) {
      const query = (page.queryKey[1] as ResourceArgs<'listWorkflowDefinitions'> | undefined)?.query;
      if (
        query?.stackId ||
        query?.deploymentId ||
        query?.gitRepositoryId ||
        query?.buildProjectId ||
        query?.scriptId ||
        query?.backupPolicyId
      )
        continue;
      writes.push(
        patchPage<Catalog>(client, page, (previous) => {
          const row = previous.data.find((d) => d.id === definitionId);
          if (!row) return;
          const lastRun = latestRun(row.lastRun, summary(run));
          if (row.lastRun === lastRun) return;
          return { ...previous, data: previous.data.map((d) => (d === row ? { ...d, lastRun } : d)) };
        }),
      );
    }
  }
  return Promise.all(writes);
}

export function useWorkflowRunUpdates(enabled = true) {
  const client = useQueryClient();
  const reconcile = useQueryReconciliation();
  const invalidate = useCallback(
    (scope?: unknown) => {
      if (scope === 'WorkflowDefinition') return;
      if (scope === 'WorkflowRun') {
        // The authorized lookup could no longer return a changed row. Drop
        // stale output and in-flight reads before rechecking membership.
        void client.resetQueries({ queryKey: ['listWorkflowRuns'] });
        // The catalog embeds a separately authorized last-run summary.
        void client.resetQueries({
          queryKey: ['listWorkflowDefinitions'],
          predicate: ({ state }) =>
            state.fetchStatus === 'fetching' || !!(state.data as Catalog | undefined)?.data.some((d) => d.lastRun),
        });
        return;
      }
      void reconcileEventPages(client, 'listWorkflowRuns', () => true);
    },
    [client],
  );
  const receive = useCallback(
    (run: WorkflowRunView) => {
      void applyRun(client, run, 'snapshot');
    },
    [client],
  );
  const { isConnected } = useRealtimeGroup({
    groupName: 'workflow-runs',
    enabled,
    setupEventListeners: useCallback(
      (hub) => {
        hub.on('WorkflowRunsChanged', invalidate);
        hub.on('WorkflowRunUpdated', receive);
      },
      [invalidate, receive],
    ),
    removeEventListeners: useCallback(
      (hub) => {
        hub.off('WorkflowRunsChanged', invalidate);
        hub.off('WorkflowRunUpdated', receive);
      },
      [invalidate, receive],
    ),
  });
  const accepted = async (run: WorkflowRunView, insert: boolean) => {
    await applyRun(client, run, insert ? 'start' : 'cancel');
    return reconcile('workflow-runs', 'listWorkflowRuns');
  };
  return { accepted, isConnected };
}

// A parent tracking workflow runs already reconciles every authorized run query.
export const WorkflowRunSubscription = createContext(false);

export function useWorkflowRunEvents(enabled = true) {
  const subscribed = useContext(WorkflowRunSubscription);
  return useWorkflowRunUpdates(enabled && !subscribed).accepted;
}

export function useWorkflowRunsGroup(query?: ResourceArgs<'listWorkflowRuns'>['query'], enabled = true) {
  const accepted = useWorkflowRunEvents(enabled);
  const history = useRead('listWorkflowRuns', query && { query }, {
    enabled,
    gcTime: query?.runId ? 0 : undefined,
    refetchOnWindowFocus: !query?.activeStackId,
  });
  return { history, accepted };
}

export function useWorkflowHistory(selected: string | null, enabled = true) {
  const { history, accepted } = useWorkflowRunsGroup(selected ? { runId: selected } : { summary: true }, enabled);
  const runs = history.isError ? [] : (history.data?.data ?? []);
  return { history, accepted, runs, run: runs.find((r) => r.id === selected) };
}
