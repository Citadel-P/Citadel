import { useState } from 'react';
import { useSearchParams, useNavigate } from 'react-router';
import { Play } from 'lucide-react';
import { Button } from '@/components/ui/button';
import Loader from '@/components/ui/loader';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { useMutate } from '@/lib/hooks';
import type { StartWorkflowInput } from '@/api/generated/api.types';
import { WorkflowGraph } from './graph';
import { useDefinition } from './definitions';
import { WorkflowAlerts, useWorkflowAlerts } from './alerts';
import { useSettings, StackFields } from './settings';
import { useWorkflowHistory } from './hooks/useWorkflowRunsGroup';
import { RunDetails } from './runs';
import { useWorkflowTargets, useNodeTargets } from './targets';
import { RunSteps } from './steps';

export function WorkflowRunPage() {
  const [params] = useSearchParams();
  const navigate = useNavigate();
  const selected = params.get('run');
  const activity = useWorkflowHistory(selected);
  const { history, accepted, run } = activity;
  const needsStack = !selected || !!run?.stackId;
  const targets = useWorkflowTargets(needsStack, needsStack);
  const { failed, pending } = targets;
  const [settings, configure] = useState<Omit<StartWorkflowInput, 'requestId'>>({});
  const details = useSettings(settings, targets, activity, { reviewed: settings, needsStack: true, selected });
  const { input, stack, policy, issue, busy, refreshing, starting, startRun } = details;
  const alerts = useWorkflowAlerts(input, !selected);
  const nodeTargets = useNodeTargets(run?.definition?.nodes ?? []);
  const ready = details.ready && alerts.ready;
  const labels = {
    targets: nodeTargets,
    stack: stack?.name ?? run?.stackId ?? 'Choose a Stack',
    policy: policy?.name ?? run?.backupPolicyId ?? 'Choose a policy',
  };
  const definition = useDefinition(run?.definition?.id);
  const savedRun = !definition.isError && definition.data?.data;
  const cancel = useMutate('cancelWorkflow', { retry: false, onSuccess: ({ data }) => accepted(data, false) });

  if (history.isPending) return <Loader />;
  if (history.isError)
    return <ResourceReadError error={history.error} refetch={history.refetch} isFetching={history.isFetching} />;
  function change(patch: Partial<typeof settings>) {
    details.resetStart();
    configure({ ...settings, ...patch });
  }
  function chooseBackup(stackId: string, policyId = '') {
    change(details.review(stackId, policyId));
  }
  async function refresh() {
    const next = await details.refresh();
    if (next) configure({ ...settings, ...next });
  }
  return (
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
        <p className="p-4 text-sm text-muted-foreground">This run is unavailable or you no longer have access.</p>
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
              <StackFields settings={details} chooseBackup={chooseBackup} />
              <WorkflowAlerts alerts={alerts} change={change} />
            </fieldset>
            <p role="status" className="text-sm text-muted-foreground">
              {issue ??
                'Applies the saved Stack after backup. Live file backups may be inconsistent. There is no automatic rollback.'}
            </p>
            <div className="mt-auto flex flex-wrap gap-2">
              <Button type="submit" disabled={!ready || busy}>
                <Play />
                {starting ? 'Starting…' : 'Run workflow'}
              </Button>
              <Button type="button" variant="ghost" disabled={busy} onClick={refresh}>
                {refreshing ? 'Refreshing…' : 'Refresh settings'}
              </Button>
            </div>
          </form>
        </div>
      )}
    </section>
  );
}
