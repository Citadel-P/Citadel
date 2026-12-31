import type {
  BackupRestoreRunView,
  BackupRunView,
  BuildRunView,
  ResourceCopyProgress,
  ScriptRunView,
} from '@/api/generated/api.types';
import { OperationOutput } from '@/components/custom/task-progress';
import { OperationSheet } from '@/components/custom/task-sheet';
import { RunCancelButton } from '@/components/custom/run-cancel-button';
import { useBackupRunDetail } from '@/hooks/useBackupRunDetail';
import { BuildRunsTab } from '@/features/builds/form/runs';
import { BuildRunRecovery } from '@/features/builds/form/run-recovery';
import { isActiveBuildRun, isTerminalBuildRunStatus } from '@/features/builds/build-run-state';
import { useBuildRunLogs } from '@/features/builds/hooks/useBuildRunLogs';
import { ScriptRunRecovery } from '@/features/scripts/form/run-recovery';
import { useRead } from '@/lib/hooks';
import { OperationScope } from '@/lib/operations';
import { useContext } from 'react';
import { Diagnostic, OperationDetails } from './details';
import { active, failed, type Row } from './model';

const quiet = { retry: false, meta: { suppressErrorToast: true }, refetchOnMount: 'always' as const };

function emptyMessage(loading: boolean, unavailable: boolean, running: boolean) {
  if (unavailable) return 'Logs unavailable.';
  if (loading) return 'Loading logs…';
  return running ? 'Waiting for output…' : 'No saved output for this operation.';
}

export function ScriptDetail({ row, run }: { row: Row; run: ScriptRunView }) {
  const running = run.status === 'Running' || run.status === 'Queued';
  const script = useRead('getScript', { id: run.scriptId }, { ...quiet, enabled: running });
  const logs = useRead(
    'getScriptRunLogs',
    { id: run.scriptId, runId: run.id },
    { ...quiet, cacheRevision: run.finishedAt ?? undefined },
  );
  const unavailable = logs.isError || (!!logs.data && logs.data.data.runId !== run.id);
  const canCancel = running && !script.isFetching && !script.error && script.data?.data.capabilities?.canExecute;
  return (
    <OperationSheet>
      <OperationDetails
        row={row}
        trigger={run.trigger}
        actions={canCancel && <RunCancelButton kind="script" runId={run.id} scriptId={run.scriptId} />}>
        <Diagnostic message={run.errorMessage || (run.exitCode ? 'Exit code ' + run.exitCode : undefined)} />
        {run.cleanupPending && <ScriptRunRecovery run={run} />}
        <OperationOutput
          logs={unavailable ? '' : (logs.data?.data.logs ?? '')}
          live={running}
          failed={failed(row)}
          emptyMessage={emptyMessage(logs.isLoading, unavailable, running)}
        />
      </OperationDetails>
    </OperationSheet>
  );
}

export function BackupDetail({ row, run }: { row: Row; run: BackupRunView | BackupRestoreRunView }) {
  const restoring = 'backupRunId' in run;
  const detail = useBackupRunDetail(run.id, restoring, row.ownerId!);
  const cancellable = active(row) && !(restoring && run.status === 'Processing') && !detail.unavailable;
  const policy = useRead('getBackupPolicy', { id: row.ownerId! }, { ...quiet, enabled: cancellable });
  const canCancel = cancellable && !policy.isFetching && !policy.error && policy.data?.data.capabilities?.canExecute;
  return (
    <OperationSheet>
      <OperationDetails
        row={row}
        trigger={'trigger' in run ? run.trigger : undefined}
        actions={canCancel && <RunCancelButton kind={restoring ? 'restore' : 'backup'} runId={run.id} />}>
        <Diagnostic message={run.errorMessage || run.errorCode} />
        {'warnings' in run &&
          run.warnings?.map((message) => (
            <p key={message} className="text-sm text-status-warning-foreground wrap-anywhere">
              {message}
            </p>
          ))}
        <OperationOutput
          logs={detail.logs ?? ''}
          live={active(row)}
          failed={failed(row)}
          emptyMessage={
            active(row) && !detail.unavailable
              ? 'Saved logs will be available when this run finishes.'
              : emptyMessage(detail.loading, detail.unavailable, active(row))
          }
        />
      </OperationDetails>
    </OperationSheet>
  );
}

export function BuildDetail({ row, run }: { row: Row; run: BuildRunView }) {
  const { close } = useContext(OperationScope)!;
  const running = isActiveBuildRun(run);
  const project = useRead(
    'getBuildProject',
    { id: run.buildProjectId },
    { ...quiet, enabled: running || !row.inspecting },
  );
  if (!row.inspecting && project.isLoading)
    return (
      <OperationSheet>
        <OperationDetails row={row}>
          <p>Loading build…</p>
        </OperationDetails>
      </OperationSheet>
    );
  if (!row.inspecting && project.data && !project.error)
    return <BuildRunsTab resource={project.data.data} operation={{ id: run.id, close }} />;
  const canCancel = !!(running && !project.isFetching && !project.error && project.data?.data.capabilities?.canExecute);
  return <BuildOutput row={row} run={run} canCancel={canCancel} />;
}

function BuildOutput({ row, run, canCancel }: { row: Row; run: BuildRunView; canCancel: boolean }) {
  const { logs, logViewerEntries } = useBuildRunLogs(run.id);
  const running = isActiveBuildRun(run);
  return (
    <OperationSheet>
      <OperationDetails
        row={row}
        trigger={run.trigger}
        actions={canCancel && <RunCancelButton kind="build" runId={run.id} />}>
        <Diagnostic message={run.errorMessage} />
        {isTerminalBuildRunStatus(run.status) && <BuildRunRecovery run={run} />}
        <OperationOutput
          logs={logs.error ? [] : logViewerEntries}
          live={running}
          failed={failed(row)}
          emptyMessage={emptyMessage(logs.isLoading, logs.isError, running)}
        />
      </OperationDetails>
    </OperationSheet>
  );
}

export function CopyDetail({ row, run }: { row: Row; run: ResourceCopyProgress }) {
  const cancellable = active(row) && ['Review', 'Restoring'].includes(run.status);
  const entries = run.restores.map((restore) => ({
    message: [restore.source + ' → ' + restore.target, restore.status, restore.message].filter(Boolean).join(' · '),
    severity: restore.status === 'Failed' ? ('error' as const) : undefined,
  }));
  return (
    <OperationSheet>
      <OperationDetails row={row} actions={cancellable && <RunCancelButton kind="copy" runId={run.id} />}>
        {run.status === 'Review' && <p>Copy start is unconfirmed. Check the original copy dialog before retrying.</p>}
        <OperationOutput
          logs={run.message ? [{ message: run.message }, ...entries] : entries}
          live={active(row)}
          failed={failed(row)}
          emptyMessage="No copy details available."
        />
      </OperationDetails>
    </OperationSheet>
  );
}
