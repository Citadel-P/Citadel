import { Activity, Timer } from 'lucide-react';
import {
  WorkflowCondition,
  WorkflowStackAction,
  type ScriptSummaryView,
  type WorkflowDefinitionView,
  type WorkflowRunView,
} from '@/api/generated/api.types';
import type { useNodeTargets } from './targets';
import { bindingIssue, inputBytes, type StepContracts } from './bindings';
import { resourceColor, categoryColors, type CategoryHue } from '@/components/custom/category-colors';
import { CitadelIcons } from '@/lib/icons';

export type Node = WorkflowDefinitionView['nodes'][number];
export type Kind = Node['kind'];

export function stackTargets(nodes: Node[] = [], protectedStackId?: string | null) {
  const ids = new Set<string>();
  if (protectedStackId) ids.add(protectedStackId);
  for (const node of nodes) {
    if (node.kind === 'StackAction' && node.stackId) ids.add(node.stackId);
  }
  return ids;
}

export const maxNameLength = 64;
export const workflowNamePattern = /^[a-zA-Z0-9][a-zA-Z0-9._-]*$/;
export const maxDescriptionLength = 1024;
export const stepIdPattern = /^[a-zA-Z0-9_-]{1,64}$/;
export const maxSteps = 32;
export const maxDelay = 86_400;
export const defaultParallelism = 4;
export const maxParallelism = 8;

export const stackActions = Object.values(WorkflowStackAction);
export function isStackAction(value: unknown): value is WorkflowStackAction {
  return stackActions.some((action) => action === value);
}

export const stepGroups = ['Workloads', 'Lifecycle', 'Data protection', 'Automation', 'Verification'] as const;

type NodeSpec<K extends Kind> = {
  group: (typeof stepGroups)[number];
  color: (typeof categoryColors)[CategoryHue];
  title: string;
  Icon: typeof CitadelIcons.Stack;
  initial: Extract<Node, { kind: K }>;
  yaml: Uncapitalize<K>;
  help: string;
} & (
  | { input: 'backup' | 'seconds' | 'stack' }
  | {
      input: 'lifecycle';
      conflict: string;
      catalog: 'actionStacks' | 'actionDeployments' | 'containers';
      label: string;
      allLabel: string;
      unavailable: string;
    }
  | {
      input: 'target';
      conflict: string;
      catalog: 'scripts' | 'deployments' | 'builds' | 'gitRepositories';
      bindings?: true;
      label: string;
      allLabel: string;
      unavailable: string;
      select: (id: string) => Extract<Node, { kind: K }>;
    }
);

