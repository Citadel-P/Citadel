import type { WorkflowRunView } from '@/api/generated/api.types';
import { AlertMessage } from '@/components/custom/alert-message';
import Loader from '@/components/ui/loader';
import { formatRunDuration } from '@/lib/date-time';
import { useRead } from '@/lib/hooks';
import { nodeTitle, registry } from './nodes';

function runIssues(run: WorkflowRunView) {
  const issues = (run.steps ?? []).flatMap((step, index) => {
    if (step.status !== 'Failed' && step.status !== 'Unconfirmed') return [];
    const node = run.definition?.nodes[index];
    const title = node ? nodeTitle(node) : step.id;
    const fallback = step.status === 'Unconfirmed' ? 'Outcome unconfirmed.' : 'No error details were recorded.';
    return [
      {
        label: `Step ${index + 1} · ${title}`,
        reason: step.reason?.trim() || (run.cursor === index && run.reason?.trim()) || fallback,
      },
    ];
  });
  // Graph runs repeat the first failure at run level. Older runs can have
  // only a run-level reason and the type of the failed action.
  const reason = run.reason?.trim();
  if (reason && !issues.some((issue) => issue.reason === reason)) {
    const title = Object.entries(registry).find(([kind]) => kind === run.failedStep)?.[1].title;
    issues.push({ label: title ?? '', reason });
  }
  return issues;
}

export function WorkflowRunActivity({ runId }: { runId: string }) {
  const query = useRead('listWorkflowRuns', { query: { runId } }, { meta: { suppressErrorToast: true } });
  const run = query.isSuccess && query.data.data.find((item) => item.id === runId);
  if (!run || run.status === 'Running') {
    if (query.isFetching) return <Loader />;
    return <p className="text-sm text-muted-foreground">Run details are unavailable for this activity.</p>;
  }

  const failed = run.status === 'Failed';
  const uncertain = run.status === 'Unconfirmed';
  if (failed || uncertain) {
    const issues = runIssues(run);
    return (
      <AlertMessage
        type={failed ? 'error' : 'warning'}
        title={failed ? 'Run errors' : 'Unconfirmed outcome'}
        defaultExpanded>
        {issues.length ? (
          <ul className="list-disc space-y-1 pl-4">
            {issues.map(({ label, reason }, index) => (
              <li key={index}>
                {label && <span className="font-medium">{label} — </span>}
                <span className="whitespace-pre-wrap">{reason}</span>
              </li>
            ))}
          </ul>
        ) : (
          'No further details were recorded. Open the workflow run to review the step logs.'
        )}
      </AlertMessage>
    );
  }

  const elapsed = run.finishedAt ? Date.parse(run.finishedAt) - Date.parse(run.startedAt) : undefined;
  const completed = run.steps?.filter((step) => step.status === 'Succeeded').length;
  return (
    <p className="text-sm text-muted-foreground">
      {run.trigger === 'Event' ? 'Script event' : run.trigger || 'Manual'}
      {!!run.steps?.length &&
        ` · ${completed} of ${run.steps.length} ${run.steps.length === 1 ? 'step' : 'steps'} completed`}
      {elapsed != null && elapsed >= 0 && ' · ' + formatRunDuration(elapsed)}
    </p>
  );
}
