import { WorkflowAlerts, WorkflowAlertResult, useWorkflowAlerts } from './alerts';
import { useRef, useState } from 'react';
import { useDraftUnloadWarning } from '@/lib/form-drafts';
import { ConfirmDialog } from '@/components/custom/confirm-delete-dialog';
import { useSearchParams, useBlocker } from 'react-router';
import { useRuns } from './runs';
import { useWorkflowTargets, useNodeTargets } from './targets';
import { Canvas } from './canvas';
import { SavedWorkflows, useDefinitions, useCommitDefinition } from './definitions';
import { defaultNodes, graphIssue, type Node } from './nodes';
import { Input } from '@/components/ui/input';
import type { WorkflowDefinitionView } from '@/api/generated/api.types';
import { Play, Save } from 'lucide-react';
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
    subtitle: 'Build repeatable steps around a Stack backup and follow each run.',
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
  const targets = useWorkflowTargets();
  const definitions = useDefinitions();
  const [params, setParams] = useSearchParams();
  const key = params.has('run') ? null : (params.get('workflow') ?? params.get('copy'));
  const source = definitions.data?.data.find((d) => d.id === key);
  if (key && key !== 'new') {
    if (definitions.isPending || targets.pending) return <Loader />;
    if (definitions.isError && !source)
      return <ResourceReadError error={definitions.error} refetch={definitions.refetch} />;
    if (!source)
      return (
        <div className="p-4 text-sm">
          Workflow unavailable.{' '}
          <Button variant="link" onClick={() => setParams({})}>
            Back to workflows
          </Button>
        </div>
      );
  }
  return (
    <WorkflowContent
      key={params.toString()}
      definitions={definitions}
      targets={targets}
      source={source}
      editing={!!key}
      copying={params.has('copy')}
    />
  );
}

