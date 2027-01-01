import { Activity, Timer } from 'lucide-react';
import { WorkflowCondition, type WorkflowDefinitionView, type WorkflowRunView } from '@/api/generated/api.types';
import type { useNodeTargets } from './targets';
import { resourceColor, categoryColors, type CategoryHue } from '@/components/custom/category-colors';
import { CitadelIcons } from '@/lib/icons';

export type Node = WorkflowDefinitionView['nodes'][number];
export type Kind = Node['kind'];

export const maxNameLength = 80;
export const maxDescriptionLength = 1024;
export const stepIdPattern = /^[a-zA-Z0-9_-]{1,64}$/;
export const maxSteps = 32;
export const maxDelay = 86_400;
export const defaultParallelism = 4;
export const maxParallelism = 8;

export const stepGroups = ['Workloads', 'Data protection', 'Automation', 'Verification'] as const;

type NodeSpec<K extends Kind> = {
  group: (typeof stepGroups)[number];
  color: (typeof categoryColors)[CategoryHue];
  title: string;
  Icon: typeof CitadelIcons.Stack;
  initial: Extract<Node, { kind: K }>;
  yaml: Lowercase<K>;
  help: string;
} & (
  | { input: 'backup' | 'seconds' | 'stack' }
  | {
      input: 'target';
      catalog: 'scripts' | 'deployments';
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
    label: 'Script',
    allLabel: 'Enabled Scripts',
    help: 'Uses the saved code and default arguments.',
    unavailable: 'This Script is unavailable. Choose an enabled Script you can execute.',
    select: (scriptId) => ({ kind: 'Script', scriptId }),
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

export function nodeTarget(node: Node) {
  if (node.kind === 'Script') return { spec: registry.Script, id: node.scriptId };
  if (node.kind === 'Deployment') return { spec: registry.Deployment, id: node.deploymentId };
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
) {
  const links = graph?.length ? graph : linearGraph(nodes);
  const stack = nodes
    .map((n) => n.kind)
    .filter(singleton)
    .join(',');
  const invalidStack = stack !== 'Backup' && stack !== 'Backup,Deploy,Health';
  const onlyDelays = nodes.every((n) => n.kind === 'Delay');
  const deployments = new Map<string, number>();
  const scripts = new Map<string, number[]>();
  const indexes = new Map<string, number>();
  const ancestors: Set<number>[] = [];
  const successful: Set<number>[] = [];
  const skippedOnSuccess = new Set<string>();
  const delays = nodes.map(() => 0);
  const backup = nodes.findIndex((n) => n.kind === 'Backup');
  const deploy = nodes.findIndex((n) => n.kind === 'Deploy');
  const health = nodes.findIndex((n) => n.kind === 'Health');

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
      if (onlyDelays) return 'Add a backup, Script or Deployment.';
    }
    if (node.kind === 'Script') {
      if (!node.scriptId) return 'Choose a Script.';
      const previous = scripts.get(node.scriptId) ?? [];
      const concurrent = previous.find((i) => !parents.has(i));
      scripts.set(node.scriptId, [...previous, index]);
      if (concurrent !== undefined)
        return (
          'Step ' + (concurrent + 1) + ' runs this Script. Connect the steps in sequence or choose another Script.'
        );
    }
    if (node.kind === 'Deployment') {
      if (!node.deploymentId) return 'Choose a Deployment.';
      const first = deployments.get(node.deploymentId);
      if (first) return 'Step ' + first + ' already applies this Deployment. Choose a different Deployment.';
      deployments.set(node.deploymentId, index + 1);
    }
    if (singleton(node.kind)) {
      if (invalidStack || (index === deploy && !parents.has(backup)) || (index === health && !parents.has(deploy)))
        return 'Stack deployment needs Back up → Deploy Stack → Check health, in that order.';
      if (
        link.condition !== 'Success' ||
        (index === deploy && !success.has(backup)) ||
        (index === health && !success.has(deploy))
      )
        return 'Connect the Stack actions with an unbroken path of On success steps.';
      if (index === health && skippedOnSuccess.has(link.id) && !skippedOnSuccess.has(links[deploy].id))
        return 'Check health would be skipped after a successful deployment. Remove the failure-only dependency.';
    }
    return targetIssue?.(node);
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
