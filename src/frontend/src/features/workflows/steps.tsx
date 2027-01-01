import { isLifecycle } from './nodes';
import { Elapsed } from '@/components/custom/timestamp';
import { useCallback, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { BuildOutput } from '@/features/builds/build-output';
import { SheetLinkActions } from '@/components/custom/sheet-link-actions';
import type { LogViewerProps } from '@/components/custom/log-viewer';
import { Ban, CheckCircle2, Circle, CircleAlert, CircleX, LoaderCircle, SkipForward } from 'lucide-react';
import type { WorkflowRunView } from '@/api/generated/api.types';
import { ProfileTimestamp } from '@/components/custom/timestamp';
import { Button } from '@/components/ui/button';
import { AlertMessage } from '@/components/custom/alert-message';
import { resolveBadgeTone } from '@/components/custom/status-resolver';
import { statusIconClass } from '@/components/custom/status-tone';
import { ReceiptOutput, useOperationLogs } from '@/components/custom/receipt-output';
import { OperationOutput } from '@/components/custom/task-progress';
import { emptyTail, mergeOutput, type OutputFrame } from './output';
import { useRealtimeGroup } from '@/hooks/useRealtimeGroup';
import { useRead } from '@/lib/hooks';
import { RunStatus } from './runs';
import { nodeState } from './graph';
import { cn } from '@/lib/utils';
import { defaultNodes, nodeTitle, progress, describe, type Labels, type Node } from './nodes';

export function operationId(run: WorkflowRunView, node: Node, index: number) {
  if (isLifecycle(node) || node.kind === 'GitSync') return;
  if (node.kind === 'Backup') return run.backupRunId;
  if (node.kind === 'Deploy') return run.operationId;
  return run.nodeOperations?.[String(index)];
}

export function stepStatus(run: WorkflowRunView, node: Node, index: number) {
  if (
    !run.definition &&
    !run.steps?.[index] &&
    (node.kind === 'Backup' || node.kind === 'Deploy' || node.kind === 'Health')
  )
    return nodeState(node.kind, run);
  return progress(index, run);
}

export function useStepSelection(run: WorkflowRunView, initial?: number) {
  const nodes = run.definition?.nodes ?? defaultNodes;
  const [picked, pick] = useState(initial);
  const states = nodes.map((node, i) => stepStatus(run, node, i));
  const active = states.findIndex((state) => state === 'Running' || state === 'Cancelling');
  // Match the dispatcher's terminal priority. An uncertain mutation needs
  // review before retrying, even if an earlier parallel branch failed.
  const uncertain = states.indexOf('Unconfirmed');
  const failed = uncertain >= 0 ? uncertain : states.indexOf('Failed');
  const last = states.reduce((index, state, i) => (state === 'Skipped' || state === 'Waiting' ? index : i), -1);
  const following = picked === undefined || !nodes[picked];
  const selected = following ? (active >= 0 ? active : failed >= 0 ? failed : Math.max(0, last)) : picked;
  return { nodes, states, selected, following, pick, failed };
}

function StepIcon({ status }: { status: string }) {
  const spinning = status === 'Running' || status === 'Cancelling';
  const Icon = spinning
    ? LoaderCircle
    : status === 'Succeeded'
      ? CheckCircle2
      : status === 'Failed'
        ? CircleX
        : status === 'Unconfirmed'
          ? CircleAlert
          : status === 'Cancelled'
            ? Ban
            : status === 'Skipped'
              ? SkipForward
              : Circle;
  return (
    <span title={status} className="shrink-0">
      <Icon
        aria-hidden
        className={cn(
          'size-4',
          statusIconClass[resolveBadgeTone(status, 'run')],
          spinning && 'motion-safe:animate-spin',
        )}
      />
      <span className="sr-only">{status}</span>
    </span>
  );
}

export function WorkflowExecution({
  run,
  labels,
  selection,
  path,
  line,
}: {
  run: WorkflowRunView;
  labels: Labels;
  selection: ReturnType<typeof useStepSelection>;
  path: string;
  line?: number;
}) {
  const { nodes, states, selected, pick, following } = selection;
  const list = useRef<HTMLOListElement>(null);
  useLayoutEffect(() => {
    const container = list.current;
    const item = container?.children[selected];
    if (!container || !item) return;
    // Keep the selected step visible without scrolling the surrounding page or sheet.
    const showSelected = () => {
      const { top, bottom } = container.getBoundingClientRect();
      const row = item.getBoundingClientRect();
      if (row.top < top) container.scrollTop += row.top - top - 8;
      else if (row.bottom > bottom) container.scrollTop += row.bottom - bottom + 8;
    };
    showSelected();
    const observer = new ResizeObserver(showSelected);
    observer.observe(container);
    return () => observer.disconnect();
  }, [selected]);
  const lineLink = useMemo(() => ({ path: path + '&step=' + (selected + 1), line }), [path, selected, line]);
  const node = nodes[selected];
  if (!node) return null;
  const state = states[selected];
  const step = run.steps?.[selected];
  const output = step?.output;
  const snapshotCount =
    output?.kind === 'Backup' ? output.snapshotCount : (run.snapshotCount ?? run.snapshotIds.length);
  const verifiedAt = output?.kind === 'Health' ? output.verifiedAt : run.healthyAt;
  const log = operationId(run, node, selected);
  const outputs =
    output?.kind === 'Build' || output?.kind === 'GitSync'
      ? Object.entries(output).filter(([name, value]) => name !== 'kind' && value != null)
      : Object.entries(output?.kind === 'Script' ? (output.outputs ?? {}) : {});
  const issue =
    step?.reason ||
    ((state === 'Failed' || state === 'Unconfirmed') && (run.cursor == null || run.cursor === selected)
      ? run.reason
      : undefined);
  const title = nodeTitle(node);

  return (
    <div className="grid min-w-0 text-sm md:min-h-64 md:grid-cols-[17rem_minmax(0,1fr)]">
      <ol
        ref={list}
        aria-label="Workflow steps"
        className="min-w-0 space-y-1 overflow-y-auto bg-muted/20 p-2 max-md:max-h-48 max-md:border-b md:max-h-[52dvh] md:border-r">
        {nodes.map((n, index) => {
          const timing = run.steps?.[index];
          return (
            <li key={timing?.id ?? index}>
              <button
                type="button"
                className={cn(
                  'flex w-full items-center gap-2 rounded-md px-2 py-2.5 text-left hover:bg-muted',
                  selected === index && 'bg-muted ring-1 ring-border',
                )}
                aria-pressed={selected === index}
                onClick={() => pick(index)}>
                <StepIcon status={states[index]} />
                <span className="min-w-0 flex-1">
                  <span className="block font-medium">
                    {index + 1}. {nodeTitle(n)}
                  </span>
                  <span className="block truncate text-xs text-muted-foreground" title={describe(n, labels)}>
                    {describe(n, labels)}
                  </span>
                </span>
                {timing?.startedAt && (
                  <span className="text-xs text-muted-foreground">
                    <Elapsed start={timing.startedAt} end={timing.finishedAt ?? run.finishedAt} />
                  </span>
                )}
              </button>
            </li>
          );
        })}
      </ol>
      <section className="min-w-0 space-y-3 p-4" aria-label="Step details">
        <div className="group/step flex flex-wrap items-start justify-between gap-2">
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="font-medium">
                {selected + 1}. {title}
              </h3>
              {state !== 'Succeeded' && <RunStatus value={state} />}
              <div className="[@media(hover:hover)]:opacity-0 group-hover/step:opacity-100 focus-within:opacity-100">
                <SheetLinkActions label="step" path={lineLink.path} />
              </div>
            </div>
            <p className="text-xs wrap-anywhere text-muted-foreground">
              {describe(node, labels)}
              {node.kind === 'Backup' && snapshotCount > 0 && (
                <>
                  {' '}
                  · {snapshotCount} {snapshotCount === 1 ? 'snapshot' : 'snapshots'}
                </>
              )}
              {node.kind === 'Health' && state === 'Succeeded' && verifiedAt && (
                <>
                  {' '}
                  · Verified <ProfileTimestamp value={verifiedAt} className="text-xs text-muted-foreground" />
                </>
              )}
              {output?.kind === 'Script' && output.exitCode != null && <> · Exit code {output.exitCode}</>}
            </p>
          </div>
          <div className="flex items-center gap-2 text-xs text-muted-foreground">
            {step?.startedAt && <Elapsed start={step.startedAt} end={step.finishedAt ?? run.finishedAt} />}
            {!following && run.status === 'Running' && (
              <Button variant="outline" size="sm" onClick={() => pick(undefined)}>
                Follow active step
              </Button>
            )}
          </div>
        </div>
        {outputs.length > 0 && (
          <details className="text-sm" key={selected}>
            <summary className="cursor-pointer font-medium">Outputs ({outputs.length})</summary>
            <dl className="mt-2 grid grid-cols-[minmax(0,1fr)_minmax(0,3fr)] gap-2 rounded-md border p-3 text-xs wrap-anywhere">
              {outputs.map(([name, value]) => (
                <div key={name} className="contents">
                  <dt className="text-muted-foreground">{name}</dt>
                  <dd className="font-mono whitespace-pre-wrap">{JSON.stringify(value)}</dd>
                </div>
              ))}
            </dl>
          </details>
        )}
        {issue && (
          <AlertMessage
            type={state === 'Failed' ? 'error' : state === 'Unconfirmed' ? 'warning' : 'info'}
            defaultExpanded>
            {issue}
          </AlertMessage>
        )}
        {log ? (
          <StepOutput
            key={node.kind + ':' + log}
            lineLink={lineLink}
            id={log}
            status={state}
            finishedAt={step?.finishedAt ?? run.finishedAt}
            node={node}
          />
        ) : (
          <StepEvidence
            run={run}
            index={selected}
            lineLink={lineLink}
            node={node}
            state={state}
            labels={labels}
            hasIssue={!!issue}
          />
        )}
      </section>
    </div>
  );
}

type LineLink = LogViewerProps['lineLink'];

// Delay, health checks and Stack actions expose lifecycle timestamps.
// Use only evidence in the authorized run, including on reload.
function StepEvidence({
  run,
  index,
  node,
  state,
  labels,
  lineLink,
  hasIssue,
}: {
  run: WorkflowRunView;
  index: number;
  node: Node;
  state: string;
  labels: Labels;
  lineLink?: LineLink;
  hasIssue: boolean;
}) {
  const step = run.steps?.[index];
  if (state === 'Waiting' || state === 'Skipped' || state === 'Cancelled') {
    if (hasIssue) return null;
    const link = run.definition?.graph?.[index];
    const dependencies = link?.needs
      .map((id) => run.steps?.find((s) => s.id === id))
      .filter((s) => s && s.status !== 'Succeeded');
    const text =
      state === 'Waiting'
        ? 'Waiting for this step to start.'
        : state === 'Cancelled'
          ? 'This step was cancelled.'
          : run.cancelRequested
            ? 'The run was cancelled.'
            : link?.condition === 'Failure' && !dependencies?.length
              ? 'The failure condition was not met.'
              : dependencies?.length
                ? 'Prerequisites did not succeed. ' +
                  dependencies.map((s) => s!.id + ' (' + s!.status + ')').join(', ') +
                  '.'
                : 'This step was skipped.';
    return <p className="text-muted-foreground">{text}</p>;
  }
  if (node.kind !== 'Health' && node.kind !== 'Delay' && !isLifecycle(node) && node.kind !== 'GitSync')
    return hasIssue ? null : (
      <p className="text-muted-foreground">
        {state === 'Running' ? 'Waiting for output…' : 'No saved output for this step.'}
      </p>
    );
  const resume =
    node.kind === 'Delay' ? (step?.resumeAt ?? (run.cursor === index ? run.resumeAt : undefined)) : undefined;
  const logs = [
    {
      timestamp: step?.startedAt ?? undefined,
      message:
        node.kind === 'Health'
          ? 'Check health · ' + labels.stack + ' · ' + describe(node, labels)
          : nodeTitle(node) + ' · ' + describe(node, labels),
    },
  ];
  if (node.kind === 'Health' && state === 'Succeeded' && run.healthyAt)
    logs.push({ timestamp: run.healthyAt, message: 'Fresh health checks verified.' });
  else if (step?.output?.kind === 'GitSync') {
    const { branch, commitSha, changed } = step.output;
    logs.push({
      timestamp: step.finishedAt ?? undefined,
      message: branch + (changed ? ' updated to ' : ' already at ') + commitSha,
    });
  } else if (step?.finishedAt) logs.push({ timestamp: step.finishedAt, message: nodeTitle(node) + ' · ' + state });
  return (
    <>
      {resume && state === 'Running' && (
        <p>
          Resumes <ProfileTimestamp value={resume} />
        </p>
      )}
      <OperationOutput
        lineLink={state === 'Running' || state === 'Cancelling' ? undefined : lineLink}
        logs={logs}
        live={state === 'Running'}
        failed={state === 'Failed'}
      />
    </>
  );
}

function StepOutput({
  lineLink,
  id,
  status,
  finishedAt,
  node,
}: {
  lineLink?: LineLink;
  id: string;
  status: string;
  finishedAt?: string | null;
  node: Node;
}) {
  const [denied, setDenied] = useState(false);
  const running = status === 'Running' || status === 'Cancelling';
  if (denied) return <p role="status">Logs unavailable.</p>;
  if (node.kind === 'Build')
    // Remount on completion to read the persisted tail even if the last live frame was missed.
    return (
      <BuildOutput
        key={running ? 'live' : 'saved'}
        id={id}
        running={running}
        failed={status === 'Failed'}
        lineLink={lineLink}
      />
    );
  if (node.kind === 'Script' || node.kind === 'Backup') {
    if (running) return <LiveOutput id={id} node={node} />;
    return (
      <SavedOutput
        lineLink={lineLink}
        id={id}
        script={node.kind === 'Script' ? node.scriptId : undefined}
        failed={status === 'Failed'}
      />
    );
  }
  return (
    <DeploymentOutput
      lineLink={lineLink}
      id={id}
      status={status}
      running={running}
      finishedAt={finishedAt}
      remove={() => setDenied(true)}
    />
  );
}

function DeploymentOutput({
  lineLink,
  id,
  status,
  finishedAt,
  running,
  remove,
}: {
  lineLink?: LineLink;
  id: string;
  status: string;
  finishedAt?: string | null;
  running: boolean;
  remove: () => void;
}) {
  const output = useOperationLogs({ id, finishedAt }, running, 0, remove);
  return <ReceiptOutput lineLink={lineLink} output={output} status={status} running={running} />;
}

function SavedOutput({
  lineLink,
  id,
  script,
  failed,
}: {
  lineLink?: LineLink;
  id: string;
  script?: string;
  failed: boolean;
}) {
  const options = { retry: false, meta: { suppressErrorToast: true }, gcTime: 0, refetchOnMount: 'always' as const };
  const scriptLogs = useRead('getScriptRunLogs', { id: script ?? '', runId: id }, { ...options, enabled: !!script });
  const backupLogs = useRead('getBackupRunLogs', { id }, { ...options, enabled: !script });
  const read = script ? scriptLogs : backupLogs;
  const unavailable = read.isError || (!!read.data && read.data.data.runId !== id);
  return (
    <OperationOutput
      lineLink={lineLink}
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
