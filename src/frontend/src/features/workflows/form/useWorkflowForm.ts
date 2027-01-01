import { useState, useMemo } from 'react';
import { useLocation, useNavigate, useSearchParams } from 'react-router';
import {
  LicenseCapability,
  type WorkflowDefinitionView,
  type SaveWorkflowDefinitionInput,
  type StartWorkflowInput,
} from '@/api/generated/api.types';
import { useMutate } from '@/lib/hooks';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { randomUuid } from '@/lib/utils';
import { useCommitDefinition, useDefinition } from '../definitions';
import { useWorkflowHistory } from '../runs';
import { useWorkflowTargets, useNodeTargets } from '../targets';
import { useSettings } from '../settings';
import { useWorkflowAlerts } from '../alerts';
import { initialConfig, definitionConfig, configIssue, validateName, type WorkflowFields } from '../config';
import { initialGraph, graphState } from '../designer';
import { defaultNodes, stepIssues } from '../nodes';

export function workflowFields(d?: WorkflowDefinitionView, copy = false, template = false): WorkflowFields {
  const backup = d?.stackId && d.backupPolicyId ? { stackId: d.stackId, backupPolicyId: d.backupPolicyId } : undefined;
  return {
    ...initialConfig(d, copy),
    name: d ? (copy ? [...d.name].slice(0, 73).join('') + ' (copy)' : d.name) : '',
    tagIds: d?.tagIds ?? [],
    steps: initialGraph(d?.nodes ?? (template ? defaultNodes : []), d?.positions, backup, d?.graph),
    rules: {
      successRuleId: d?.successRuleId ?? null,
      failureRuleId: d?.failureRuleId ?? null,
      cancellationRuleId: d?.cancellationRuleId ?? null,
      unconfirmedRuleId: d?.unconfirmedRuleId ?? null,
    },
  };
}

