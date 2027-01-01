import { useCallback, useState, useEffect, useMemo } from 'react';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import { formatRunDuration } from '@/lib/date-time';
import { StateBadge } from '@/components/custom/state-badge';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { WorkflowAlertResult } from './alerts';
import { WorkflowMembership } from './definitions';
import { Link } from 'react-router';
import { useQueryClient, type Query, type QueryClient } from '@tanstack/react-query';
import type { RealtimeConnection } from '@/lib/realtime-connection';
import { resourceQueryKey } from '@/api/dispatch';
import type { WorkflowLastRunView, WorkflowRunView } from '@/api/generated/api.types';
import type { ResourceResponse } from '@/api/types';
import { useQueryReconciliation } from '@/hooks/useQueryReconciliation';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { reconcileEventPages } from '@/lib/collection-scope';
import { canShowCachedResource } from '@/lib/request-error';
import { useRead } from '@/lib/hooks';
import { CitadelIcons } from '@/lib/icons';
import { Button } from '@/components/ui/button';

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
    if (source !== 'snapshot' || run.status === 'Running') return;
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
export function latestRun(saved: WorkflowLastRunView | undefined | null, incoming?: WorkflowLastRunView) {
  if (!incoming) return saved;
  if (!saved) return incoming;
  if (saved.id === incoming.id) return saved.status === 'Running' && incoming.status !== 'Running' ? incoming : saved;
  return (Date.parse(incoming.startedAt) - Date.parse(saved.startedAt) || incoming.id.localeCompare(saved.id)) > 0
    ? incoming
    : saved;
}

// A scoped event cannot replace an initial or reconnect page. Merge into
// the same successful query only after its pending read has settled.
async function afterRead(client: QueryClient, page: Query, merge: () => void) {
  if (page.state.fetchStatus === 'fetching') {
    try {
      await page.promise;
    } catch {
      return;
    }
  }
  if (client.getQueryCache().get(page.queryHash) === page && page.state.status === 'success') merge();
}

function patchLastRun(client: QueryClient, run: WorkflowRunView) {
  const definitionId = run.definition?.id;
  if (!definitionId) return;
  const { id, startedAt, status } = run;
  const catalogs = client.getQueryCache().findAll({
    queryKey: ['listWorkflowDefinitions'],
    type: 'active',
    predicate: ({ queryKey }) => {
      const args = queryKey[1] as { query?: { stackId?: string; deploymentId?: string } } | undefined;
      // Membership popovers only display the name.
      return !args?.query?.stackId && !args?.query?.deploymentId;
    },
  });
  return Promise.all(
    catalogs.map((page) =>
      afterRead(client, page, () => {
        client.setQueryData<ResourceResponse<'listWorkflowDefinitions'>>(page.queryKey, (previous) => {
          if (!previous) return;
          const row = previous.data.find((d) => d.id === definitionId);
          if (!row) return;
          const lastRun = latestRun(row.lastRun, { id, startedAt, status });
          if (lastRun === row.lastRun) return;
          return { ...previous, data: previous.data.map((d) => (d === row ? { ...d, lastRun } : d)) };
        });
      }),
    ),
  );
}

// An empty active Stack page remembers the most recent settlement until
// its next authoritative read, without retaining the run's graph or output.
type RunPage = ResourceResponse<'listWorkflowRuns'> & { settled?: WorkflowLastRunView };

