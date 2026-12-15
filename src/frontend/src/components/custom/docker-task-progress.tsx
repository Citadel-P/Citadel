import { memo, useMemo } from 'react';
import { byteTransform } from '@/lib/bytes.helper';
import type { PullLayer, useStreamProgress } from '@/lib/hooks';
import { AlertMessage } from './alert-message';
import { StepIndicator } from './step-indicator';
import { TaskProgress, TechnicalLogs } from './task-progress';

function LayerProgress({ layer }: { layer: PullLayer }) {
  const { current, total, units } = layer.progress ?? {};
  const measured =
    current != null && total != null && Number.isFinite(total) && total > 0 && current >= 0 && current <= total;
  const percent = measured ? Math.floor((current / total) * 100) : undefined;
  const format = (count: number) => (units && units !== 'bytes' ? `${count} ${units}` : byteTransform(count, 1));
  return (
    <TaskProgress label={`${layer.status} · ${layer.id.slice(0, 12)}`} percent={percent}>
      {measured && `${format(current)} / ${format(total)}`}
    </TaskProgress>
  );
}

const PullProgress = memo(function PullProgress({ layers }: { layers: PullLayer[] }) {
  const active = layers.filter((layer) => /^(Downloading|Extracting)$/i.test(layer.status));
  const ready = layers.filter((layer) => /^(Pull complete|Already exists)$/i.test(layer.status)).length;
  const summary = `${ready} of ${layers.length} known layers ready`;
  if (!active.length)
    return (
      <TaskProgress label={ready === layers.length ? 'Finishing image pull' : 'Preparing image layers'}>
        {summary}
      </TaskProgress>
    );
  return (
    <>
      <p className="text-xs text-muted-foreground">
        {summary}
        {active.length > 4 && ` · Showing 4 of ${active.length} active layers`}
      </p>
      {active.slice(0, 4).map((layer) => (
        <LayerProgress key={layer.id} layer={layer} />
      ))}
    </>
  );
});

const stackSteps = (action: string) => [
  { id: 'prepare', title: 'Prepare' },
  { id: 'apply', title: action },
  { id: 'save', title: 'Save' },
];

const operations = {
  pull: {
    label: 'Image pull stages',
    steps: [
      { id: 'prepare', title: 'Prepare' },
      { id: 'pull', title: 'Pull' },
      { id: 'register', title: 'Register' },
    ],
  },
  deploy: {
    label: 'Deployment stages',
    steps: [
      { id: 'image', title: 'Image' },
      { id: 'configure', title: 'Configure' },
      { id: 'apply', title: 'Deploy' },
      { id: 'save', title: 'Save' },
    ],
  },
  stack: { label: 'Stack stages', steps: stackSteps('Deploy') },
  rollback: { label: 'Rollback stages', steps: stackSteps('Rollback') },
};
export type DockerOperation = keyof typeof operations;
type Progress = ReturnType<typeof useStreamProgress>;
export const DockerTaskProgress = memo(function DockerTaskProgress({
  operation,
  stage,
  reportedFailure,
  logs,
  layers,
  isPending,
  error,
  completionMessage,
}: { operation: DockerOperation } & Pick<
  Progress,
  'stage' | 'reportedFailure' | 'logs' | 'layers' | 'isPending' | 'error' | 'completionMessage'
>) {
  const warnings = useMemo(
    () => [
      ...new Set(
        logs.filter((log) => log.severity === 'warning' && log.message !== completionMessage).map((log) => log.message),
      ),
    ],
    [logs, completionMessage],
  );
  const { steps, label } = operations[operation];
  const current = logs.at(-1);
  const result = error || completionMessage;
  const progress = completionMessage
    ? 'complete'
    : reportedFailure
      ? 'failed'
      : isPending && !error
        ? 'active'
        : undefined;
  const hasDetails = logs.length > 1 || (current && current.message !== error && current.message !== completionMessage);
  return (
    <div className="min-w-0 space-y-3 px-4 pb-4">
      {result && (
        <AlertMessage type={error ? 'error' : warnings.length ? 'warning' : 'success'} defaultExpanded>
          <span role={error ? 'alert' : 'status'} className="font-medium wrap-anywhere text-foreground">
            {result}
          </span>
          {!error && (operation === 'stack' || operation === 'rollback') && (
            <p className="text-muted-foreground">
              Health checks may still be running. Check the Services tab for current status.
            </p>
          )}
        </AlertMessage>
      )}
      {progress && (
        <div className="space-y-3 rounded-lg border bg-background px-4 py-3">
          <StepIndicator steps={steps} label={label} currentStep={stage ?? steps[0].id} progress={progress} />
          {progress === 'active' &&
            (stage === 'register' ? (
              <TaskProgress label="Checking the image in Docker inventory..." />
            ) : stage === 'save' ? (
              <TaskProgress
                label={operation === 'deploy' ? 'Saving deployment result...' : 'Saving Stack release...'}
              />
            ) : layers?.length ? (
              <PullProgress layers={layers} />
            ) : (
              <TaskProgress
                label={
                  current?.severity === 'warning' || !current?.message
                    ? 'Waiting for Docker'
                    : current.message.slice(0, 160)
                }
              />
            ))}
        </div>
      )}
      {warnings.length > 0 && (
        <AlertMessage type="warning" title="Warnings" defaultExpanded>
          <ul className="max-h-40 overflow-auto space-y-1 wrap-anywhere">
            {warnings.map((message) => (
              <li key={message}>{message}</li>
            ))}
          </ul>
        </AlertMessage>
      )}
      {hasDetails && <TechnicalLogs logs={logs} live={isPending} />}
    </div>
  );
});
