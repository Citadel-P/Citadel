import { memo, type ReactNode } from 'react';
import { byteTransform } from '@/lib/bytes.helper';
import type { PullLayer, useStreamProgress } from '@/lib/hooks';
import { AlertMessage } from './alert-message';
import { PolicyFindings } from './policy-findings';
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
  stackRollback: { label: 'Rollback stages', steps: stackSteps('Rollback') },
};
export type DockerOperation = keyof typeof operations | 'swarmService';

function progressLabel(operation: DockerOperation, message?: string) {
  if (message === 'Submitting Stack deployment to Docker...') {
    return operation === 'stackRollback' ? 'Restoring the selected release…' : 'Deploying services to Docker…';
  }
  return message?.slice(0, 160) || 'Waiting for Docker…';
}

type Progress = ReturnType<typeof useStreamProgress>;

// Only simplify confirmed receipts. In particular, keep "Rollout in progress" verbatim.
const policyReceipt =
  /^(Stack applied|Stack rolled back|Deployment applied|Service rollout completed) with (\d+) policy findings?\.$/;

export const DockerTaskProgress = memo(function DockerTaskProgress({
  operation,
  output,
  stage,
  reportedFailure,
  logs,
  policyFindings,
  warnings,
  layers,
  isPending,
  error,
  completionMessage,
}: { operation?: DockerOperation; output?: ReactNode } & Pick<
  Progress,
  | 'stage'
  | 'reportedFailure'
  | 'warnings'
  | 'policyFindings'
  | 'logs'
  | 'layers'
  | 'isPending'
  | 'error'
  | 'completionMessage'
>) {
  const receipt = completionMessage?.match(policyReceipt);
  const result = receipt ? `${receipt[1]} successfully.` : completionMessage;
  const details = warnings.filter((message) => message !== completionMessage);
  const notices =
    !operation || operation === 'swarmService'
      ? logs.filter((log) => log.severity === 'info').map((log) => log.message)
      : [];
  const stepper = operation && operation !== 'swarmService' && operations[operation];
  const current = logs.at(-1);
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
      {error && (
        <AlertMessage type="error" defaultExpanded>
          <span role="alert" className="font-medium wrap-anywhere text-foreground">
            {error}
          </span>
        </AlertMessage>
      )}
      {!error && result && !output && (
        <p role="status" className="text-sm wrap-anywhere">
          {result}
        </p>
      )}
      {operation === 'swarmService' && progress === 'active' && (
        <TaskProgress
          label={
            current?.severity === 'warning' || current?.severity === 'info'
              ? 'Waiting for Docker Swarm…'
              : current?.message || 'Preparing the service…'
          }
        />
      )}
      {stepper && progress && (
        <div className="space-y-3">
          <StepIndicator
            steps={stepper.steps}
            label={stepper.label}
            currentStep={stage ?? stepper.steps[0].id}
            progress={progress}
          />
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
                label={progressLabel(operation, current?.severity === 'warning' ? undefined : current?.message)}
              />
            ))}
        </div>
      )}
      <PolicyFindings findings={policyFindings} reportedCount={receipt ? Number(receipt[2]) : undefined} />
      {details.length > 0 && (
        <AlertMessage type="warning" defaultExpanded>
          <details open>
            <summary className="cursor-pointer font-medium text-status-warning-foreground">
              {details.length} {details.length === 1 ? 'warning' : 'warnings'}
            </summary>
            <ul className="mt-1 max-h-40 overflow-auto space-y-1 wrap-anywhere text-foreground">
              {details.map((message) => (
                <li key={message}>{message}</li>
              ))}
            </ul>
          </details>
        </AlertMessage>
      )}
      {notices.length > 0 && (
        <AlertMessage type="info" title="Notice" defaultExpanded>
          <div className="whitespace-pre-wrap wrap-anywhere">{notices.join('\n')}</div>
        </AlertMessage>
      )}
      {output ?? (hasDetails && <TechnicalLogs logs={logs} live={isPending} failed={!!error} />)}
    </div>
  );
});
