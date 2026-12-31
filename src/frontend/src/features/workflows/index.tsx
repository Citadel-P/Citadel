import { WorkflowAlerts, WorkflowAlertResult, useWorkflowAlerts } from './alerts';
import { lazy, Suspense, useRef, useState } from 'react';
import { useDraftUnloadWarning } from '@/lib/form-drafts';
import { ConfirmDialog } from '@/components/custom/confirm-delete-dialog';
import { useSearchParams, useBlocker } from 'react-router';
import { useWorkflowHistory } from './runs';
import { useWorkflowTargets, useNodeTargets } from './targets';
import { useDesigner } from './designer';
import { Inspector } from './inspector';
import { RunSteps } from './steps';
import { SavedWorkflows, useDefinitions, useCommitDefinition } from './definitions';
import { defaultNodes, stepIssues } from './nodes';
import { Input } from '@/components/ui/input';
import type { WorkflowDefinitionView } from '@/api/generated/api.types';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { CircleAlert, Play, Save } from 'lucide-react';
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

const Canvas = lazy(() => import('./canvas').then((m) => ({ default: m.Canvas })));

export const WorkflowComponents: RegularResourceComponents = {
  Icon: CitadelIcons.Workflow,
  header: {
    subtitle: 'Connect actions, run workflows and follow their progress.',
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
  const definitions = useDefinitions();
  const [params, setParams] = useSearchParams();
  const key = params.has('run') ? null : (params.get('workflow') ?? params.get('copy'));
  const source = definitions.data?.data.find((d) => d.id === key);
  if (key && key !== 'new') {
    if (definitions.isPending) return <Loader />;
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
    <WorkflowWorkspace
      key={params.toString()}
      definitions={definitions}
      source={source}
      editing={!!key}
      copying={params.has('copy')}
    />
  );
}

type WorkspaceProps = {
  definitions: ReturnType<typeof useDefinitions>;
  source?: WorkflowDefinitionView;
  editing: boolean;
  copying: boolean;
};

function WorkflowWorkspace(props: WorkspaceProps) {
  const [params] = useSearchParams();
  const [base] = useState(props.source);
  const quick = params.get('quick') === 'stack' && !props.editing && !params.has('run');
  const editor = useDesigner(
    base?.nodes ?? (props.editing && params.get('template') === 'stack' ? defaultNodes : []),
    base?.positions,
    base?.stackId && base.backupPolicyId ? { stackId: base.stackId, backupPolicyId: base.backupPolicyId } : undefined,
  );
  const needsStack = quick || editor.nodes.some((n) => n.kind === 'Backup');
  const activity = useWorkflowHistory(params.get('run'));
  const showStack = needsStack || !!activity.run?.stackId;
  const listStacks =
    !props.editing &&
    (activity.runs.some((r) => r.stackId) ||
      (!params.has('run') && props.definitions.data?.data.some((d) => d.stackId)));
  const targets = useWorkflowTargets(showStack || !!listStacks, showStack);
  // Capture the initial target versions once. Adding a backup later must not
  // unmount a partially connected draft while its catalogs are loading.
  if (base?.stackId && needsStack && targets.pending && !editor.modified) return <Loader />;
  return (
    <WorkflowContent
      {...props}
      base={base}
      activity={activity}
      targets={targets}
      editor={editor}
      needsStack={needsStack}
      quick={quick}
    />
  );
}

function WorkflowContent({
  activity,
  targets,
  definitions,
  source,
  editing,
  copying,
  base,
  editor,
  needsStack,
  quick,
}: WorkspaceProps & {
  activity: ReturnType<typeof useWorkflowHistory>;
  targets: ReturnType<typeof useWorkflowTargets>;
  base?: WorkflowDefinitionView;
  editor: ReturnType<typeof useDesigner>;
  needsStack: boolean;
  quick: boolean;
}) {
  const { history, accepted, runs, exact, run } = activity;
  const inspector = useRef<HTMLElement>(null);
  const { stackList, policyList, failed, pending, refreshTargets } = targets;
  const [params, setParams] = useSearchParams();
  const [id] = useState(() => (!copying && base ? base.id : randomUuid()));
  const [name, setName] = useState(() => (base ? (copying ? base.name.slice(0, 73) + ' (copy)' : base.name) : ''));
  const nodes = editor.nodes;
  const [settings, configure] = useState<StartWorkflowInput>(() =>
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
  // The graph owns the selected IDs, including Undo. Row versions belong
  // to the last reviewed selection and must never follow a different ID.
  const input: StartWorkflowInput = {
    ...settings,
    stackId: quick ? settings.stackId : editor.backup?.stackId,
    backupPolicyId: quick ? settings.backupPolicyId : editor.backup?.backupPolicyId,
    stackVersion: needsStack ? settings.stackVersion : undefined,
    backupPolicyVersion: needsStack ? settings.backupPolicyVersion : undefined,
  };
  // Only edits to the saved settings count as changes. Refreshing a
  // target version or opening an unedited duplicate can be discarded safely.
  const [initial] = useState({ name, input });
  const modified =
    editing &&
    (initial.name !== name ||
      editor.modified ||
      (initial.input.successRuleId ?? null) !== (input.successRuleId ?? null) ||
      (initial.input.failureRuleId ?? null) !== (input.failureRuleId ?? null) ||
      (initial.input.cancellationRuleId ?? null) !== (input.cancellationRuleId ?? null) ||
      (initial.input.unconfirmedRuleId ?? null) !== (input.unconfirmedRuleId ?? null));
  const dirty = !input.workflow || modified;
  const leaving = useRef(false);
  // A realtime update can arrive between saving and opening the response.
  const stale =
    !copying &&
    !!base &&
    (source?.version !== base.version || (params.has('revision') && params.get('revision') !== String(base.version)));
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
  const visibleRuns = editing ? runs.filter((r) => !copying && r.definition?.id === id) : runs;
  const savedRun = run?.definition && definitions.data?.data.find((d) => d.id === run.definition?.id);
  const nodeTargets = useNodeTargets(run?.definition?.nodes ?? nodes);
  const coverage = useRead(
    'getStackBackupSourcePreview',
    { stackId: input.stackId ?? '' },
    { enabled: !selected && !!input.stackId, cacheRevision: String(input.stackVersion), staleTime: 0 },
  );
  const preview = coverage.data?.data;
  const start = useMutate('startWorkflow', {
    retry: false,
    onSuccess: ({ data }) => {
      setParams({ run: data.id });
      return accepted(data);
    },
  });
  const cancel = useMutate('cancelWorkflow', { retry: false, onSuccess: ({ data }) => accepted(data) });
  if (history.isPending) return <Loader />;
  const target = run ?? input;
  const stack = stackList.find((s) => s.id === target.stackId);
  const policy = policyList.find((p) => p.id === target.backupPolicyId);
  const changed =
    (!!input.stackId && (input.stackId !== settings.stackId || stack?.rowVersion !== input.stackVersion)) ||
    (!!input.backupPolicyId &&
      (input.backupPolicyId !== settings.backupPolicyId || policy?.rowVersion !== input.backupPolicyVersion));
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
  function runIssue() {
    if (runs.some((r) => r.definition?.id === id && r.status === 'Running')) return 'This workflow is already running.';
    if (!needsStack) return;
    if (failed) return 'Open Back up to retry loading the Stack and backup policy.';
    if (pending) return 'Loading Stack and policy options…';
    if (unavailable) return unavailable;
    if (changed) return 'The Stack or backup policy changed. Refresh settings and review your selection.';
    if (!candidates.length) return 'You need Apply access to a deployed Standalone Web Editor Stack.';
    if (!stack) return editing ? 'Select Back up to choose a Stack and backup policy.' : undefined;
    if (stack.controlState !== 'Idle' || stack.status !== 'Healthy') return 'Choose an idle, running Stack.';
    if (
      stack.probeHealth.status !== 'Healthy' ||
      !stack.probeHealth.coverageComplete ||
      stack.probeHealth.membersTruncated
    )
      return 'Configure health checks for every container and wait for complete, healthy coverage.';
    if (!matching.length) return 'Enable a backup policy for this Stack and check your Execute access.';
    if (runs.some((r) => r.stackId === stack.id && r.status === 'Running'))
      return 'A workflow is already running on this Stack.';
    if (!editing) return;
    if (!policy) return 'Select Back up to choose a backup policy.';
    if (policy.controlState !== 'Idle') return 'Wait for this backup policy to finish its current run.';
    if (coverage.isFetching) return 'Checking storage…';
    if (!coverage.isSuccess || !preview?.volumes.length || preview.warnings?.length)
      return 'Select Back up and review the storage preview before running.';
  }
  const issue = runIssue();
  const errors = new Map<string, string>();
  if (editing) {
    const issues = stepIssues(nodes, (node) => {
      if (node.kind !== 'Backup') return nodeTargets.targetIssue(node);
      if (pending || failed) return;
      if (unavailable) return unavailable;
      if (!input.stackId) return 'Choose a Stack to back up.';
      if (!input.backupPolicyId) return 'Choose an enabled backup policy for this Stack.';
    });
    editor.actions.forEach((step, i) => {
      if (editor.detached.includes(step)) errors.set(step.id, 'Connect this path to Manual start or remove it.');
      else if (issues[i]) errors.set(step.id, issues[i]);
    });
  }
  const invalidStep =
    editor.detached.find((s) => !editor.steps.some((other) => other.next === s.id)) ??
    editor.ordered.find((s) => errors.has(s.id));
  const stepNumber = editor.ordered.findIndex((s) => s === invalidStep);
  const stepLabel = stepNumber > 0 ? 'Step ' + stepNumber : 'Detached step';
  const problem =
    editing &&
    ((definitions.isError && 'Refresh the workflow list before saving or running.') ||
      (!nodes.length && 'Add a backup, Script or Deployment.') ||
      (invalidStep && stepLabel + ' · ' + errors.get(invalidStep.id)) ||
      nodeTargets.issue ||
      (needsStack && failed && 'Open Back up to retry loading the Stack and backup policy.') ||
      (needsStack && pending && 'Loading Stack and policy options…') ||
      (!alerts.ready && (alerts.read.isFetching ? 'Checking alert rules…' : 'Review your selections under Alerts.')));
  const configured =
    !problem &&
    alerts.ready &&
    (!needsStack ||
      (!failed &&
        !pending &&
        candidates.some((s) => s.id === input.stackId) &&
        matching.some((p) => p.id === input.backupPolicyId)));
  const ready =
    configured &&
    !issue &&
    !history.isError &&
    (!needsStack ||
      (policy?.controlState === 'Idle' &&
        coverage.isSuccess &&
        !coverage.isFetching &&
        !!preview?.volumes.length &&
        !preview.warnings?.length));
  const change = (patch: Partial<StartWorkflowInput>) => configure({ ...settings, ...patch, requestId: randomUuid() });
  function chooseBackup(stackId: string, backupPolicyId = '') {
    if (editing) editor.setBackup({ stackId, backupPolicyId });
    change({
      ...(!backupPolicyId && {
        stackId,
        stackVersion: candidates.find((s) => s.id === stackId)?.rowVersion ?? 0,
      }),
      backupPolicyId,
      backupPolicyVersion: matching.find((p) => p.id === backupPolicyId)?.rowVersion ?? 0,
    });
  }

  const busy = start.isPending || save.isPending;
  const disabledReason = stale
    ? 'Open the latest version before saving or running.'
    : problem ||
      (dirty
        ? !name.trim()
          ? 'Enter a workflow name.'
          : undefined
        : issue || (history.isError ? 'Reload your recent runs before starting.' : undefined));
  function saveWorkflow() {
    save.mutate({
      data: {
        id,
        version: copying ? 0 : (base?.version ?? 0),
        name,
        nodes,
        positions: editor.positions,
        stackId: input.stackId,
        backupPolicyId: input.backupPolicyId,
        successRuleId: input.successRuleId,
        failureRuleId: input.failureRuleId,
        cancellationRuleId: input.cancellationRuleId,
        unconfirmedRuleId: input.unconfirmedRuleId,
      },
    });
  }
  const action = (
    <Button
      size="sm"
      type="button"
      disabled={busy || !!disabledReason || (dirty ? !configured : !ready)}
      aria-describedby={disabledReason ? 'workflow-action-reason' : undefined}
      onClick={() => (dirty ? saveWorkflow() : start.mutate({ data: input }))}>
      {dirty ? <Save /> : <Play />}
      {dirty ? (save.isPending ? 'Saving…' : 'Save workflow') : start.isPending ? 'Starting…' : 'Run workflow'}
    </Button>
  );
  const labels = {
    targets: nodeTargets,
    stack: stack?.name ?? run?.stackId ?? 'Choose a Stack',
    policy: policy?.name ?? run?.backupPolicyId ?? 'Choose a policy',
  };
  const refresh = (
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
            stackId: input.stackId,
            backupPolicyId: input.backupPolicyId,
            stackVersion: stacks.data?.data.stacks.find((s) => s.id === input.stackId)?.rowVersion ?? 0,
            backupPolicyVersion:
              policies.data?.data.policies.find((p) => p.id === input.backupPolicyId)?.rowVersion ?? 0,
          }));
      }}>
      Refresh settings
    </Button>
  );
  const stackFields = failed ? (
    <ResourceReadError error={failed.error} refetch={failed.refetch} isFetching={failed.isFetching} />
  ) : pending ? (
    <Loader />
  ) : (
    <>
      <div className="space-y-1.5">
        Stack
        <SelectField
          aria-label="Stack"
          value={input.stackId ?? ''}
          placeholder="Choose a Stack"
          selectableLabel={false}
          allLabel="Standalone · Web Editor"
          options={candidates.map((s) => ({
            ...option(s),
            label: [s.name, s.platformName].filter(Boolean).join(' · '),
            icon: CitadelIcons.Stack,
          }))}
          onChange={(stackId) => chooseBackup(stackId)}
        />
      </div>
      <div className="space-y-1.5">
        Backup policy
        <SelectField
          aria-label="Backup policy"
          value={input.backupPolicyId ?? ''}
          placeholder="Choose a policy"
          disabled={!matching.length}
          selectableLabel={false}
          allLabel="Enabled policies for this Stack"
          options={matching.map((p) => ({ ...option(p), icon: CitadelIcons.BackupPolicy }))}
          onChange={(backupPolicyId) => chooseBackup(input.stackId ?? '', backupPolicyId)}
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
    </>
  );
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
      {!selected && !editing && !quick && <SavedWorkflows runs={runs} read={definitions} stacks={stackList} />}
      {editing ? (
        <section className="overflow-hidden rounded-lg border text-sm">
          <header className="flex flex-wrap items-center gap-2 border-b px-3 py-2.5">
            <Button size="sm" variant="ghost" disabled={busy} onClick={() => setParams({})}>
              Back to workflows
            </Button>
            <div className="hidden h-5 border-l sm:block" />
            <Input
              aria-label="Name"
              placeholder="Workflow name"
              maxLength={80}
              className="h-8 w-56 max-w-full font-medium"
              disabled={busy}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
            <span className="text-xs text-muted-foreground">{nodes.length} / 32 steps</span>
            <div className="ml-auto flex items-center gap-2">
              {needsStack && changed && refresh}
              {invalidStep && !stale && (
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={busy}
                  className="text-destructive hover:text-destructive"
                  onClick={() => {
                    editor.select(invalidStep.id);
                    inspector.current?.focus();
                  }}>
                  <CircleAlert /> {stepNumber > 0 ? 'Review step ' + stepNumber : 'Review detached step'}
                </Button>
              )}
              <Tooltip>
                <TooltipTrigger asChild>
                  {/* Disabled buttons cannot receive keyboard focus for their explanation. */}
                  <span
                    tabIndex={disabledReason ? 0 : undefined}
                    className={cn(
                      'inline-flex rounded-md focus-visible:ring-2 focus-visible:ring-ring',
                      disabledReason && 'cursor-help',
                    )}
                    role={disabledReason ? 'group' : undefined}
                    aria-label={
                      disabledReason ? (dirty ? 'Save workflow unavailable' : 'Run workflow unavailable') : undefined
                    }>
                    {action}
                  </span>
                </TooltipTrigger>
                {disabledReason && <TooltipContent collisionPadding={12}>{disabledReason}</TooltipContent>}
              </Tooltip>
            </div>
          </header>
          <div inert={busy} className="flex min-h-[min(64vh,640px)] flex-col lg:flex-row">
            <Suspense fallback={<Loader />}>
              <Canvas editor={editor} labels={labels} errors={errors} />
            </Suspense>
            <aside
              ref={inspector}
              tabIndex={-1}
              aria-label="Step settings"
              className="min-w-0 space-y-4 border-t p-4 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring lg:w-72 lg:shrink-0 lg:border-l lg:border-t-0">
              <Inspector editor={editor} labels={labels} error={errors.get(editor.selected.id)}>
                {stackFields}
              </Inspector>
              <WorkflowAlerts alerts={alerts} change={change} />
              {definitions.isError && (
                <ResourceReadError
                  error={definitions.error}
                  refetch={definitions.refetch}
                  isFetching={definitions.isFetching}
                />
              )}
              {nodeTargets.failed && (
                <ResourceReadError
                  error={nodeTargets.failed.error}
                  refetch={nodeTargets.failed.refetch}
                  isFetching={nodeTargets.failed.isFetching}
                />
              )}
            </aside>
          </div>
          <footer
            id="workflow-action-reason"
            className={cn(
              'border-t bg-muted/20 px-4 py-2.5 text-xs text-muted-foreground',
              invalidStep && 'text-destructive',
            )}
            role="status">
            {stale && source ? (
              <>
                This workflow changed elsewhere. Reopen it before saving or running.{' '}
                <Button
                  variant="link"
                  size="sm"
                  className="h-auto p-0 text-xs"
                  disabled={busy}
                  onClick={() =>
                    setParams({ workflow: source.id, revision: String(source.version) }, { replace: true })
                  }>
                  Open latest version
                </Button>
              </>
            ) : (
              (disabledReason ??
              issue ??
              (needsStack
                ? 'Steps stop on failure. Live file backups may be inconsistent. There is no automatic rollback.'
                : 'Steps run in connection order and stop on failure. There is no automatic rollback.'))
            )}
          </footer>
        </section>
      ) : (
        (selected || quick) && (
          <section className="overflow-hidden rounded-lg border">
            <header className="flex items-center justify-between gap-3 border-b px-4 py-3">
              <h2 className="truncate font-semibold">{run?.definition?.name ?? 'Back up and deploy'}</h2>
              <Button
                size="sm"
                variant="outline"
                disabled={busy}
                onClick={() => setParams(savedRun ? { workflow: savedRun.id } : {})}>
                {savedRun ? 'Back to workflow' : 'Back to workflows'}
              </Button>
            </header>
            {selected && !run ? (
              exact.isPending ? (
                <Loader />
              ) : exact.isError ? (
                <ResourceReadError error={exact.error} refetch={exact.refetch} isFetching={exact.isFetching} />
              ) : (
                <p className="p-4 text-sm text-muted-foreground">
                  This run is unavailable or you no longer have access.
                </p>
              )
            ) : !run && failed ? (
              <ResourceReadError error={failed.error} refetch={failed.refetch} isFetching={failed.isFetching} />
            ) : !run && pending ? (
              <Loader />
            ) : (
              <div className="grid md:grid-cols-2">
                <div className="flex min-w-0 items-center bg-muted/30 p-5 md:border-r">
                  {run?.definition ? (
                    <RunSteps run={run} labels={labels} />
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
                    onSubmit={(e) => {
                      e.preventDefault();
                      if (ready && !busy) start.mutate({ data: input });
                    }}>
                    <fieldset disabled={busy} className="min-w-0 space-y-4">
                      <legend className="font-medium">Run settings</legend>
                      {stackFields}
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
                )}
              </div>
            )}
          </section>
        )
      )}
      <section className="rounded-lg border">
        <h2 className="px-4 py-3 font-medium">Your recent runs</h2>
        {history.isError && (
          <ResourceReadError error={history.error} refetch={history.refetch} isFetching={history.isFetching} />
        )}
        {!history.isError && !visibleRuns.length && (
          <p className="border-t p-4 text-sm text-muted-foreground">Runs will appear here when you start a workflow.</p>
        )}
        {visibleRuns.map((r) => (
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
            {r.definition ? <CitadelIcons.Workflow className="size-4" /> : <CitadelIcons.Stack className="size-4" />}
            <span className="mr-auto">
              {[r.definition?.name, stackList.find((s) => s.id === r.stackId)?.name ?? r.stackId]
                .filter(Boolean)
                .join(' · ')}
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