async function applyRun(client: QueryClient, run: WorkflowRunView, source: RunChange) {
  const update = (key: ReturnType<typeof resourceQueryKey>, scope: 'recent' | 'exact' | 'stack') => {
    const page = client.getQueryCache().find({ queryKey: key, exact: true });
    if (!page) return;
    return afterRead(client, page, () => {
      client.setQueryData<RunPage>(key, (previous) => {
        if (!previous) return;
        const existing = previous.data.find((r) => r.id === run.id);
        // A late start or step from a previous run cannot replace the
        // currently active run on the same Stack.
        if (scope === 'stack') {
          if (previous.settled && latestRun(previous.settled, run) === previous.settled) return;
          if (!existing && previous.data[0] && compareRuns(previous.data[0], run) < 0) return;
          if (run.status !== 'Running') {
            const { id, startedAt, status } = run;
            return { ...previous, data: [], settled: { id, startedAt, status } };
          }
        }
        const next = mergeRun(existing, run, source);
        if (!next) return;
        const data = previous.data.filter((r) => r.id !== run.id);
        data.push(next);
        return { ...previous, data: data.sort(compareRuns).slice(0, scope === 'recent' ? 100 : 1) };
      });
    });
  };
  await Promise.all([
    patchLastRun(client, run),
    update(resourceQueryKey('listWorkflowRuns'), 'recent'),
    run.definition &&
      update(resourceQueryKey('listWorkflowRuns', { query: { definitionId: run.definition.id } }), 'recent'),
    update(resourceQueryKey('listWorkflowRuns', { query: { runId: run.id } }), 'exact'),
    run.stackId && update(resourceQueryKey('listWorkflowRuns', { query: { activeStackId: run.stackId } }), 'stack'),
  ]);
}

export function useRuns(activeStackId?: string, enabled = true) {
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
            state.fetchStatus === 'fetching' ||
            !!(state.data as ResourceResponse<'listWorkflowDefinitions'> | undefined)?.data.some((d) => d.lastRun),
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
  useRealtimeGroup({
    groupName: 'workflow-runs',
    enabled,
    setupEventListeners: useCallback(
      (hub: RealtimeConnection) => {
        hub.on('WorkflowRunsChanged', invalidate);
        hub.on('WorkflowRunUpdated', receive);
      },
      [invalidate, receive],
    ),
    removeEventListeners: useCallback(
      (hub: RealtimeConnection) => {
        hub.off('WorkflowRunsChanged', invalidate);
        hub.off('WorkflowRunUpdated', receive);
      },
      [invalidate, receive],
    ),
  });
  const history = useRead('listWorkflowRuns', activeStackId ? { query: { activeStackId } } : undefined, {
    enabled,
    refetchOnWindowFocus: !activeStackId,
  });
  const accepted = async (run: WorkflowRunView, insert: boolean) => {
    await applyRun(client, run, insert ? 'start' : 'cancel');
    return reconcile('workflow-runs', 'listWorkflowRuns');
  };
  return { history, accepted };
}

export function useWorkflowHistory(selected: string | null, enabled = true) {
  const { history, accepted } = useRuns(undefined, enabled);
  const runs = history.isError ? [] : (history.data?.data ?? []);
  const recent = runs.find((r) => r.id === selected);
  const lookup = !!selected && !recent && !history.isPending && canShowCachedResource(history.error);
  const exact = useRead(
    'listWorkflowRuns',
    { query: { runId: selected ?? undefined } },
    {
      enabled: lookup,
      gcTime: 0,
      refetchOnWindowFocus: true,
    },
  );
  const run = recent ?? (lookup && !exact.isError ? exact.data?.data.find((r) => r.id === selected) : undefined);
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

export function RunStatus({ value }: { value: string }) {
  return <StateBadge kind="run" value={value} />;
}

export function Elapsed({ start, end }: { start: string; end?: string | null }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (end) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [end]);
  const ms = (end ? Date.parse(end) : now) - Date.parse(start);
  return <span className="tabular-nums">{Number.isFinite(ms) ? formatRunDuration(Math.max(0, ms)) : '—'}</span>;
}

export function useStackNames(stacks: { id: string; name: string }[]) {
  return useMemo(() => new Map(stacks.map((s) => [s.id, s.name])), [stacks]);
}

