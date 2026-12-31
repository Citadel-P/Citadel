import { Activity, Timer } from 'lucide-react';
import type { WorkflowDefinitionView, WorkflowRunView } from '@/api/generated/api.types';
import { CitadelIcons } from '@/lib/icons';

export type Node = WorkflowDefinitionView['nodes'][number];
export type Kind = Node['kind'];

type NodeRegistry = {
  [K in Kind]: {
    title: string;
    Icon: typeof CitadelIcons.Stack;
    initial: Extract<Node, { kind: K }>;
  };
};
export const registry: NodeRegistry = {
  Backup: { title: 'Back up', Icon: CitadelIcons.BackupPolicy, initial: { kind: 'Backup' } },
  Deploy: { title: 'Deploy Stack', Icon: CitadelIcons.Stack, initial: { kind: 'Deploy' } },
  Health: { title: 'Check health', Icon: Activity, initial: { kind: 'Health' } },
  Script: { title: 'Run Script', Icon: CitadelIcons.Script, initial: { kind: 'Script', scriptId: '' } },
  Deployment: {
    title: 'Apply Deployment',
    Icon: CitadelIcons.Deployment,
    initial: { kind: 'Deployment', deploymentId: '' },
  },
  Delay: { title: 'Delay', Icon: Timer, initial: { kind: 'Delay', seconds: 30 } },
};
export const defaultNodes: Node[] = [registry.Backup.initial, registry.Deploy.initial, registry.Health.initial];

export function stepIssues(nodes: Node[], targetIssue?: (node: Node) => string | undefined) {
  const stack = nodes
    .map((n) => n.kind)
    .filter((k) => ['Backup', 'Deploy', 'Health'].includes(k))
    .join(',');
  const invalidStack = stack !== 'Backup' && stack !== 'Backup,Deploy,Health';
  const onlyDelays = nodes.every((n) => n.kind === 'Delay');
  const deployments = new Map<string, number>();
  let beforeHealth = false;
  let delay = 0;
  return nodes.map((node, index) => {
    if (node.kind === 'Deploy') beforeHealth = true;
    if (node.kind === 'Health') beforeHealth = false;
    if (node.kind === 'Delay') {
      if (!Number.isInteger(node.seconds) || node.seconds < 1 || node.seconds > 86400)
        return 'Enter a whole number between 1 and 86,400 seconds.';
      if (onlyDelays) return 'Add a backup, Script or Deployment.';
      if (beforeHealth) {
        delay += node.seconds;
        if (delay >= 300) return 'Delays between Deploy Stack and Check health must total less than five minutes.';
      }
    }
    if (node.kind === 'Script' && !node.scriptId) return 'Choose a Script.';
    if (node.kind === 'Deployment') {
      if (!node.deploymentId) return 'Choose a Deployment.';
      const first = deployments.get(node.deploymentId);
      if (first) return 'Step ' + first + ' already applies this Deployment. Choose a different Deployment.';
      deployments.set(node.deploymentId, index + 1);
    }
    if (invalidStack && ['Backup', 'Deploy', 'Health'].includes(node.kind))
      return 'Stack deployment needs Back up → Deploy Stack → Check health, in that order.';
    return targetIssue?.(node);
  });
}

export function progress(index: number, run: WorkflowRunView) {
  const current = run.cursor ?? 0;
  if (index < current) return 'Succeeded';
  if (index > current) return run.status === 'Running' ? 'Waiting' : 'Skipped';
  return run.cancelRequested && run.status === 'Running' ? 'Cancelling' : run.status;
}
