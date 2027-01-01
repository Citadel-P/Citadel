import { useContext, useState } from 'react';
import { OperationScope } from '@/lib/operations';
import { Link } from 'react-router';
import type { WorkflowDefinitionView, WorkflowRunView } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogBody,
  DialogHeader,
  DialogTitle,
  DialogContent,
  DialogDescription,
  DialogFooter,
} from '@/components/ui/dialog';
import { useWorkflowHistory } from './hooks/useWorkflowRunsGroup';
import { useWorkflowTargets, useNodeTargets, type ReviewedTargets } from './targets';
import { useSettings } from './settings';
import { useWorkflowAlerts } from './alerts';
import { describe, nodeTitle, stepContracts, stepIssues } from './nodes';

export function RunAgain({
  workflow,
  run,
  close,
  onStarted,
}: {
  workflow: WorkflowDefinitionView;
  run: WorkflowRunView;
  close: () => void;
  onStarted: () => void;
}) {
  // Pin exactly what was shown. A realtime edit must not change a pending confirmation.
  const operation = useContext(OperationScope);
  const [saved] = useState(workflow);
  const { id, version, stackId, backupPolicyId, successRuleId, failureRuleId, cancellationRuleId, unconfirmedRuleId } =
    saved;
  const needsStack = !!stackId;
  const targets = useWorkflowTargets(needsStack, needsStack, saved.nodes);
  const nodes = useNodeTargets(saved.nodes);
  const [reviewed, setReviewed] = useState<ReviewedTargets>();
  if (needsStack && !reviewed && !targets.pending && !targets.failed)
    setReviewed(targets.review(stackId, backupPolicyId ?? ''));
  const history = useWorkflowHistory(null);
  const settings = useSettings(
    {
      workflow: { id, version },
      stackId,
      backupPolicyId,
      successRuleId,
      failureRuleId,
      cancellationRuleId,
      unconfirmedRuleId,
    },
    targets,
    history,
    { needsStack, reviewed, editing: true, actionNames: nodes.names.actionStacks },
  );
  const alerts = useWorkflowAlerts(settings.input, true);
  const labels = {
    targets: nodes,
    stack: settings.stack?.name ?? 'Stack unavailable',
    policy: settings.policy?.name ?? 'Backup policy unavailable',
  };
  const issue =
    workflow.version !== version
      ? 'The workflow changed. Close this dialog and review it again.'
      : settings.issue ||
        nodes.issue ||
        stepIssues(
          saved.nodes,
          nodes.targetIssue,
          saved.graph,
          saved.parallelism,
          stackId,
          stepContracts(saved.nodes, nodes.options),
        ).find(Boolean) ||
        (history.history.isError
          ? 'Run history unavailable.'
          : !alerts.ready
            ? 'Check the workflow alert rules.'
            : undefined);
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open && !settings.busy) close();
      }}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>Run {saved.name} again?</DialogTitle>
          <DialogDescription>
            Start a new run from the first step using the current saved configuration. This repeats completed actions.
          </DialogDescription>
        </DialogHeader>
        <DialogBody className="space-y-3">
          {run.definition?.version !== version && (
            <p className="text-sm font-medium">The workflow has changed since this run.</p>
          )}
          <ol className="list-decimal space-y-1 pl-5 text-sm">
            {saved.nodes.map((node, index) => (
              <li key={index}>
                {nodeTitle(node)} <span className="text-muted-foreground">· {describe(node, labels)}</span>
              </li>
            ))}
          </ol>
          {issue && (
            <p role="status" className="text-sm text-muted-foreground">
              {issue}
            </p>
          )}
        </DialogBody>
        <DialogFooter>
          {!settings.busy && (
            <Button asChild variant="link">
              <Link onClick={operation?.close} to={'/workflows/edit/' + id + '/#config'}>
                Review workflow
              </Link>
            </Button>
          )}
          <Button variant="outline" disabled={settings.busy} onClick={close}>
            Cancel
          </Button>
          <Button disabled={settings.busy || !!issue || !settings.ready} onClick={() => settings.startRun(onStarted)}>
            {settings.starting ? 'Starting…' : 'Run workflow'}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
