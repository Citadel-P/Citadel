import { Link } from 'react-router';
import { ArrowDown, Play } from 'lucide-react';
import type { WorkflowRunView } from '@/api/generated/api.types';
import { StateBadge } from '@/components/custom/state-badge';
import type { useNodeTargets } from './targets';
import { cn } from '@/lib/utils';
import { registry, progress, type Node } from './nodes';

export type Labels = {
  targets: ReturnType<typeof useNodeTargets>;
  stack: string;
  policy: string;
};

export function describe(node: Node, { stack, policy, targets }: Labels) {
  switch (node.kind) {
    case 'Backup':
      return policy;
    case 'Deploy':
      return stack;
    case 'Health':
      return 'All Stack containers · 5 min';
    case 'Delay':
      return node.seconds === 1 ? '1 second' : node.seconds + ' seconds';
    case 'Script':
      return (
        targets.scripts.find((s) => s.id === node.scriptId)?.name ??
        (node.scriptId ? 'Script unavailable' : 'Choose a Script')
      );
    case 'Deployment':
      return (
        targets.deployments.find((d) => d.id === node.deploymentId)?.name ??
        (node.deploymentId ? 'Deployment unavailable' : 'Choose a Deployment')
      );
  }
}

export function RunSteps({ run, labels }: { run: WorkflowRunView; labels: Labels }) {
  const card = 'flex items-center gap-3 rounded-lg border bg-background p-3 shadow-xs';
  return (
    <ol aria-label="Workflow steps" className="mx-auto w-full max-w-md text-sm">
      <li className={card}>
        <Play className="size-4 text-primary" />
        <span className="mr-auto font-medium">Manual start</span>
        <StateBadge kind="run" value="Succeeded" />
      </li>
      {run.definition?.nodes.map((node, index) => {
        const { title, Icon } = registry[node.kind];
        const state = progress(index, run);
        const log =
          node.kind === 'Backup'
            ? run.backupRunId
            : node.kind === 'Deploy'
              ? run.operationId
              : run.nodeOperations?.[String(index)];
        return (
          <li key={index}>
            <ArrowDown className="ml-5 size-5 text-muted-foreground" aria-hidden />
            <div
              className={cn(card, state === 'Running' && 'border-primary', state === 'Failed' && 'border-destructive')}>
              <Icon className="size-4 text-primary" />
              <div className="min-w-0 flex-1">
                <div className="font-medium">{title}</div>
                <div className="break-words text-xs text-muted-foreground">{describe(node, labels)}</div>
                {log && (
                  <Link
                    className="text-xs text-primary hover:underline"
                    to={'/activities?view=operations&operation=' + encodeURIComponent(log)}>
                    View logs
                  </Link>
                )}
              </div>
              <StateBadge kind="run" value={state} tone={state === 'Unconfirmed' ? 'warning' : undefined} />
            </div>
          </li>
        );
      })}
    </ol>
  );
}
