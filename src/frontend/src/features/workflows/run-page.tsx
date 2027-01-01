import { useContext, useState } from 'react';
import { useSearchParams, useNavigate } from 'react-router';
import { Play } from 'lucide-react';
import { Button } from '@/components/ui/button';
import Loader from '@/components/ui/loader';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import RunSheet from './run-sheet';
import { Sheet, SheetContent, SheetTitle, SheetDescription } from '@/components/ui/sheet';
import { Operations } from '@/lib/operations';
import type { StartWorkflowInput } from '@/api/generated/api.types';
import { WorkflowGraph } from './graph';

import { WorkflowAlerts, useWorkflowAlerts } from './alerts';
import { useSettings, StackFields } from './settings';
import { useWorkflowHistory } from './hooks/useWorkflowRunsGroup';

import { useWorkflowTargets } from './targets';

export function LinkedRun({ id }: { id: string }) {
  const [params, setParams] = useSearchParams();
  const inspect = useContext(Operations)?.inspectWorkflow;
  const line = Number(params.get('line'));
  const close = () => {
    const next = new URLSearchParams(params);
    for (const key of ['run', 'step', 'line']) next.delete(key);
    setParams(next, { replace: true });
  };
  const { history, run } = useWorkflowHistory(id);
  if (history.isError || !run)
    return (
      <Sheet
        open
        onOpenChange={(open) => {
          if (!open) close();
        }}>
        <SheetContent side="top" className="mx-auto w-300 max-w-full rounded-b-md p-4">
          <SheetTitle>Workflow run</SheetTitle>
          <SheetDescription>
            {history.isPending ? 'Loading run…' : 'This run is unavailable or you no longer have access.'}
          </SheetDescription>
          {history.isError && (
            <ResourceReadError error={history.error} refetch={history.refetch} isFetching={history.isFetching} />
          )}
        </SheetContent>
      </Sheet>
    );
  return (
    <RunSheet
      run={run}
      close={close}
      linkedStep={Number(params.get('step')) - 1}
      line={Number.isSafeInteger(line) && line > 0 ? line : undefined}
      minimize={
        inspect
          ? () => {
              inspect(run.id, true);
              close();
            }
          : undefined
      }
    />
  );
}

export function QuickRun() {
  const navigate = useNavigate();
  const activity = useWorkflowHistory(null);
  const { history } = activity;
  const targets = useWorkflowTargets(true, true);
  const { failed, pending } = targets;
  const [settings, configure] = useState<Omit<StartWorkflowInput, 'requestId'>>({});
  const details = useSettings(settings, targets, activity, { reviewed: settings, needsStack: true });
  const { input, stack, policy, issue, busy, refreshing, starting, startRun } = details;
  const alerts = useWorkflowAlerts(input, true);
  const ready = details.ready && alerts.ready;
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
        <h2 className="truncate font-semibold">Back up and deploy</h2>
        <Button size="sm" variant="outline" disabled={busy} onClick={() => navigate('/workflows')}>
          Back to workflows
        </Button>
      </header>
      {failed ? (
        <ResourceReadError error={failed.error} refetch={failed.refetch} isFetching={failed.isFetching} />
      ) : pending ? (
        <Loader />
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