export const registry = {
  Backup: {
    group: 'Data protection',
    color: resourceColor('backups'),
    title: 'Back up',
    Icon: CitadelIcons.BackupPolicy,
    initial: { kind: 'Backup' },
    input: 'backup',
    yaml: 'backup',
    help: 'Back up the selected Stack using its backup policy before deploying.',
  },
  Deploy: {
    group: 'Workloads',
    color: resourceColor('stacks'),
    title: 'Deploy Stack',
    Icon: CitadelIcons.Stack,
    initial: { kind: 'Deploy' },
    input: 'stack',
    yaml: 'deploy',
    help: 'Apply the saved Stack configuration after a verified backup.',
  },
  DeploymentAction: {
    group: 'Lifecycle',
    color: resourceColor('deployments'),
    title: 'Deployment action',
    Icon: CitadelIcons.Deployment,
    initial: { kind: 'DeploymentAction', deploymentId: '', action: WorkflowStackAction.Start },
    input: 'lifecycle',
    yaml: 'deploymentAction',
    catalog: 'actionDeployments',
    label: 'Deployment',
    conflict: 'changes this Deployment',
    allLabel: 'Standalone Deployments',
    help: 'Control the current container of a Standalone Deployment.',
    unavailable: 'Choose a Standalone Deployment you can control.',
  },
  ContainerAction: {
    group: 'Lifecycle',
    color: resourceColor('containers'),
    title: 'Container action',
    Icon: CitadelIcons.Container,
    initial: { kind: 'ContainerAction', platformId: '', containerId: '', action: WorkflowStackAction.Start },
    input: 'lifecycle',
    yaml: 'containerAction',
    catalog: 'containers',
    label: 'Container',
    conflict: 'controls this Container',
    allLabel: 'Containers on this Platform',
    help: 'Targets this exact container. If it is replaced, select its replacement before the next run.',
    unavailable: 'Choose an available Container on this Platform.',
  },
  StackAction: {
    group: 'Lifecycle',
    color: resourceColor('stacks'),
    title: 'Stack action',
    Icon: CitadelIcons.Stack,
    initial: { kind: 'StackAction', stackId: '', action: WorkflowStackAction.Start },
    input: 'lifecycle',
    yaml: 'stackAction',
    catalog: 'actionStacks',
    label: 'Stack',
    conflict: 'controls this Stack',
    allLabel: 'Deployed Standalone Stacks',
    help: 'Control a deployed Standalone Stack without a backup or redeployment.',
    unavailable: 'Choose a deployed Standalone Stack you have permission to control.',
  },
  Health: {
    group: 'Verification',
    color: categoryColors.emerald,
    title: 'Check health',
    Icon: Activity,
    initial: { kind: 'Health' },
    input: 'stack',
    yaml: 'health',
    help: 'Verify every deployed container within five minutes of deployment.',
  },
  Script: {
    group: 'Automation',
    color: resourceColor('scripts'),
    title: 'Run Script',
    Icon: CitadelIcons.Script,
    initial: { kind: 'Script', scriptId: '' },
    input: 'target',
    yaml: 'script',
    catalog: 'scripts',
    bindings: true,
    label: 'Script',
    conflict: 'runs this Script',
    allLabel: 'Enabled Scripts',
    help: 'Uses the saved code and default arguments unless inputs are provided.',
    unavailable: 'This Script is unavailable. Choose an enabled Script you can execute.',
    select: (scriptId) => ({ kind: 'Script', scriptId }),
  },
  GitSync: {
    group: 'Automation',
    color: resourceColor('gitRepositories'),
    title: 'Sync Git Repository',
    Icon: CitadelIcons.GitRepository,
    initial: { kind: 'GitSync', gitRepositoryId: '' },
    input: 'target',
    yaml: 'gitSync',
    catalog: 'gitRepositories',
    label: 'Git Repository',
    conflict: 'syncs this Git Repository',
    allLabel: 'Git Repositories',
    help: 'Sync the default branch. Connect Run Build directly to use this commit for the same repository and branch.',
    unavailable: 'Choose a Git Repository you can sync.',
    select: (gitRepositoryId) => ({ kind: 'GitSync', gitRepositoryId }),
  },
  Build: {
    group: 'Automation',
    color: resourceColor('builds'),
    title: 'Run Build',
    Icon: CitadelIcons.Build,
    initial: { kind: 'Build', buildProjectId: '' },
    input: 'target',
    yaml: 'build',
    catalog: 'builds',
    label: 'Build Project',
    conflict: 'runs this Build Project',
    allLabel: 'Enabled Build Projects',
    help: 'Build the saved branch and wait for the result. The project controls publishing and automatic redeploys.',
    unavailable: 'Choose an enabled Build Project you can queue.',
    select: (buildProjectId) => ({ kind: 'Build', buildProjectId }),
  },
  Deployment: {
    group: 'Workloads',
    color: resourceColor('deployments'),
    title: 'Apply Deployment',
    Icon: CitadelIcons.Deployment,
    initial: { kind: 'Deployment', deploymentId: '' },
    input: 'target',
    yaml: 'deployment',
    catalog: 'deployments',
    label: 'Deployment',
    conflict: 'already applies this Deployment',
    allLabel: 'Deployments',
    help: 'Applies the saved configuration. This action does not back up the Deployment.',
    unavailable: 'This Deployment is unavailable. Choose a Deployment you can apply.',
    select: (deploymentId) => ({ kind: 'Deployment', deploymentId }),
  },
  Delay: {
    group: 'Automation',
    color: categoryColors.zinc,
    title: 'Delay',
    Icon: Timer,
    initial: { kind: 'Delay', seconds: 30 },
    input: 'seconds',
    yaml: 'delay',
    help: 'Wait this many seconds before continuing.',
  },
} satisfies { [K in Kind]: NodeSpec<K> };

export const defaultNodes = [registry.Backup.initial, registry.Deploy.initial, registry.Health.initial];
export const singleton = (kind: Kind) => registry[kind].input === 'backup' || registry[kind].input === 'stack';

export const lifecycleKinds = ['DeploymentAction', 'StackAction', 'ContainerAction'] as const;
export type LifecycleNode = Extract<Node, { kind: (typeof lifecycleKinds)[number] }>;
export function isLifecycle(node: Node): node is LifecycleNode {
  return registry[node.kind].input === 'lifecycle';
}
export function nodeTitle(node: Node) {
  return isLifecycle(node) ? node.action + ' ' + registry[node.kind].label : registry[node.kind].title;
}