export function RecentRuns({
  runs,
  history,
  stacks,
  selected,
  quickLink,
}: {
  runs: WorkflowRunView[];
  history: ReturnType<typeof useRuns>['history'];
  stacks: ReadonlyMap<string, string>;
  selected?: string | null;
  quickLink?: boolean;
}) {
  const [expanded, setExpanded] = useState(false);
  const recent = expanded ? runs : runs.slice(0, 10);
  return (
    <section className="rounded-lg border">
      <header className="flex flex-wrap items-center justify-between gap-2 px-4 py-3">
        <h2 className="font-medium">Your recent runs</h2>
        {quickLink && (
          <Button variant="link" size="sm" className="h-6 px-1 text-xs" asChild>
            <Link to="?quick=stack">Back up and deploy once</Link>
          </Button>
        )}
      </header>
      {history.isError ? (
        <ResourceReadError error={history.error} refetch={history.refetch} isFetching={history.isFetching} />
      ) : (
        !runs.length && (
          <p className="border-t p-4 text-sm text-muted-foreground">
            {history.isPending ? 'Loading runs…' : 'No recent runs.'}
          </p>
        )
      )}
      {recent.map((r) => (
        <Link
          key={r.id}
          to={'/workflows?run=' + r.id}
          aria-current={selected === r.id ? 'page' : undefined}
          className="flex flex-wrap items-center gap-3 border-t px-4 py-3 text-left text-sm hover:bg-muted aria-current:bg-muted">
          {r.definition ? <CitadelIcons.Workflow className="size-4" /> : <CitadelIcons.Stack className="size-4" />}
          <span className="mr-auto">
            {[r.definition?.name, r.stackId && (stacks.get(r.stackId) ?? r.stackId)].filter(Boolean).join(' · ') ||
              'Back up and deploy'}
          </span>
          <span className="text-xs text-muted-foreground">
            {r.trigger === 'Event' ? 'Script event' : (r.trigger ?? 'Manual')}
          </span>
          <RunStatus value={r.status} />
          <ProfileTimestamp value={r.startedAt} />
        </Link>
      ))}
      {runs.length > 10 && (
        <div className="border-t px-3 py-1">
          <Button size="sm" variant="link" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
            {expanded ? 'Show fewer runs' : 'Show all ' + runs.length + ' recent runs'}
          </Button>
        </div>
      )}
    </section>
  );
}

export function RunDetails({ run, cancel, pending }: { run: WorkflowRunView; cancel: () => void; pending: boolean }) {
  return (
    <div className="space-y-2 px-4 py-3 text-sm">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <h3 className="font-medium">Run details</h3>
        <RunStatus value={run.status} />
        <p className="mr-auto text-muted-foreground">
          {run.trigger === 'Event' ? 'Script event' : (run.trigger ?? 'Manual')} · Started{' '}
          <ProfileTimestamp value={run.startedAt} />
          {(run.status === 'Running' || run.finishedAt) && (
            <>
              {' '}
              · <Elapsed start={run.startedAt} end={run.finishedAt} />
            </>
          )}
        </p>
        {run.status === 'Running' && (
          <Button
            size="sm"
            variant="outline"
            aria-describedby="workflow-cancel-note"
            disabled={pending || run.cancelRequested}
            onClick={cancel}>
            {run.cancelRequested ? 'Cancellation requested' : 'Cancel run'}
          </Button>
        )}
      </div>
      {run.status === 'Running' && (
        <p id="workflow-cancel-note" className="text-xs text-muted-foreground">
          Cancellation skips remaining steps. Running actions may finish.
        </p>
      )}
      {run.status === 'Running' && run.step === 'Delay' && run.resumeAt && (
        <p>
          Resumes <ProfileTimestamp value={run.resumeAt} />
        </p>
      )}
      {run.reason && <p role="status">{run.reason}</p>}
      <WorkflowAlertResult run={run} />
      <details>
        <summary className="cursor-pointer text-muted-foreground">Run ID and results</summary>
        <dl className="mt-2 space-y-2 break-all">
          <div>
            <dt className="text-muted-foreground">Run ID</dt>
            <dd>{run.id}</dd>
          </div>
          {run.snapshotIds.length > 0 && (
            <div>
              <dt className="text-muted-foreground">Snapshots</dt>
              {run.snapshotIds.map((id, i) => (
                <dd key={i}>{id}</dd>
              ))}
            </div>
          )}
          {run.releaseId && (
            <div>
              <dt className="text-muted-foreground">Release</dt>
              <dd>{run.releaseId}</dd>
            </div>
          )}
          {run.healthyAt && (
            <div>
              <dt className="text-muted-foreground">Health verified</dt>
              <dd>
                <ProfileTimestamp value={run.healthyAt} />
              </dd>
            </div>
          )}
        </dl>
      </details>
    </div>
  );
}
