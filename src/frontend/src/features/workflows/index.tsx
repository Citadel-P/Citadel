import { WorkflowAlerts, WorkflowAlertResult, useWorkflowAlerts } from './alerts';
import { useState } from 'react';
import { useSearchParams } from 'react-router';
import { useRuns } from './runs';
import { useWorkflowTargets } from './targets';
import { Play } from 'lucide-react';
import type { StartWorkflowInput, WorkflowRunView } from '@/api/generated/api.types';
import { SelectField } from '@/components/custom/common';
import { ResourceReadError } from '@/components/custom/resource-read-error';
import { StateBadge } from '@/components/custom/state-badge';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import { Button } from '@/components/ui/button';
import Loader from '@/components/ui/loader';

import { useRead, useMutate } from '@/lib/hooks';
import { CitadelIcons } from '@/lib/icons';
import { cn, randomUuid } from '@/lib/utils';
import type { RegularResourceComponents } from '@/pages/types';
import { WorkflowGraph } from './graph';

export const WorkflowComponents: RegularResourceComponents = {
  Icon: CitadelIcons.Workflow,
  header: {
    subtitle: 'Run a backup before deploying a Stack and verify its health.',
    variant: 'plain',
    showAdd: false,
    showSearch: false,
    joined: false,
  },
  showTaskSheet: false,
  Content: Workflows,
};

function blank(): StartWorkflowInput {
  return {
    requestId: randomUuid(),
    stackId: '',
    backupPolicyId: '',
    stackVersion: 0,
    backupPolicyVersion: 0,
  };
}

