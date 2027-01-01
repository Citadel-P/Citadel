import { Link } from 'react-router';
import { Play } from 'lucide-react';
import type { WorkflowRunView } from '@/api/generated/api.types';
import { lazy, Suspense, useCallback, useState } from 'react';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import { Button } from '@/components/ui/button';
import Loader from '@/components/ui/loader';
import { ReceiptOutput, useOperationLogs } from '@/components/custom/receipt-output';
import { OperationOutput } from '@/components/custom/task-progress';
import { emptyTail, mergeOutput, type OutputFrame } from './output';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { useRead } from '@/lib/hooks';
import { Elapsed, RunStatus } from './runs';
import { nodeState } from './graph';
import type { useNodeTargets } from './targets';
import { cn } from '@/lib/utils';
import { defaultNodes, registry, progress, type Node } from './nodes';

export type Labels = {
  trigger?: string;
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

const RunCanvas = lazy(() => import('./canvas').then((m) => ({ default: m.RunCanvas })));

function operationId(run: WorkflowRunView, node: Node, index: number) {
  if (node.kind === 'Backup') return run.backupRunId;
  if (node.kind === 'Deploy') return run.operationId;
  return run.nodeOperations?.[String(index)];
}

function stepStatus(run: WorkflowRunView, node: Node, index: number) {
  if (!run.definition && (node.kind === 'Backup' || node.kind === 'Deploy' || node.kind === 'Health'))
    return nodeState(node.kind, run);
  return progress(index, run);
}

export function RunSteps({ run, labels }: { run: WorkflowRunView; labels: Labels }) {
  const [picked, setPicked] = useState<number>();
  const nodes = run.definition?.nodes ?? defaultNodes;
  const states = nodes.map((node, i) => stepStatus(run, node, i));
  const active = states.findIndex((state) => state === 'Running' || state === 'Cancelling');
  const failed = states.findIndex((state) => state === 'Failed' || state === 'Unconfirmed');
  const last = states.reduce((index, state, i) => (state === 'Skipped' || state === 'Waiting' ? index : i), -1);
  const selected = picked ?? (active >= 0 ? active : failed >= 0 ? failed : Math.max(0, last));
  const node = nodes[selected];
  if (!node) return null;
  const step = run.steps?.[selected];
  const state = states[selected];
  const log = operationId(run, node, selected);
  const title = registry[node.kind].title;
  return (
    <div className="grid border-t text-sm lg:grid-cols-[18rem_minmax(0,1fr)]">
      <ol
        aria-label="Workflow steps"
        className="min-w-0 space-y-1 bg-muted/20 p-2 max-lg:max-h-64 max-lg:overflow-auto lg:border-r">
        <li className="flex items-center gap-2 px-2 py-3">
          <Play className="size-4 text-muted-foreground" />
          <span className="mr-auto">{run.trigger && run.trigger !== 'Manual' ? run.trigger : 'Manual start'}</span>
          <RunStatus value="Succeeded" />
        </li>
        {nodes.map((n, index) => {
          const { title, Icon } = registry[n.kind];
          const id = operationId(run, n, index);
          return (
            <li
              key={index}
              className={cn('rounded-md hover:bg-muted', selected === index && 'bg-muted ring-1 ring-border')}>
              <button
                type="button"
                className="flex w-full items-center gap-2 p-2 text-left"
                aria-pressed={index === selected}
                onClick={() => setPicked(index)}>
                <Icon className="size-4 shrink-0 text-muted-foreground" />
                <span className="min-w-0 flex-1">
                  <span className="block font-medium">
                    {index + 1}. {title}
                  </span>
                  <span className="block truncate text-xs text-muted-foreground">{describe(n, labels)}</span>
                </span>
                <RunStatus value={states[index]} />
              </button>
              {id && (
                <Link
                  className="ml-8 block pb-2 text-xs text-primary hover:underline"
                  to={'/activities?view=operations&operation=' + encodeURIComponent(id)}>
                  {run.definition ? 'View logs' : n.kind === 'Deploy' ? 'View deployment logs' : 'View backup logs'}
                </Link>
              )}
            </li>
          );
        })}
      </ol>
      <div className="min-w-0">
        {run.definition && (
          <Suspense fallback={<Loader />}>
            <RunCanvas run={run} labels={labels} selected={selected} onSelect={setPicked} />
          </Suspense>
        )}
        <section className="min-w-0 space-y-3 border-t p-4" aria-label="Step details">
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="font-medium">
              {selected + 1}. {title}
            </h3>
            <RunStatus value={state} />
            {step?.startedAt && (
              <span className="text-xs text-muted-foreground">
                <ProfileTimestamp value={step.startedAt} /> · <Elapsed start={step.startedAt} end={step.finishedAt} />
              </span>
            )}
            {picked !== undefined && run.status === 'Running' && (
              <Button variant="outline" size="sm" className="ml-auto" onClick={() => setPicked(undefined)}>
                Follow active step
              </Button>
            )}
          </div>
          {step?.reason && (
            <p role="status" className="wrap-anywhere">
              {step.reason}
            </p>
          )}
          {step?.resumeAt && state === 'Running' && (
            <p>
              Resumes <ProfileTimestamp value={step.resumeAt} />
            </p>
          )}
          {log ? (
            <StepOutput
              key={node.kind + ':' + log}
              id={log}
              status={state}
              finishedAt={step?.finishedAt ?? run.finishedAt}
              node={node}
            />
          ) : (
            !step?.reason && (
              <p className="text-muted-foreground">
                {state === 'Waiting'
                  ? 'Waiting for this step to start.'
                  : node.kind === 'Delay'
                    ? describe(node, labels)
                    : node.kind === 'Health' && run.healthyAt
                      ? 'Fresh health checks verified.'
                      : state === 'Running'
                        ? 'Waiting for output…'
                        : 'No operation output for this step.'}
              </p>
            )
          )}
        </section>
      </div>
    </div>
  );
}

function StepOutput({
  id,
  status,
  finishedAt,
  node,
}: {
  id: string;
  status: string;
  finishedAt?: string | null;
  node: Node;
}) {
  const [denied, setDenied] = useState(false);
  const running = status === 'Running' || status === 'Cancelling';
  if (denied) return <p role="status">Logs unavailable.</p>;
  if (node.kind === 'Script' || node.kind === 'Backup') {
    if (running) return <LiveOutput id={id} node={node} />;
    return (
      <SavedOutput id={id} script={node.kind === 'Script' ? node.scriptId : undefined} failed={status === 'Failed'} />
    );
  }
  return (
    <DeploymentOutput
      id={id}
      status={status}
      running={running}
      finishedAt={finishedAt}
      remove={() => setDenied(true)}
    />
  );
}

function DeploymentOutput({
  id,
  status,
  finishedAt,
  running,
  remove,
}: {
  id: string;
  status: string;
  finishedAt?: string | null;
  running: boolean;
  remove: () => void;
}) {
  const output = useOperationLogs({ id, finishedAt }, running, 0, remove);
  return <ReceiptOutput output={output} status={status} running={running} />;
}

function SavedOutput({ id, script, failed }: { id: string; script?: string; failed: boolean }) {
  const options = { retry: false, meta: { suppressErrorToast: true }, gcTime: 0, refetchOnMount: 'always' as const };
  const scriptLogs = useRead('getScriptRunLogs', { id: script ?? '', runId: id }, { ...options, enabled: !!script });
  const backupLogs = useRead('getBackupRunLogs', { id }, { ...options, enabled: !script });
  const read = script ? scriptLogs : backupLogs;
  const unavailable = read.isError || (!!read.data && read.data.data.runId !== id);
  return (
    <OperationOutput
      live={false}
      failed={failed}
      logs={unavailable ? '' : (read.data?.data.logs ?? '')}
      emptyMessage={
        read.isLoading ? 'Loading logs…' : unavailable ? 'Logs unavailable.' : 'No saved output for this step.'
      }>
      {unavailable && (
        <Button size="xs" variant="outline" onClick={() => void read.refetch()}>
          Retry logs
        </Button>
      )}
    </OperationOutput>
  );
}

// Keep the ephemeral tail out of the query cache. The parent swaps in the
// authorized, saved log once the workflow reports this step has settled.
function LiveOutput({ id, node }: { id: string; node: Extract<Node, { kind: 'Script' | 'Backup' }> }) {
  const [tail, setTail] = useState(emptyTail);
  const { generation } = tail;
  const kind = node.kind;
  const receive = useCallback(
    (output: OutputFrame) => {
      if (output.id !== id || output.kind !== kind) return;
      setTail((previous) => (previous.generation === generation ? mergeOutput(previous, output) : previous));
    },
    [id, kind, generation],
  );
  const { isConnected, retryJoin } = useRealtimeGroup({
    groupName: node.kind === 'Script' ? 'script-output:' + node.scriptId + ':' + id : 'backup-output:' + id,
    setupEventListeners: useCallback((hub) => hub.on('RunOutputUpdated', receive), [receive]),
    removeEventListeners: useCallback(
      (hub) => {
        hub.off('RunOutputUpdated', receive);
        setTail((previous) => (previous.generation === generation ? { ...emptyTail, generation } : previous));
      },
      [receive, generation],
    ),
  });
  return (
    <OperationOutput
      logs={isConnected ? (tail.truncated ? '[Earlier output omitted]\n' : '') + tail.logs : ''}
      live={isConnected}
      failed={false}
      emptyMessage={
        isConnected
          ? tail.recovering
            ? 'Recovering live output…'
            : 'Waiting for output…'
          : 'Live output unavailable. Saved logs will appear when this step finishes.'
      }>
      {retryJoin && (
        <Button variant="outline" size="xs" onClick={retryJoin}>
          Reconnect
        </Button>
      )}
    </OperationOutput>
  );
}
