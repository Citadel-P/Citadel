import { useState, useMemo } from 'react';
import { useLocation, useNavigate, useSearchParams } from 'react-router';
import {
  LicenseCapability,
  type WorkflowDefinitionView,
  type SaveWorkflowDefinitionInput,
} from '@/api/generated/api.types';
import { useMutate } from '@/lib/hooks';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { randomUuid } from '@/lib/utils';
import { useCommitDefinition, useDefinition } from '../definitions';
import { useWorkflowHistory } from '../hooks/useWorkflowRunsGroup';
import { useWorkflowTargets, useNodeTargets } from '../targets';
import { useSettings } from '../settings';
import { useWorkflowAlerts } from '../alerts';
import { initialConfig, definitionConfig, configIssue, validateName, type WorkflowFields } from '../config';
import { initialGraph, graphState, resolveDesignerInputs } from '../designer';
import type { YamlTargets } from '../yaml-definition';
import { maxNameLength, stepIssues } from '../nodes';

function copyName(name: string) {
  const cleaned = name.replace(/[^a-zA-Z0-9._-]+/g, '-').replace(/^[^a-zA-Z0-9]+/, '');
  return (cleaned || 'workflow').slice(0, maxNameLength - 5) + '-copy';
}

export function workflowFields(d?: WorkflowDefinitionView, copy = false): WorkflowFields {
  const backup = d?.stackId && d.backupPolicyId ? { stackId: d.stackId, backupPolicyId: d.backupPolicyId } : undefined;
  return {
    ...initialConfig(d, copy),
    name: d ? (copy ? copyName(d.name) : d.name) : '',
    tagIds: d?.tagIds ?? [],
    steps: initialGraph(d?.nodes ?? [], d?.positions, backup, d?.graph),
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
  const definitions = useDefinition(editId ?? copyId);
  const source = definitions.data?.data;
  const [createdId] = useState(randomUuid);
  const id = editId ?? createdId;
  const [update, setUpdate] = useState<Partial<WorkflowFields>>({});
  const [yamlOpen, setYaml] = useState(false);
  const [references, setYamlTargets] = useState<YamlTargets>();
  const yamlDirty = typeof update.yamlSource === 'string';
  const yaml = yamlOpen || yamlDirty;
  const yamlTargets = yamlDirty ? references : undefined;
  const [snapshot, pin] = useState<WorkflowDefinitionView>();
  // Tag deletion can remove catalog links without advancing a workflow revision.
  const base = source && source.version === snapshot?.version ? source : (snapshot ?? source);
  if (!snapshot && source) pin(source);
  const original = useMemo(() => workflowFields(base, !!copyId), [base, copyId]);
  const config = { ...original, ...update };
  const layout = graphState(config.steps);
  const nodes = layout.nodes;
  const needsStack = nodes.some((n) => n.kind === 'Backup');
  const readStacks = needsStack || !!yamlTargets?.stacks;
  const targets = useWorkflowTargets(readStacks, readStacks, nodes);
  const { failed, pending } = targets;
  const [reviewed, setReviewed] = useState<WorkflowFields['reviewed']>();
  if (!reviewed && base?.stackId && !pending && !failed && needsStack) {
    setReviewed(targets.review(base.stackId, base.backupPolicyId ?? ''));
  }
  const activity = useWorkflowHistory(null, !!editId);
  const nodeTargets = useNodeTargets(nodes, config.trigger === 'Event' ? config.scriptId : undefined, yamlTargets);
  const details = useSettings(
    {
      ...config.rules,
      workflow: editId && base ? { id: editId, version: base.version } : undefined,
      stackId: layout.backup?.stackId,
      backupPolicyId: layout.backup?.backupPolicyId,
    },
    targets,
    activity,
    { editing: true, actionNames: nodeTargets.names.actionStacks, needsStack, reviewed: config.reviewed ?? reviewed },
  );
  const { unavailable, input } = details;
  const { hasCapability } = useLicenseEntitlements();
  const licensed = hasCapability(LicenseCapability.AutomatedOperations);
  const editor = resolveDesignerInputs(layout, nodeTargets.options);
  const alerts = useWorkflowAlerts(input, true, yamlTargets?.rules);
  const stale =
    !!editId &&
    !!base &&
    (source?.version !== base.version || (params.has('revision') && params.get('revision') !== String(base.version)));
  const dirty = JSON.stringify({ ...config, reviewed: undefined, yamlSource: undefined }) !== JSON.stringify(original);
  const emptyDesigner = !editId && !copyId && !update.steps && !yamlDirty;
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
      editor.backup?.stackId,
      nodeTargets.issue ? undefined : editor.contracts,
    );
    editor.actions.forEach((step, i) => {
      const ambiguous = editor.ambiguous.get(step.id)?.[0];
      if (editor.detached.includes(step)) errors.set(step.id, 'Connect this path to Manual start or remove it.');
      else if (ambiguous) errors.set(step.id, 'Multiple steps provide “' + ambiguous + '”. Choose a source in Inputs.');
      else if (issues[i]) errors.set(step.id, issues[i]);
    });
  }
  const invalidStep = editor.detached.find((s) => !s.inputs.length) ?? editor.ordered.find((s) => errors.has(s.id));
  const stepNumber = editor.ordered.findIndex((s) => s === invalidStep);
  const stepLabel = stepNumber > 0 ? 'Step ' + stepNumber : 'Detached step';
  const problem =
    (invalidConfig && 'Config · ' + invalidConfig) ||
    (definitions.isError && 'Refresh this workflow before saving or running.') ||
    (!nodes.length && 'Add an action to the workflow.') ||
    (invalidStep && stepLabel + ' · ' + errors.get(invalidStep.id)) ||
    nodeTargets.issue ||
    (needsStack && details.targetIssue) ||
    (!alerts.ready && (alerts.read.isFetching ? 'Checking alert rules…' : 'Review your selections under Alerts.'));

  const commit = useCommitDefinition();
  const save = useMutate('saveWorkflowDefinition', { retry: false, onSuccess: commit });
  const metadata = useMutate('updateWorkflowMetadata', { retry: false, onSuccess: commit });
  const busy = metadata.isPending || save.isPending || details.busy;
  const disabledReason = stale
    ? 'Open the latest version before saving or running.'
    : yamlDirty
      ? 'Choose Apply YAML or Visual to review changes before saving.'
      : problem || ((!editId || config.name !== original.name) && validateName(config.name)) || undefined;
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
  const key = editId ?? (copyId ? 'copy:' + copyId : 'new');
  function reset(d: WorkflowDefinitionView) {
    pin(d);
    setReviewed(undefined);
    setUpdate({});
    setYaml(false);
    setYamlTargets(undefined);
    details.resetStart();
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
          details.resetStart();
        },
      },
    );
  }
  function run() {
    if (!runIssue && !busy) details.startRun();
  }
  async function refresh() {
    const next = await details.refresh();
    if (next && input.stackId === base?.stackId && input.backupPolicyId === base?.backupPolicyId) setReviewed(next);
    return next;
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
    editor,
    licensed,
    nodeTargets,
    alerts,
    details,
    needsStack,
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
    setYamlTargets,
    yamlDirty,
    reviewed: config.reviewed ?? reviewed,
    errors,
    invalidStep,
    emptyDesigner,
    stepNumber,
    problem: problem || undefined,
    loading: !!(editId || copyId) && !base && definitions.isPending,
    missing: !!(editId || copyId) && !source,
  };
}
export type WorkflowFormState = ReturnType<typeof useWorkflowForm>;