function WorkflowContent({
  targets,
  definitions,
  source,
  editing,
  copying,
}: {
  targets: ReturnType<typeof useWorkflowTargets>;
  definitions: ReturnType<typeof useDefinitions>;
  source?: WorkflowDefinitionView;
  editing: boolean;
  copying: boolean;
}) {
  const { history, accepted } = useRuns();
  const { stackList, policyList, failed, pending, refreshTargets } = targets;
  const [params, setParams] = useSearchParams();
  const [base] = useState(source);
  const [id] = useState(() => (!copying && base ? base.id : randomUuid()));
  const [name, setName] = useState(() => (base ? (copying ? base.name.slice(0, 73) + ' (copy)' : base.name) : ''));
  const [nodes, setNodes] = useState<Node[]>(base?.nodes ?? defaultNodes);
  const [input, configure] = useState<StartWorkflowInput>(() =>
    base
      ? {
          requestId: randomUuid(),
          stackId: base.stackId,
          backupPolicyId: base.backupPolicyId,
          stackVersion: stackList.find((s) => s.id === base.stackId)?.rowVersion ?? 0,
          backupPolicyVersion: policyList.find((p) => p.id === base.backupPolicyId)?.rowVersion ?? 0,
          successRuleId: base.successRuleId,
          failureRuleId: base.failureRuleId,
          cancellationRuleId: base.cancellationRuleId,
          unconfirmedRuleId: base.unconfirmedRuleId,
          workflow: copying ? undefined : { id: base.id, version: base.version },
        }
      : blank(),
  );
  // Only edits to the saved settings count as changes. Refreshing a
  // target version or opening an unedited duplicate can be discarded safely.
  const [initial] = useState({ name, nodes, input });
  const modified =
    editing &&
    (initial.name !== name ||
      JSON.stringify(initial.nodes) !== JSON.stringify(nodes) ||
      initial.input.stackId !== input.stackId ||
      initial.input.backupPolicyId !== input.backupPolicyId ||
      (initial.input.successRuleId ?? null) !== (input.successRuleId ?? null) ||
      (initial.input.failureRuleId ?? null) !== (input.failureRuleId ?? null) ||
      (initial.input.cancellationRuleId ?? null) !== (input.cancellationRuleId ?? null) ||
      (initial.input.unconfirmedRuleId ?? null) !== (input.unconfirmedRuleId ?? null));
  const dirty = !input.workflow || modified;
  const leaving = useRef(false);
  const stale = !copying && source?.version !== base?.version;
  const commit = useCommitDefinition();
  const save = useMutate('saveWorkflowDefinition', {
    retry: false,
    onSuccess: async ({ data }) => {
      await commit(data);
      leaving.current = true;
      setParams({ workflow: data.id, revision: String(data.version) }, { replace: true });
    },
  });
  const blocker = useBlocker(() => !leaving.current && (modified || save.isPending));
  useDraftUnloadWarning(modified || save.isPending);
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
  const savedRun = run?.definition && definitions.data?.data.find((d) => d.id === run.definition?.id);
  const nodeTargets = useNodeTargets(run?.definition?.nodes ?? nodes);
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
  const unavailable =
    input.stackId && !candidates.some((s) => s.id === input.stackId)
      ? 'The selected Stack is unavailable. Choose a different Stack.'
      : input.backupPolicyId && !matching.some((p) => p.id === input.backupPolicyId)
        ? 'The selected policy is unavailable. Choose an enabled backup policy for this Stack.'
        : undefined;
  const issue =
    unavailable ??
    (changed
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
                  : undefined);
  const problem = editing
    ? definitions.isError
      ? 'Refresh the workflow list before saving or running.'
      : (graphIssue(nodes) ?? nodeTargets.issue)
    : undefined;
  const ready =
    !problem &&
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

  const busy = start.isPending || save.isPending;
  const canSave =
    !busy &&
    !stale &&
    !problem &&
    !!name.trim() &&
    alerts.ready &&
    candidates.some((s) => s.id === input.stackId) &&
    matching.some((p) => p.id === input.backupPolicyId);
  function saveWorkflow() {
    save.mutate({
      data: {
        id,
        version: copying ? 0 : (base?.version ?? 0),
        name,
        nodes,
        stackId: input.stackId,
        backupPolicyId: input.backupPolicyId,
        successRuleId: input.successRuleId,
        failureRuleId: input.failureRuleId,
        cancellationRuleId: input.cancellationRuleId,
        unconfirmedRuleId: input.unconfirmedRuleId,
      },
    });
  }
  return (
    <div className="space-y-4">
      {blocker.state === 'blocked' && (
        <ConfirmDialog
          open
          title="Discard workflow changes?"
          description="Your edits have not been saved."
          confirmLabel="Discard"
          isPending={save.isPending}
          onOpenChange={(open) => {
            if (!open) blocker.reset();
          }}
          onConfirm={() => blocker.proceed()}
        />
      )}
      {!selected && !editing && <SavedWorkflows read={definitions} stacks={stackList} />}
      <section className="overflow-hidden rounded-lg border">
        <header className="flex items-center justify-between gap-3 border-b px-4 py-3">
          <h2 className="truncate font-semibold">
            {run?.definition?.name ??
              (editing ? (!copying && base ? base.name : 'New workflow') : 'Back up and deploy')}
          </h2>
          {editing && (
            <Button size="sm" variant="outline" disabled={busy} onClick={() => setParams({})}>
              Back to workflows
            </Button>
          )}
          {selected && (
            <Button
              variant="outline"
              size="sm"
              onClick={() => {
                setParams(savedRun ? { workflow: savedRun.id } : {});
                void refreshTargets();
              }}>
              {savedRun ? 'Back to workflow' : run?.definition ? 'Back to workflows' : 'New run'}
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
            <div className="flex min-w-0 items-center bg-muted/30 p-5 md:border-r">
              {editing || run?.definition ? (
                <fieldset className="w-full min-w-0" disabled={busy}>
                  <Canvas
                    targets={nodeTargets}
                    nodes={run?.definition?.nodes ?? nodes}
                    update={run ? undefined : setNodes}
                    stack={stack?.name ?? run?.stackId ?? 'Choose a Stack'}
                    policy={policy?.name ?? run?.backupPolicyId ?? 'Choose a policy'}
                    run={run}
                  />
                </fieldset>
              ) : (
                <WorkflowGraph
                  run={run}
                  labels={{
                    Start: run ? 'Started manually' : 'Run once',
                    Backup: policy?.name ?? run?.backupPolicyId ?? 'Choose a policy',
                    Deploy: stack?.name ?? run?.stackId ?? 'Choose a Stack',
                    Health: run?.healthyAt ? 'Fresh checks verified' : 'All deployed containers · 5 min timeout',
                  }}
                />
              )}
            </div>
            {run ? (
              <RunDetails run={run} cancel={() => cancel.mutate({ id: run.id })} pending={cancel.isPending} />
            ) : (
              <form
                className="flex flex-col gap-4 p-5 text-sm"
                onSubmit={(event) => {
                  event.preventDefault();
                  if (editing && dirty) {
                    if (canSave) saveWorkflow();
                    return;
                  }
                  // Enter in a name field may save changes, but only an
                  // explicit press on the run button may start operations.
                  if (!editing && ready && !busy && !stale) start.mutate({ data: input });
                }}>
                <fieldset disabled={busy} className="min-w-0 space-y-4">
                  <legend className="font-medium">{editing ? 'Workflow settings' : 'Run settings'}</legend>
                  {editing && (
                    <label htmlFor="workflow-name" className="block space-y-1.5">
                      <span>Name</span>
                      <Input
                        id="workflow-name"
                        placeholder="Nightly maintenance"
                        maxLength={80}
                        value={name}
                        onChange={(e) => setName(e.target.value)}
                      />
                    </label>
                  )}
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
                {editing && definitions.isError && (
                  <ResourceReadError
                    error={definitions.error}
                    refetch={definitions.refetch}
                    isFetching={definitions.isFetching}
                  />
                )}
                {editing && nodeTargets.failed && (
                  <ResourceReadError
                    error={nodeTargets.failed.error}
                    refetch={nodeTargets.failed.refetch}
                    isFetching={nodeTargets.failed.isFetching}
                  />
                )}
                <p role="status" className="text-sm text-muted-foreground">
                  {stale
                    ? 'This workflow changed elsewhere. Reopen it before saving or running.'
                    : (problem ??
                      issue ??
                      (editing
                        ? 'Steps run in order and stop on failure. Live file backups may be inconsistent. There is no automatic rollback.'
                        : 'Applies the saved Stack after backup. Live file backups may be inconsistent. There is no automatic rollback.'))}
                </p>
                <div className="mt-auto flex flex-wrap gap-2">
                  {editing && dirty ? (
                    <Button type="submit" disabled={!canSave}>
                      <Save />
                      {save.isPending ? 'Saving…' : 'Save workflow'}
                    </Button>
                  ) : (
                    <Button
                      type={editing ? 'button' : 'submit'}
                      onClick={editing ? () => start.mutate({ data: input }) : undefined}
                      disabled={!ready || busy || stale}>
                      <Play /> {start.isPending ? 'Starting…' : 'Run workflow'}
                    </Button>
                  )}
                  <Button
                    type="button"
                    variant="ghost"
                    disabled={busy}
                    onClick={async () => {
                      start.reset();
                      if (!editing) configure(blank());
                      const [stacks, policies] = await refreshTargets();
                      if (editing)
                        configure((previous) => ({
                          ...previous,
                          requestId: randomUuid(),
                          stackVersion:
                            stacks.data?.data.stacks.find((s) => s.id === previous.stackId)?.rowVersion ?? 0,
                          backupPolicyVersion:
                            policies.data?.data.policies.find((p) => p.id === previous.backupPolicyId)?.rowVersion ?? 0,
                        }));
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
            <span className="mr-auto">
              {r.definition && r.definition.name + ' · '}
              {stackList.find((s) => s.id === r.stackId)?.name ?? r.stackId}
            </span>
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
      {run.status === 'Running' && run.step === 'Delay' && run.resumeAt && (
        <p>
          Resumes <ProfileTimestamp value={run.resumeAt} />
        </p>
      )}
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
            Cancellation skips remaining steps. A running Script or deployment may finish.
          </p>
          <Button variant="outline" disabled={pending || run.cancelRequested} onClick={cancel}>
            {run.cancelRequested ? 'Cancellation requested' : 'Cancel run'}
          </Button>
        </>
      )}
    </div>
  );
}
