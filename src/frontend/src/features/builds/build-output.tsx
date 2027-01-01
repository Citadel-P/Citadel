import { BuildRunStatus, type BuildRunView } from '@/api/generated/api.types';
import type { LogEntry, LogViewerProps } from '@/components/custom/log-viewer';
import { OperationOutput, TaskProgress } from '@/components/custom/task-progress';
import { StepIndicator } from '@/components/custom/step-indicator';
import { Button } from '@/components/ui/button';
import { buildActivity } from './build-run-logs';
import { useBuildRunLogs } from './hooks/useBuildRunLogs';

export function BuildOutput({
  id,
  running,
  failed,
  lineLink,
  progress,
}: {
  id: string;
  running: boolean;
  failed: boolean;
  lineLink?: LogViewerProps['lineLink'];
  progress?: BuildRunView;
}) {
  // The Runs sheet also needs the run group after completion for retention deletes.
  const { logs, logViewerEntries, pushStarted } = useBuildRunLogs(id, running || !!progress);
  const unavailable = logs.isError || (!!logs.data && logs.data.data.runId !== id);
  return (
    <>
      {running && progress && (
        <BuildProgress
          run={progress}
          logs={unavailable ? [] : logViewerEntries}
          pushStarted={!unavailable && pushStarted}
        />
      )}
      <OperationOutput
        logs={unavailable ? [] : logViewerEntries}
        live={running}
        failed={failed}
        lineLink={running ? undefined : lineLink}
        emptyMessage={
          unavailable
            ? 'Logs unavailable.'
            : logs.isLoading
              ? 'Loading logs…'
              : running
                ? 'Waiting for build logs…'
                : 'No saved build output.'
        }>
        {unavailable && (
          <Button size="xs" variant="outline" onClick={() => void logs.refetch()}>
            Retry logs
          </Button>
        )}
      </OperationOutput>
    </>
  );
}

function BuildProgress({ run, logs, pushStarted }: { run: BuildRunView; logs: LogEntry[]; pushStarted: boolean }) {
  const publishing = run.registryId && run.status === BuildRunStatus.Running && pushStarted;
  const queued = run.status === BuildRunStatus.Queued;
  const preparing = run.status === BuildRunStatus.Preparing;
  const stage = queued ? 'queue' : preparing ? 'prepare' : publishing ? 'publish' : 'build';
  const activity = queued
    ? 'Waiting for a build worker'
    : preparing
      ? 'Preparing build'
      : publishing
        ? 'Pushing image'
        : buildActivity(logs);
  return (
    <div className="space-y-3">
      <StepIndicator
        label="Build stages"
        progress="active"
        currentStep={stage}
        steps={[
          { id: 'queue', title: 'Queue' },
          { id: 'prepare', title: 'Prepare' },
          { id: 'build', title: 'Build' },
          { id: 'publish', title: 'Publish', skipped: !run.registryId },
        ]}
      />
      <TaskProgress label={activity} />
    </div>
  );
}
