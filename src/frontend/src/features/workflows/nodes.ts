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

export function graphIssue(nodes: Node[]) {
  const stack = nodes
    .map((n) => n.kind)
    .filter((k) => ['Backup', 'Deploy', 'Health'].includes(k))
    .join(',');
  if (stack !== 'Backup' && stack !== 'Backup,Deploy,Health')
    return 'Include one backup. To deploy the Stack, place Deploy Stack after backup and Check health after deployment.';
  let beforeHealth = false;
  let delay = 0;
  const targets = new Set<string>();
  for (const n of nodes) {
    if (n.kind === 'Delay' && (!Number.isInteger(n.seconds) || n.seconds < 1 || n.seconds > 86400))
      return 'Choose a delay between 1 and 86,400 seconds.';
    if (n.kind === 'Deploy') beforeHealth = true;
    if (n.kind === 'Health') beforeHealth = false;
    if (n.kind === 'Delay' && beforeHealth) {
      delay += n.seconds;
      if (delay >= 300) return 'Delays between Deploy Stack and Check health must total less than five minutes.';
    }
    if (n.kind === 'Deployment' || n.kind === 'Script') {
      const id = n.kind === 'Script' ? n.scriptId : n.deploymentId;
      if (!id) return 'Choose a target for each action.';
      const key = n.kind + id;
      if (targets.has(key)) return 'Choose a different target for each Script or Deployment.';
      targets.add(key);
    }
  }
}

export function progress(index: number, run: WorkflowRunView) {
  const current = run.cursor ?? 0;
  if (index < current) return 'Succeeded';
  if (index > current) return run.status === 'Running' ? 'Waiting' : 'Skipped';
  return run.cancelRequested && run.status === 'Running' ? 'Cancelling' : run.status;
}
