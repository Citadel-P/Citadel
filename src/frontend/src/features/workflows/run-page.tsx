import { useState } from 'react';
import { useSearchParams, useNavigate } from 'react-router';
import { Play } from 'lucide-react';
import { Button } from '@/components/ui/button';
import Loader from '@/components/ui/loader';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { useMutate } from '@/lib/hooks';
import { canShowCachedResource } from '@/lib/request-error';
import { randomUuid } from '@/lib/utils';
import type { StartWorkflowInput } from '@/api/generated/api.types';
import { WorkflowGraph } from './graph';
import { useDefinition } from './definitions';
import { WorkflowAlerts, useWorkflowAlerts } from './alerts';
import { useSettings, StackFields } from './settings';
import { RecentRuns, useStackNames, useWorkflowHistory, RunDetails } from './runs';
import { useWorkflowTargets, useNodeTargets } from './targets';
import { RunSteps } from './steps';

function blank(): StartWorkflowInput {
  return {
    requestId: randomUuid(),
    stackId: '',
    backupPolicyId: '',
    stackVersion: 0,
    backupPolicyVersion: 0,
  };
}

export function WorkflowRunPage() {
  const [params, setParams] = useSearchParams();
  const navigate = useNavigate();
  const selected = params.get('run');
  const activity = useWorkflowHistory(selected);
  const { history, accepted, runs, exact, run } = activity;
  const targets = useWorkflowTargets(
    !selected || !!run?.stackId || runs.some((r) => r.stackId),
    !selected || !!run?.stackId,
  );
  const { stackList, failed, pending, refreshTargets } = targets;
  const stacksById = useStackNames(stackList);
  const [settings, configure] = useState(blank);
  const input = settings;
  const [refreshing, setRefreshing] = useState(false);
  const alerts = useWorkflowAlerts(input, !selected);
  const nodeTargets = useNodeTargets(run?.definition?.nodes ?? []);
  const changed = !!(
    (input.stackId && stackList.find((s) => s.id === input.stackId)?.rowVersion !== input.stackVersion) ||
    (input.backupPolicyId &&
      targets.policyList.find((p) => p.id === input.backupPolicyId)?.rowVersion !== input.backupPolicyVersion)
  );
  const details = useSettings(input, targets, activity, false, true, changed, selected);
  const { stack, policy, candidates, matching, issue } = details;
  const ready = details.ready && alerts.ready;
  const labels = {
    targets: nodeTargets,
    stack: stack?.name ?? run?.stackId ?? 'Choose a Stack',
    policy: policy?.name ?? run?.backupPolicyId ?? 'Choose a policy',
  };
  const definition = useDefinition(run?.definition?.id);
  const savedRun = !definition.isError && definition.data?.data;
  const start = useMutate('startWorkflow', {
    retry: false,
    onSuccess: ({ data }) => accepted(data, true),
  });
  // Persist the accepted run even if the user left. Navigate only while the
  // request still belongs to this editor.
  const startRun = () => start.mutate({ data: input }, { onSuccess: ({ data }) => setParams({ run: data.id }) });
  const cancel = useMutate('cancelWorkflow', { retry: false, onSuccess: ({ data }) => accepted(data, false) });

  if (history.isPending) return <Loader />;
  const change = (patch: Partial<StartWorkflowInput>) => configure({ ...settings, ...patch, requestId: randomUuid() });
  function chooseBackup(stackId: string, backupPolicyId = '') {
    change({
      ...(!backupPolicyId && {
        stackId,
        stackVersion: candidates.find((s) => s.id === stackId)?.rowVersion ?? 0,
      }),
      backupPolicyId,
      backupPolicyVersion: matching.find((p) => p.id === backupPolicyId)?.rowVersion ?? 0,
    });
  }

  const busy = start.isPending || refreshing;
  const refresh = (
    <Button
      type="button"
      variant="ghost"
      disabled={busy}
      onClick={async () => {
        setRefreshing(true);
        try {
          const [stacks, policies] = await refreshTargets();
          if (!stacks.isSuccess || !policies.isSuccess) return;
          const stackVersion = stacks.data.data.stacks.find((s) => s.id === input.stackId)?.rowVersion ?? 0;
          const backupPolicyVersion =
            policies.data.data.policies.find((p) => p.id === input.backupPolicyId)?.rowVersion ?? 0;
          // A refresh of unchanged settings is still the same request, including
          // after an ambiguous response. Only a different target needs a new ID.
          if (
            input.stackId === settings.stackId &&
            input.backupPolicyId === settings.backupPolicyId &&
            stackVersion === settings.stackVersion &&
            backupPolicyVersion === settings.backupPolicyVersion
          )
            return;
          start.reset();
          change({
            stackId: input.stackId,
            backupPolicyId: input.backupPolicyId,
            stackVersion,
            backupPolicyVersion,
          });
        } finally {
          setRefreshing(false);
        }
      }}>
      {refreshing ? 'Refreshing…' : 'Refresh settings'}
    </Button>
  );
  return (
    <div className="space-y-4">
      <section className="overflow-hidden rounded-lg border">
        <header className="flex items-center justify-between gap-3 border-b px-4 py-3">
          <h2 className="truncate font-semibold">{run?.definition?.name ?? 'Back up and deploy'}</h2>
          <Button
            size="sm"
            variant="outline"
            disabled={busy}
            onClick={() => navigate(savedRun ? '/workflows/edit/' + savedRun.id + '/#runs' : '/workflows')}>
            {savedRun ? 'Back to workflow' : 'Back to workflows'}
          </Button>
        </header>
        {selected && !run ? (
          !canShowCachedResource(history.error) ? (
            <p className="p-4 text-sm text-muted-foreground">Retry loading your recent runs below to view this run.</p>
          ) : exact.isPending ? (
            <Loader />
          ) : exact.isError ? (
            <ResourceReadError error={exact.error} refetch={exact.refetch} isFetching={exact.isFetching} />
          ) : (
            <p className="p-4 text-sm text-muted-foreground">This run is unavailable or you no longer have access.</p>
          )
        ) : !run && failed ? (
          <ResourceReadError error={failed.error} refetch={failed.refetch} isFetching={failed.isFetching} />
        ) : !run && pending ? (
          <Loader />
        ) : run ? (
          <>
            <RunDetails run={run} cancel={() => cancel.mutate({ id: run.id })} pending={cancel.isPending} />
            <RunSteps run={run} labels={labels} />
          </>
        ) : (
          <div className="grid md:grid-cols-2">
            <div className="flex min-w-0 items-center bg-muted/30 p-5 md:border-r">
              <WorkflowGraph
                labels={{
                  Start: 'Run once',
                  Backup: policy?.name ?? 'Choose a policy',
                  Deploy: stack?.name ?? 'Choose a Stack',
                  Health: 'All deployed containers · 5 min timeout',
                }}
              />
            </div>
            <form
              className="flex flex-col gap-4 p-5 text-sm"
              onSubmit={(e) => {
                e.preventDefault();
                if (ready && !busy) startRun();
              }}>
              <fieldset disabled={busy} className="min-w-0 space-y-4">
                <legend className="font-medium">Run settings</legend>
                <StackFields input={input} targets={targets} settings={details} chooseBackup={chooseBackup} />
                <WorkflowAlerts alerts={alerts} change={change} />
              </fieldset>
              <p role="status" className="text-sm text-muted-foreground">
                {issue ??
                  'Applies the saved Stack after backup. Live file backups may be inconsistent. There is no automatic rollback.'}
              </p>
              <div className="mt-auto flex flex-wrap gap-2">
                <Button type="submit" disabled={!ready || busy}>
                  <Play />
                  {start.isPending ? 'Starting…' : 'Run workflow'}
                </Button>
                {refresh}
              </div>
            </form>
          </div>
        )}
      </section>
      <RecentRuns runs={runs} history={history} stacks={stacksById} selected={selected} />
    </div>
  );
}