export function nodeTarget(node: Node) {
  if (node.kind === 'DeploymentAction')
    return {
      spec: registry.DeploymentAction,
      id: node.deploymentId,
      select: (deploymentId: string) => ({ ...node, deploymentId }),
    };
  if (node.kind === 'ContainerAction')
    return {
      spec: registry.ContainerAction,
      id: node.containerId,
      select: (containerId: string) => ({ ...node, containerId }),
    };
  if (node.kind === 'StackAction')
    return {
      spec: registry.StackAction,
      id: node.stackId,
      select: (stackId: string) => ({ ...node, stackId }),
    };
  if (node.kind === 'Script') return { spec: registry.Script, id: node.scriptId, select: registry.Script.select };
  if (node.kind === 'GitSync')
    return { spec: registry.GitSync, id: node.gitRepositoryId, select: registry.GitSync.select };
  if (node.kind === 'Build') return { spec: registry.Build, id: node.buildProjectId, select: registry.Build.select };
  if (node.kind === 'Deployment')
    return { spec: registry.Deployment, id: node.deploymentId, select: registry.Deployment.select };
}

export type ScriptOption = { value: string; contract?: ScriptSummaryView['contract']; canWrite?: boolean };
export type InputCatalog = { scripts: ScriptOption[] };

export function inputTarget(node: Node) {
  const target = nodeTarget(node);
  if (target && 'bindings' in target.spec) return { id: target.id, catalog: target.spec.catalog };
}

export function inputOption(node: Node, catalog: InputCatalog) {
  const target = inputTarget(node);
  return target && catalog[target.catalog].find((option) => option.value === target.id);
}

export function stepContracts(nodes: Node[], catalog: InputCatalog): StepContracts {
  return nodes.map((node) => inputOption(node, catalog)?.contract);
}

export type Labels = {
  trigger?: string;
  targets: ReturnType<typeof useNodeTargets>;
  stack: string;
  policy: string;
};

export function describe(node: Node, { stack, policy, targets }: Labels) {
  const target = nodeTarget(node);
  if (target) {
    const { spec, id } = target;
    return targets.names[spec.catalog].get(id) ?? (id ? spec.label + ' unavailable' : 'Choose a ' + spec.label);
  }
  if (node.kind === 'Delay') return node.seconds === 1 ? '1 second' : node.seconds + ' seconds';
  if (node.kind === 'Backup') return policy;
  if (node.kind === 'Deploy') return stack;
  return 'All Stack containers · 5 min';
}

export type WorkflowLink = NonNullable<WorkflowDefinitionView['graph']>[number];

export function linearGraph(nodes: Node[]): WorkflowLink[] {
  return nodes.map((_, i) => ({
    id: 'step-' + (i + 1),
    needs: i ? ['step-' + i] : [],
    condition: WorkflowCondition.Success,
  }));
}