const option = ({ id, name }: { id: string; name: string }) => ({ value: id, label: name });
export function Workflows() {
  const { history, accepted } = useRuns();
  const { stackList, policyList, failed, pending, refreshTargets } = useWorkflowTargets();
  const [params, setParams] = useSearchParams();
  const [input, configure] = useState(blank);
  const selected = params.get('run');
  const alerts = useWorkflowAlerts(input, !selected);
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
  const coverage = useRead(
    'getStackBackupSourcePreview',
    { stackId: input.stackId },
    { enabled: !selected && !!input.stackId, cacheRevision: String(input.stackVersion), staleTime: 0 },
  );
  const preview = coverage.data?.data;
  const start = useMutate('startWorkflow', {
    retry: false,
    onSuccess: ({ data }) => {
      setParams({ run: data.id });
      configure(blank());
      return accepted(data);
    },
  });
  const cancel = useMutate('cancelWorkflow', { retry: false, onSuccess: ({ data }) => accepted(data) });
  if (history.isPending) return <Loader />;
  const target = run ?? input;
  const stack = stackList.find((s) => s.id === target.stackId);
  const policy = policyList.find((p) => p.id === target.backupPolicyId);
  const changed =
    (!!input.stackId && stack?.rowVersion !== input.stackVersion) ||
    (!!input.backupPolicyId && policy?.rowVersion !== input.backupPolicyVersion);
  const candidates = stackList.filter(
    (s) =>
      s.capabilities?.canApply &&
      s.stackSource === 'WebEditor' &&
      s.platformType === 'Docker' &&
      s.hasApplied &&
      !s.imported,
  );
  const matching = policyList.filter(
    (p) =>
      p.capabilities?.canExecute &&
      p.enabled &&
      !p.archivedAt &&
      p.source.$type === 'Stack' &&
      p.source.stackId === stack?.id,
  );
  const issue = changed
    ? 'The Stack or backup policy changed. Refresh settings and review your selection.'
    : !candidates.length
      ? 'You need Apply access to a deployed Standalone Web Editor Stack.'
      : !stack
        ? undefined
        : stack.controlState !== 'Idle' || stack.status !== 'Healthy'
          ? 'Choose an idle, running Stack.'
          : stack.probeHealth.status !== 'Healthy' ||
              !stack.probeHealth.coverageComplete ||
              stack.probeHealth.membersTruncated
            ? 'Configure health checks for every container and wait for complete, healthy coverage.'
            : !matching.length
              ? 'Enable a backup policy for this Stack and check your Execute access.'
              : runs.some((r) => r.stackId === stack.id && r.status === 'Running')
                ? 'A workflow is already running on this Stack.'
                : undefined;
  const ready =
    !issue &&
    alerts.ready &&
    !history.isError &&
    coverage.isSuccess &&
    !coverage.isFetching &&
    !!preview?.volumes.length &&
    !preview.warnings?.length &&
    candidates.some((s) => s.id === input.stackId) &&
    matching.some((p) => p.id === input.backupPolicyId && p.controlState === 'Idle');
  const change = (patch: Partial<StartWorkflowInput>) => configure({ ...input, ...patch, requestId: randomUuid() });
  return (
    <div className="space-y-4">
      <section className="overflow-hidden rounded-lg border">
        <header className="flex items-center justify-between gap-3 border-b px-4 py-3">
          <h2 className="font-semibold">Back up and deploy</h2>
          {selected && (
            <Button
              variant="outline"
              size="sm"
              onClick={() => {
                configure(blank());
                setParams({});
                void refreshTargets();
              }}>
              New run
            </Button>
          )}
        </header>
        {selected && !run ? (
          exact.isPending ? (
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
        ) : (
          <div className="grid md:grid-cols-2">
            <div className="flex items-center bg-muted/30 p-5 md:border-r">
              <WorkflowGraph
                run={run}
                labels={{
                  Start: run ? 'Started manually' : 'Run once',
                  Backup: policy?.name ?? run?.backupPolicyId ?? 'Choose a policy',
                  Deploy: stack?.name ?? run?.stackId ?? 'Choose a Stack',
                  Health: run?.healthyAt ? 'Fresh checks verified' : 'All deployed containers · 5 min timeout',
                }}
              />
            </div>
            {run ? (
              <RunDetails run={run} cancel={() => cancel.mutate({ id: run.id })} pending={cancel.isPending} />
            ) : (
              <form
                className="flex flex-col gap-4 p-5 text-sm"
                onSubmit={(event) => {
                  event.preventDefault();
                  if (ready && !start.isPending) start.mutate({ data: input });
                }}>
                <fieldset disabled={start.isPending} className="min-w-0 space-y-4">
                  <legend className="font-medium">Run settings</legend>
                  <div className="space-y-1.5">
                    Stack
                    <SelectField
                      aria-label="Stack"
                      value={input.stackId}
                      placeholder="Choose a Stack"
                      selectableLabel={false}
                      allLabel="Standalone · Web Editor"
                      options={candidates.map((s) => ({
                        ...option(s),
                        label: [s.name, s.platformName].filter(Boolean).join(' · '),
                        icon: CitadelIcons.Stack,
                      }))}
                      onChange={(stackId) =>
                        change({
                          stackId,
                          stackVersion: candidates.find((s) => s.id === stackId)?.rowVersion ?? 0,
                          backupPolicyId: '',
                          backupPolicyVersion: 0,
                        })
                      }
                    />
                  </div>
                  <div className="space-y-1.5">
                    Backup policy
                    <SelectField
                      aria-label="Backup policy"
                      value={input.backupPolicyId}
                      placeholder="Choose a policy"
                      disabled={!matching.length}
                      selectableLabel={false}
                      allLabel="Enabled policies for this Stack"
                      options={matching.map((p) => ({ ...option(p), icon: CitadelIcons.BackupPolicy }))}
                      onChange={(backupPolicyId) =>
                        change({
                          backupPolicyId,
                          backupPolicyVersion: matching.find((p) => p.id === backupPolicyId)?.rowVersion ?? 0,
                        })
                      }
                    />
                    {matching.some((p) => p.id === input.backupPolicyId && p.controlState !== 'Idle') && (
                      <p role="status">Wait for this policy to finish its current run.</p>
                    )}
                  </div>
                  {input.stackId && (
                    <div className="space-y-1 text-xs text-muted-foreground" aria-live="polite">
                      {coverage.isFetching ? (
                        'Checking storage…'
                      ) : coverage.isError ? (
                        <ResourceReadError error={coverage.error} refetch={coverage.refetch} />
                      ) : (
                        preview && (
                          <>
                            <p className="break-all">
                              {preview.volumes.length
                                ? 'Storage to back up · ' + preview.volumes.map((v) => v.name).join(', ')
                                : 'No supported storage found.'}
                            </p>
                            {preview.warnings?.map((w) => (
                              <p key={w}>{w}</p>
                            ))}
                          </>
                        )
                      )}
                    </div>
                  )}
                  <WorkflowAlerts alerts={alerts} change={change} />
                </fieldset>
                <p role="status" className="text-sm text-muted-foreground">
                  {issue ??
                    'Applies the saved Stack after backup. Live file backups may be inconsistent. There is no automatic rollback.'}
                </p>
                <div className="mt-auto flex flex-wrap gap-2">
                  <Button type="submit" disabled={!ready || start.isPending}>
                    <Play /> {start.isPending ? 'Starting…' : 'Run workflow'}
                  </Button>
                  <Button
                    type="button"
                    variant="ghost"
                    disabled={start.isPending}
                    onClick={() => {
                      configure(blank());
                      start.reset();
                      void refreshTargets();
                    }}>
                    Refresh settings
                  </Button>
                </div>
              </form>
            )}
          </div>
        )}
      </section>
      <section className="rounded-lg border">
        <h2 className="px-4 py-3 font-medium">Your recent runs</h2>
        {history.isError && (
          <ResourceReadError error={history.error} refetch={history.refetch} isFetching={history.isFetching} />
        )}
        {!history.isError && !runs.length && (
          <p className="border-t p-4 text-sm text-muted-foreground">Runs will appear here when you start a workflow.</p>
        )}
        {runs.map((r) => (
          <button
            type="button"
            key={r.id}
            disabled={start.isPending}
            aria-pressed={selected === r.id}
            className={cn(
              'flex w-full flex-wrap items-center gap-3 border-t px-4 py-3 text-left text-sm hover:bg-muted',
              selected === r.id && 'bg-muted',
            )}
            onClick={() => setParams({ run: r.id })}>
            <CitadelIcons.Stack className="size-4" />
            <span className="mr-auto">{stackList.find((s) => s.id === r.stackId)?.name ?? r.stackId}</span>
            <StateBadge kind="run" value={r.status} tone={r.status === 'Unconfirmed' ? 'warning' : undefined} />
            <ProfileTimestamp value={r.startedAt} />
          </button>
        ))}
      </section>
    </div>
  );
}

function RunDetails({ run, cancel, pending }: { run: WorkflowRunView; cancel: () => void; pending: boolean }) {
  return (
    <div className="space-y-4 p-5 text-sm">
      <div className="flex items-center justify-between gap-2">
        <h3 className="font-medium">Run details</h3>
        <StateBadge kind="run" value={run.status} tone={run.status === 'Unconfirmed' ? 'warning' : undefined} />
      </div>
      <p>
        Started <ProfileTimestamp value={run.startedAt} />
      </p>
      {run.reason && <p role="status">{run.reason}</p>}
      <WorkflowAlertResult run={run} />
      <dl className="space-y-2 break-all">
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
      {run.status === 'Running' && (
        <>
          <p className="text-muted-foreground">
            Cancellation skips remaining steps. A deployment already in progress may finish.
          </p>
          <Button variant="outline" disabled={pending || run.cancelRequested} onClick={cancel}>
            {run.cancelRequested ? 'Cancellation requested' : 'Cancel run'}
          </Button>
        </>
      )}
    </div>
  );
}