export function useWorkflowForm(editId?: string) {
  const navigate = useNavigate();
  const [params] = useSearchParams();
  const { hash } = useLocation();
  const copyId = editId ? null : params.get('duplicateFrom');
  const template = !editId && params.get('template') === 'stack';
  const definitions = useDefinition(editId ?? copyId);
  const source = definitions.data?.data;
  const [createdId] = useState(randomUuid);
  const id = editId ?? createdId;
  const [update, setUpdate] = useState<Partial<WorkflowFields>>({});
  const [yaml, setYaml] = useState(false);
  const [yamlDirty, setYamlDirty] = useState(false);
  const [snapshot, pin] = useState<WorkflowDefinitionView>();
  // Tag deletion can remove catalog links without advancing a workflow revision.
  const base = source && source.version === snapshot?.version ? source : (snapshot ?? source);
  if (!snapshot && source) pin(source);
  const original = useMemo(() => workflowFields(base, !!copyId, template), [base, copyId, template]);
  const config = { ...original, ...update };
  const editor = graphState(config.steps);
  const nodes = editor.nodes;
  const needsStack = nodes.some((n) => n.kind === 'Backup');
  const targets = useWorkflowTargets(needsStack || yaml, needsStack || yaml);
  const { stackList, policyList, failed, pending } = targets;
  const [reviewed, setReviewed] = useState<WorkflowFields['reviewed']>();
  if (!reviewed && base?.stackId && !pending && !failed && needsStack) {
    setReviewed({
      stackId: base.stackId,
      backupPolicyId: base.backupPolicyId,
      stackVersion: stackList.find((s) => s.id === base.stackId)?.rowVersion ?? 0,
      backupPolicyVersion: policyList.find((p) => p.id === base.backupPolicyId)?.rowVersion ?? 0,
    });
  }
  const settings = config.reviewed ?? reviewed;
  const [requestId, newRequest] = useState(randomUuid);
  const input: StartWorkflowInput = {
    requestId,
    ...config.rules,
    workflow: editId && base ? { id: editId, version: base.version } : undefined,
    stackId: editor.backup?.stackId,
    backupPolicyId: editor.backup?.backupPolicyId,
    stackVersion: needsStack ? settings?.stackVersion : undefined,
    backupPolicyVersion: needsStack ? settings?.backupPolicyVersion : undefined,
  };
  const changed = !!(
    (input.stackId &&
      (input.stackId !== settings?.stackId ||
        stackList.find((s) => s.id === input.stackId)?.rowVersion !== input.stackVersion)) ||
    (input.backupPolicyId &&
      (input.backupPolicyId !== settings?.backupPolicyId ||
        policyList.find((p) => p.id === input.backupPolicyId)?.rowVersion !== input.backupPolicyVersion))
  );
  const activity = useWorkflowHistory(null, !!editId);
  const details = useSettings(input, targets, activity, true, needsStack, changed);
  const { unavailable } = details;
  const { hasCapability } = useLicenseEntitlements();
  const licensed = hasCapability(LicenseCapability.AutomatedOperations);
  const nodeTargets = useNodeTargets(nodes, config.trigger === 'Event', yaml);
  const alerts = useWorkflowAlerts(input, true, yaml);
  const stale =
    !!editId &&
    !!base &&
    (source?.version !== base.version || (params.has('revision') && params.get('revision') !== String(base.version)));
  const dirty = JSON.stringify({ ...config, reviewed: undefined }) !== JSON.stringify(original);
  const invalidConfig = !editId || dirty ? configIssue(config, licensed, nodeTargets) : undefined;
  const errors = new Map<string, string>();
  {
    const issues = stepIssues(
      nodes,
      (node) => {
        if (node.kind !== 'Backup') return nodeTargets.targetIssue(node);
        if (pending || failed) return;
        if (unavailable) return unavailable;
        if (!input.stackId) return 'Choose a Stack to back up.';
        if (!input.backupPolicyId) return 'Choose an enabled backup policy for this Stack.';
      },
      editor.graph,
      config.parallelism,
    );
    editor.actions.forEach((step, i) => {
      if (editor.detached.includes(step)) errors.set(step.id, 'Connect this path to Manual start or remove it.');
      else if (issues[i]) errors.set(step.id, issues[i]);
    });
  }
  const invalidStep = editor.detached.find((s) => !s.inputs.length) ?? editor.ordered.find((s) => errors.has(s.id));
  const stepNumber = editor.ordered.findIndex((s) => s === invalidStep);
  const stepLabel = stepNumber > 0 ? 'Step ' + stepNumber : 'Detached step';
  const problem =
    (yamlDirty && 'Apply YAML changes or discard them before continuing.') ||
    (invalidConfig && 'Config · ' + invalidConfig) ||
    (definitions.isError && 'Refresh this workflow before saving or running.') ||
    (!nodes.length && 'Add a backup, Script or Deployment.') ||
    (invalidStep && stepLabel + ' · ' + errors.get(invalidStep.id)) ||
    nodeTargets.issue ||
    (needsStack && failed && 'Open Back up to retry loading the Stack and backup policy.') ||
    (needsStack && pending && 'Loading Stack and policy options…') ||
    (needsStack && changed && 'The Stack or backup policy changed. Refresh settings and review your selection.') ||
    (!alerts.ready && (alerts.read.isFetching ? 'Checking alert rules…' : 'Review your selections under Alerts.'));

  const commit = useCommitDefinition();
  const save = useMutate('saveWorkflowDefinition', { retry: false, onSuccess: commit });
  const metadata = useMutate('updateWorkflowMetadata', { retry: false, onSuccess: commit });
  const start = useMutate('startWorkflow', { retry: false, onSuccess: ({ data }) => activity.accepted(data, true) });
  const [refreshing, setRefreshing] = useState(false);
  const busy = metadata.isPending || save.isPending || start.isPending || refreshing;
  const disabledReason = stale
    ? 'Open the latest version before saving or running.'
    : problem || validateName(config.name) || undefined;
  const runIssue =
    disabledReason ||
    (dirty
      ? 'Save changes before running.'
      : details.issue || (activity.history.isError ? 'Reload your recent runs before starting.' : undefined));
  const draft: SaveWorkflowDefinitionInput = {
    ...definitionConfig(config),
    ...config.rules,
    id,
    version: editId && base ? base.version : 0,
    name: config.name,
    tagIds: config.tagIds,
    nodes,
    graph: editor.graph,
    positions: editor.positions,
    stackId: input.stackId,
    backupPolicyId: input.backupPolicyId,
  };
  const key = editId ?? (copyId ? 'copy:' + copyId : template ? 'template:stack' : 'new');
  function reset(d: WorkflowDefinitionView) {
    pin(d);
    setReviewed(undefined);
    setUpdate({});
    setYaml(false);
    setYamlDirty(false);
    newRequest(randomUuid());
    start.reset();
    navigate('/workflows/edit/' + d.id + '/#config', { replace: true });
  }
  async function saveDefinition() {
    if (disabledReason || busy) throw new Error(disabledReason ?? 'Please wait for the pending action.');
    // The mutation commits to the shared cache even after unmount. Only
    // the editor that submitted the change should navigate on success.
    await save.mutateAsync({ data: draft }, { onSuccess: ({ data }) => reset(data) });
  }
  async function saveHeader(patch: Partial<Pick<WorkflowDefinitionView, 'name' | 'description' | 'tagIds'>>) {
    if (!base || busy || stale || dirty || yamlDirty)
      throw new Error('Save or discard your pending configuration before editing workflow details.');
    await metadata.mutateAsync(
      { id: base.id, data: { version: base.version, ...patch } },
      {
        onSuccess: ({ data }) => {
          if (params.has('revision')) {
            const next = new URLSearchParams(params);
            next.delete('revision');
            navigate({ search: next.toString(), hash }, { replace: true });
          }
          pin(data);
          newRequest(randomUuid());
        },
      },
    );
  }
  function run() {
    if (!runIssue && details.ready && !busy)
      start.mutate({ data: input }, { onSuccess: ({ data }) => navigate('/workflows?run=' + data.id) });
  }
  async function refresh() {
    setRefreshing(true);
    try {
      const [stacks, policies] = await targets.refreshTargets();
      if (!stacks.isSuccess || !policies.isSuccess) return;
      const stackVersion = stacks.data.data.stacks.find((s) => s.id === input.stackId)?.rowVersion ?? 0;
      const backupPolicyVersion =
        policies.data.data.policies.find((p) => p.id === input.backupPolicyId)?.rowVersion ?? 0;
      if (!changed && stackVersion === input.stackVersion && backupPolicyVersion === input.backupPolicyVersion) return;
      const next = { stackId: input.stackId, backupPolicyId: input.backupPolicyId, stackVersion, backupPolicyVersion };
      if (input.stackId === base?.stackId && input.backupPolicyId === base?.backupPolicyId) setReviewed(next);
      newRequest(randomUuid());
      start.reset();
      return next;
    } finally {
      setRefreshing(false);
    }
  }
  return {
    id,
    key,
    definitions,
    base,
    source,
    original,
    update,
    setUpdate,
    config,
    licensed,
    nodeTargets,
    alerts,
    editor,
    details,
    targets,
    needsStack,
    changed,
    input,
    draft,
    stale,
    dirty,
    busy,
    disabledReason,
    runIssue,
    run,
    saveDefinition,
    saveHeader,
    refresh,
    reset,
    yaml,
    setYaml,
    yamlDirty,
    setYamlDirty,
    errors,
    invalidStep,
    stepNumber,
    problem: problem || undefined,
    settings,
    loading: !!(editId || copyId) && !base && definitions.isPending,
    missing: !!(editId || copyId) && !source,
  };
}
export type WorkflowFormState = ReturnType<typeof useWorkflowForm>;
