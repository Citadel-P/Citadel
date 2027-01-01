import { WorkflowRunAnchor } from '@/components/custom/sheet-link-actions';
import { useState, useEffect } from 'react';
import { useMutate } from '@/lib/hooks';
import { formatRunDuration } from '@/lib/date-time';
import { StateBadge } from '@/components/custom/state-badge';
import { useWorkflowTargets, useNodeTargets } from './targets';
import { WorkflowMembership } from './definitions';
import type { WorkflowRunView } from '@/api/generated/api.types';
import { runStacks, useWorkflowRunsGroup, useWorkflowRunEvents } from './hooks/useWorkflowRunsGroup';
import { CitadelIcons } from '@/lib/icons';
import { Button } from '@/components/ui/button';

export function ActiveStackWorkflow({ stackId }: { stackId: string }) {
  const { history } = useWorkflowRunsGroup({ activeStackId: stackId });
  if (history.isPending) return null;
  const run = history.data?.data.find((r) => r.status === 'Running' && runStacks(r).has(stackId));
  if (!run || history.isError) return <WorkflowMembership stackId={stackId} />;
  return (
    <Button variant="ghost" size="icon" className="size-8 text-primary" asChild>
      <WorkflowRunAnchor
        aria-label="View active workflow"
        title={run.definition?.name ?? 'Back up and deploy'}
        runId={run.id}>
        <CitadelIcons.Workflow className="size-4" />
      </WorkflowRunAnchor>
    </Button>
  );
}

export function RunStatus({ value }: { value: string }) {
  return <StateBadge kind="run" value={value} />;
}

export function Elapsed({ start, end }: { start: string; end?: string | null }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (end) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [end]);
  const ms = (end ? Date.parse(end) : now) - Date.parse(start);
  return <span className="tabular-nums">{Number.isFinite(ms) ? formatRunDuration(Math.max(0, ms)) : '—'}</span>;
}

export function useRunLabels(run: WorkflowRunView) {
  const nodes = run.definition?.nodes ?? [];
  const resources = useWorkflowTargets(!!run.stackId, !!run.backupPolicyId, nodes);
  const { stackList, policyList } = resources;
  const targets = useNodeTargets(nodes, resources);
  return {
    targets,
    stack: stackList.find((s) => s.id === run.stackId)?.name ?? 'Stack unavailable',
    policy: policyList.find((p) => p.id === run.backupPolicyId)?.name ?? 'Backup policy unavailable',
  };
}

export function CancelRun({ run }: { run: WorkflowRunView }) {
  // The page or tracker already owns the realtime subscription.
  const accepted = useWorkflowRunEvents(false);
  const cancel = useMutate('cancelWorkflow', { retry: false, onSuccess: ({ data }) => accepted(data, false) });
  if (run.status !== 'Running') return null;
  return (
    <Button
      type="button"
      size="sm"
      variant="outline"
      title="Skip remaining steps. Running actions may finish."
      disabled={cancel.isPending || run.cancelRequested}
      onClick={() => cancel.mutate({ id: run.id })}>
      {run.cancelRequested ? 'Cancellation requested' : 'Cancel run'}
    </Button>
  );
}
