import { useState, useEffect } from 'react';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import { formatRunDuration } from '@/lib/date-time';
import { StateBadge } from '@/components/custom/state-badge';
import { WorkflowAlertResult } from './alerts';
import { WorkflowMembership } from './definitions';
import { Link } from 'react-router';
import type { WorkflowRunView } from '@/api/generated/api.types';
import { useWorkflowRunsGroup } from './hooks/useWorkflowRunsGroup';
import { CitadelIcons } from '@/lib/icons';
import { Button } from '@/components/ui/button';

export function ActiveStackWorkflow({ stackId }: { stackId: string }) {
  const { history } = useWorkflowRunsGroup({ activeStackId: stackId });
  const run = history.data?.data.find((r) => r.stackId === stackId && r.status === 'Running');
  if (!run || history.isError) return <WorkflowMembership stackId={stackId} />;
  return (
    <Button variant="ghost" size="icon" className="size-8 text-primary" asChild>
      <Link
        aria-label="View active workflow"
        title={run.definition?.name ?? 'Back up and deploy'}
        to={'/workflows?run=' + run.id}>
        <CitadelIcons.Workflow className="size-4" />
      </Link>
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

export function RunDetails({ run, cancel, pending }: { run: WorkflowRunView; cancel: () => void; pending: boolean }) {
  return (
    <div className="space-y-2 px-4 py-3 text-sm">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <h3 className="font-medium">Run details</h3>
        <RunStatus value={run.status} />
        <p className="mr-auto text-muted-foreground">
          {run.trigger === 'Event' ? 'Script event' : (run.trigger ?? 'Manual')} · Started{' '}
          <ProfileTimestamp value={run.startedAt} />
          {(run.status === 'Running' || run.finishedAt) && (
            <>
              {' '}
              · <Elapsed start={run.startedAt} end={run.finishedAt} />
            </>
          )}
        </p>
        {run.status === 'Running' && (
          <Button
            size="sm"
            variant="outline"
            aria-describedby="workflow-cancel-note"
            disabled={pending || run.cancelRequested}
            onClick={cancel}>
            {run.cancelRequested ? 'Cancellation requested' : 'Cancel run'}
          </Button>
        )}
      </div>
      {run.status === 'Running' && (
        <p id="workflow-cancel-note" className="text-xs text-muted-foreground">
          Cancellation skips remaining steps. Running actions may finish.
        </p>
      )}
      {run.status === 'Running' && run.step === 'Delay' && run.resumeAt && (
        <p>
          Resumes <ProfileTimestamp value={run.resumeAt} />
        </p>
      )}
      {run.reason && <p role="status">{run.reason}</p>}
      <WorkflowAlertResult run={run} />
      <details>
        <summary className="cursor-pointer text-muted-foreground">Run ID and results</summary>
        <dl className="mt-2 space-y-2 break-all">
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
      </details>
    </div>
  );
}