export function stepIssues(
  nodes: Node[],
  targetIssue?: (node: Node) => string | undefined,
  graph?: WorkflowLink[],
  parallelism?: number | null,
  protectedStackId?: string | null,
  contracts?: StepContracts,
) {
  const links = graph?.length ? graph : linearGraph(nodes);
  const stack = nodes
    .map((n) => n.kind)
    .filter(singleton)
    .join(',');
  const invalidStack = stack !== 'Backup' && stack !== 'Backup,Deploy,Health';
  const onlyDelays = nodes.every((n) => n.kind === 'Delay');
  const repeated = new Map<string, number[]>();
  const indexes = new Map<string, number>();
  const ancestors: Set<number>[] = [];
  const successful: Set<number>[] = [];
  const skippedOnSuccess = new Set<string>();
  const delays = nodes.map(() => 0);
  const backup = nodes.findIndex((n) => n.kind === 'Backup');
  const deploy = nodes.findIndex((n) => n.kind === 'Deploy');
  const health = nodes.findIndex((n) => n.kind === 'Health');

  let totalInputBytes = 0;
  const issues = nodes.map((node, index) => {
    const link = links[index];
    const parents = new Set<number>();
    ancestors.push(parents);
    const success = new Set<number>();
    successful.push(success);
    if (!link || links.length !== nodes.length) return 'Provide one connection record per step.';
    if (!stepIdPattern.test(link.id) || link.id === 'start' || indexes.has(link.id))
      return 'Use a unique step ID of 1–64 letters, numbers, underscores or dashes. “start” is reserved.';
    for (const id of link.needs) {
      const parent = indexes.get(id);
      if (parent === undefined) return 'Dependencies must reference an earlier step.';
      parents.add(parent);
      ancestors[parent].forEach((i) => parents.add(i));
      if (link.condition === 'Success' && links[parent].condition === 'Success') {
        success.add(parent);
        successful[parent].forEach((i) => success.add(i));
      }
      if (parent === deploy || ancestors[parent].has(deploy)) {
        delays[index] = Math.max(delays[index], delays[parent] + (node.kind === 'Delay' ? node.seconds : 0));
      }
    }
    if (
      link.condition === 'Failure' ||
      (link.condition === 'Success' && link.needs.some((id) => skippedOnSuccess.has(id)))
    )
      skippedOnSuccess.add(link.id);
    indexes.set(link.id, index);
    if (new Set(link.needs).size !== link.needs.length) return 'List each dependency once.';
    if (!parents.size && link.condition === 'Failure') return 'Connect a previous step before using On failure.';
    if (node.kind === 'Delay') {
      if (!Number.isInteger(node.seconds) || node.seconds < 1 || node.seconds > maxDelay)
        return 'Enter a whole number between 1 and 86,400 seconds.';
      if (onlyDelays) return 'Add an action to the workflow.';
    }
    const target = nodeTarget(node);
    if (target) {
      const {
        id,
        spec: { label: resource, conflict },
      } = target;
      if (node.kind === 'ContainerAction' && !node.platformId) return 'Choose a Platform.';
      if (!id) return 'Choose a ' + resource + '.';
      if (isLifecycle(node) && !isStackAction(node.action)) return 'Choose a lifecycle action.';
      if (node.kind === 'StackAction' && id === protectedStackId)
        return 'Back up already protects this Stack. Choose a different Stack for this action.';
      const key = (node.kind === 'DeploymentAction' ? 'Deployment' : node.kind) + ':' + id;
      const previous = repeated.get(key) ?? [];
      if (node.kind === 'GitSync' && previous.length) return 'Sync each Git Repository only once per workflow.';
      if (node.kind === 'Build' && previous.length) return 'Choose a different Build Project for each Build step.';
      const concurrent = previous.find((i) => !parents.has(i));
      repeated.set(key, [...previous, index]);
      if (concurrent !== undefined) {
        return `Step ${concurrent + 1} ${conflict}. Connect the steps in sequence or choose another ${resource}.`;
      }
    }
    if (singleton(node.kind)) {
      if (invalidStack || (index === deploy && !parents.has(backup)) || (index === health && !parents.has(deploy)))
        return 'Stack deployment needs Back up → Deploy Stack → Check health, in that order.';
      if (
        link.condition !== 'Success' ||
        (index === deploy && !success.has(backup)) ||
        (index === health && !success.has(deploy))
      )
        return 'Connect Back up, Deploy Stack and Check health with an unbroken path of On success steps.';
      if (index === health && skippedOnSuccess.has(link.id) && !skippedOnSuccess.has(links[deploy].id))
        return 'Check health would be skipped after a successful deployment. Remove the failure-only dependency.';
    }
    if (link.inputs) {
      if (!inputTarget(node)) return 'This step does not accept inputs.';
      const bytes = inputBytes(link);
      totalInputBytes += bytes;
      if (bytes > 8192) return 'Inputs cannot exceed 8 KiB per step.';
      if (totalInputBytes > 32768) return 'Inputs cannot exceed 32 KiB across the workflow.';
    }
    return targetIssue?.(node) ?? (contracts && bindingIssue(nodes, links, index, contracts));
  });
  // A critical path can be short while all mandatory waits together still
  // exhaust every execution slot before health verification can begin.
  const slots = parallelism ?? defaultParallelism;
  let mandatoryWait = 0;
  nodes.forEach((node, i) => {
    if (node.kind !== 'Delay' || !ancestors[i].has(deploy) || !ancestors[health]?.has(i) || issues[i]) return;
    if (successful[health].has(i)) mandatoryWait += node.seconds;
    if (delays[i] >= 300) issues[i] = 'Delays between Deploy Stack and Check health must total less than five minutes.';
    else if (successful[health].has(i) && mandatoryWait >= 300 * slots)
      issues[i] =
        'These delays cannot fit the five-minute health window. Shorten them or increase Parallel steps in Config.';
  });
  return issues;
}

export function progress(index: number, run: WorkflowRunView) {
  const state = run.steps?.[index]?.status;
  if (state) return run.cancelRequested && state === 'Running' ? 'Cancelling' : state;
  const current = run.cursor ?? 0;
  if (index < current) return 'Succeeded';
  if (index > current) return run.status === 'Running' ? 'Waiting' : 'Skipped';
  return run.cancelRequested && run.status === 'Running' ? 'Cancelling' : run.status;
}
