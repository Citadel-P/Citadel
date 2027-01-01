import { canManageAlertEvents } from '@/lib/resource-capabilities';
import { latestAlertEvent } from '@/lib/alert-events';
import { canShowCachedResource } from '@/lib/request-error';
import { serializeData } from '@/lib/serialize-data';
import { ActivityConfiguration, ActivityConfigurationView } from './activity-configuration';
import { TabActions } from './tab-actions';
import { WorkflowRunActivity } from '@/features/workflows/run-activity';
import { EmptyValue } from '@/features/tags/components';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { formatRunDuration } from '@/lib/date-time';
import { Timestamp } from '@/components/custom/timestamp';
import { OperationScope, Operations } from '@/lib/operations';
import { lazy, Suspense, memo, ReactNode, useContext, useCallback, useEffect, useId, useMemo, useState } from 'react';
import { Link } from 'react-router';
import {
  Activity,
  ArrowRight,
  Calendar,
  Check,
  CheckCheck,
  Clock,
  Fingerprint,
  SquareTerminal,
  Zap,
  GitBranch,
  GitCommitHorizontal,
  KeyRound,
  LoaderCircle,
  NotepadText,
  RotateCw,
  Route,
} from 'lucide-react';
import { ResourceType } from '@/api/types';
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from '@/components/ui/sheet';
import { useResourceFilter, useTaskSheet } from '@/lib/atoms';
import { useAlertFeed, usePlatformContext } from '@/lib/context/app-context';
import { ActorCell, TargetCell, ResourceSelectorField } from '@/components/custom/common';
import { StateBadge, isFailedRunStatus } from '@/components/custom/state-badge';
import { useStackReconciliation } from '@/hooks/useWorkloadReconciliation';
import { StackFileComparison } from './stack-file-comparison';
import { useFormDraftKey } from '@/lib/form-drafts';
import { type StreamProgressState, useMutate, useRead, useStreamProgress } from '@/lib/hooks';
import {
  ActivityView,
  AlertEventStatus,
  AlertEventView,
  AlertType,
  ApplyDeploymentInput,
  Ids,
  DeploymentStreamItem,
  PublicActivityEventInfo,
  PullImageInput,
  PullImageStreamItem,
  ResolveInput,
  AuthorizedRegistryView,
  LookupResourceType,
  ActivityStatus,
  ApplyStackInput,
  ScriptProgress,
  BackupRunItemView,
  BackupRunStreamItem,
  BackupRestoreRunStreamItem,
  BackupRestoreStatus,
  RollbackStackInput,
  RunInput,
  ServerBackupsHttpQueueInput,
  RestoreInput,
  StackReleaseStatus,
  StackReleaseSource,
  StackActivitySnapshot,
  StackSource,
  StackStreamItem,
  ScaleSwarmServiceInput,
  SwarmServiceProgressItem,
  NodeAgentProgress,
} from '@/api/generated/api.types';
import { formatActivityEvent, formatActivityTitle } from '@/lib/utils';
import Loader from '../ui/loader';
import { MonacoDiff, MonacoEditor } from '@/lib/monaco';
import { Button } from '@/components/ui/button';
import { SheetClose } from '@/components/ui/sheet';
import { Label } from '@/components/ui/label';
import { DetailSection } from './resource-detail';
import { AlertMessage } from './alert-message';
import { CitadelIcons, OperationsIcon } from '@/lib/icons';
import { useQueryClient } from '@tanstack/react-query';
import { StateIndicator } from './state-indicator';
import { useBackupRunCompletion, useBackupRunDetail } from '@/hooks/useBackupRunDetail';
import { RunCancelButton } from './run-cancel-button';
import { StepIndicator } from './step-indicator';
import { FindingList } from './finding-list';
import { PolicyFindings } from './policy-findings';
import { DockerTaskProgress, type DockerOperation } from './docker-task-progress';
import { BackupRunSheet } from './backup-run-sheet';
import { OperationHeader, OperationSheetFrame, OperationMetadata, OperationField } from './operation-header';
import { SheetLinkActions, WorkflowRunAnchor } from './sheet-link-actions';
import { OperationOutput, TaskLogs } from './task-progress';

interface PullImageParams {
  platformId?: string;
  sourceImageId?: string;
  imageTag: string;
  registryId?: string;
}

type WorkloadTarget = { name: string; platformName?: string | null };
type DeployParams = WorkloadTarget & ApplyDeploymentInput;
type SwarmServiceMutationParams = WorkloadTarget & {
  id: string;
  action: 'apply' | 'scale' | 'force-update';
  replicas?: number;
};
type SwarmNodeAgentParams = {
  platformId: string;
  name: string;
  action: 'install' | 'repair' | 'remove';
};
type StackDeployParams = WorkloadTarget & ApplyStackInput;
type StackRollbackParams = WorkloadTarget & { version?: string } & RollbackStackInput;
type BackupRunParams = { id: string; name: string } & ServerBackupsHttpQueueInput;
type BackupRunLogsParams = {
  id: string;
  name: string;
  trigger: string;
  items: BackupRunItemView[];
};
type BackupRestoreRunParams = { id: string; policyId: string; name: string; canCancel?: boolean } & RestoreInput;
type BackupRestoreRunLogsParams = {
  id: string;
  name: string;
  status: BackupRestoreStatus;
};
type ScriptRunParams = {
  id: string;
  name: string;
  mode: 'run' | 'test';
} & RunInput;

export type TaskSpec =
  | { kind: 'pull'; payload: PullImageParams }
  | { kind: 'deploy'; payload: DeployParams }
  | { kind: 'swarmService'; payload: SwarmServiceMutationParams }
  | { kind: 'swarmNodeAgents'; payload: SwarmNodeAgentParams }
  | { kind: 'activity'; payload: Pick<ActivityView, 'id'> }
  | { kind: 'alertEvent'; payload: Pick<AlertEventView, 'id'> }
  | { kind: 'build'; payload: Record<string, unknown> }
  | { kind: 'stack'; payload: Record<string, unknown> }
  | { kind: 'stackRollback'; payload: StackRollbackParams }
  | { kind: 'backupRun'; payload: BackupRunParams }
  | { kind: 'backupRunLogs'; payload: BackupRunLogsParams }
  | { kind: 'backupRestoreRun'; payload: BackupRestoreRunParams }
  | { kind: 'backupRestoreRunLogs'; payload: BackupRestoreRunLogsParams }
  | { kind: 'scriptRun'; payload: ScriptRunParams };

export interface TaskSheetState {
  open: boolean;
  task?: TaskSpec;
}

interface TaskStreamLayoutProps {
  title?: string;
  refName: string;
  kind: DockerOperation | 'scriptRun' | 'swarmNodeAgents';
  state: StreamProgressState;
  platformName?: string | null;
  stages?: ReactNode;
  actions?: ReactNode;
}

function TaskStreamLayout({ title, refName, kind, state, platformName, stages, actions }: TaskStreamLayoutProps) {
  const operation = useContext(OperationScope);
  if (operation?.renderDetails)
    return operation.renderDetails({
      logs: state.logs,
      error: state.error,
      actions,
      policyFindings: state.policyFindings,
      warnings: state.warnings,
    });
  const dockerProgress = kind === 'scriptRun' || kind === 'swarmNodeAgents' ? undefined : kind;
  const { operationStatus, completionMessage } = state;
  const status =
    operationStatus !== 'Succeeded'
      ? operationStatus
      : kind === 'swarmService' && state.stage === 'Accepted'
        ? 'Accepted'
        : state.warnings.length
          ? 'SucceededWithWarnings'
          : 'Succeeded';
  const failed = !!state.error && operationStatus !== 'Cancelled';
  const output =
    operation && kind !== 'swarmService' ? (
      <OperationOutput
        logs={
          kind === 'pull' && completionMessage && !state.logs.some((entry) => entry.message === completionMessage)
            ? [...state.logs, { message: completionMessage, severity: 'success' }]
            : state.logs
        }
        live={state.isPending}
        failed={failed}
      />
    ) : undefined;
  return (
    <>
      <OperationHeader
        kind={kind}
        name={refName}
        status={status}
        action={title}
        platform={platformName}
        elapsedMs={state.elapsedMs}
        actions={actions}
      />
      {stages}
      {dockerProgress || state.policyFindings.length ? (
        <DockerTaskProgress
          operation={dockerProgress}
          output={output}
          stage={state.stage}
          reportedFailure={state.reportedFailure}
          logs={state.logs}
          policyFindings={state.policyFindings}
          warnings={state.warnings}
          layers={state.layers}
          error={state.error}
          completionMessage={state.completionMessage}
          isPending={state.isPending}
        />
      ) : (
        <div className="pt-0 pb-4 px-4">{output ?? <TaskLogs logs={state.logs} autoScroll enableSearch={false} />}</div>
      )}
    </>
  );
}

type OperationReference = { activityId: string; buildRun?: { id: string; projectId: string } };

export function ActivityOperation({ inSheet = false, ...reference }: OperationReference & { inSheet?: boolean }) {
  const inspect = useContext(Operations)?.inspect;
  const scope = useContext(OperationScope);
  if (!inspect || scope || !reference.activityId) return null;
  return <LinkedOperation {...reference} inSheet={inSheet} inspect={inspect} />;
}

function LinkedOperation({
  activityId,
  buildRun,
  inSheet,
  inspect,
}: OperationReference & {
  inSheet: boolean;
  inspect: (item: import('@/api/generated/api.types').OperationHistoryItem) => void;
}) {
  const { data, error } = useRead(
    'listOperations',
    // A build run has several activity events. Its operation is keyed by the run ID.
    { query: buildRun ? { id: buildRun.id, pageSize: 1 } : { activityId, pageSize: 1 } },
    { retry: false, gcTime: 0, meta: { suppressErrorToast: true } },
  );
  const item = data?.data.items[0];
  if (error || !item) return null;
  if (
    buildRun
      ? item.kind !== 'Build' || item.id !== buildRun.id || item.resourceId !== buildRun.projectId
      : item.activityId !== activityId
  )
    return null;
  const button = (
    <Button
      type="button"
      className="px-0 has-[>svg]:px-0"
      variant="link"
      size={inSheet ? 'xs' : 'sm'}
      onClick={() => inspect(item)}>
      {inSheet && <OperationsIcon aria-hidden className="size-3.5" />}
      {inSheet ? 'View operation' : 'View logs'}
    </Button>
  );
  return inSheet ? <SheetClose asChild>{button}</SheetClose> : button;
}

export function TaskActivityLayout({ activityId }: { activityId: string }) {
  const { data, isLoading, isError } = useRead('getActivity', { id: activityId });

  if (isLoading || isError || !data)
    return (
      <div className="p-8 text-center text-muted-foreground">
        <SheetTitle className="sr-only">Activity</SheetTitle>
        <SheetDescription className="sr-only">
          {isLoading ? 'Loading activity' : 'Activity unavailable'}
        </SheetDescription>
        {isLoading ? <Loader /> : 'Activity unavailable.'}
      </div>
    );
  const activity = data.data;
  const releaseSource = getActivityReleaseSource(activity);
  const info = activity.info;
  const workflowRun =
    info.$type === 'WorkflowRunSucceeded' ||
    info.$type === 'WorkflowRunFailed' ||
    info.$type === 'WorkflowRunCancelled' ||
    info.$type === 'WorkflowRunUnconfirmed'
      ? info
      : undefined;

  return (
    <div className="p-2">
      <SheetHeader className="border-b-0">
        <EventSheetTitle
          title={formatActivityTitle(activity)}
          eventId={activity.id}
          routePrefix="activities"
          eventLabel="activity">
          {['StackApplied', 'StackRollback', 'DeploymentApplied'].includes(activity.eventType) && (
            <ActivityOperation activityId={activity.id} inSheet />
          )}
          {info.$type.startsWith('BuildRun') && 'runId' in info && activity.resourceId && (
            <ActivityOperation
              activityId={activity.id}
              buildRun={{ id: info.runId, projectId: activity.resourceId }}
              inSheet
            />
          )}
          {workflowRun && (
            <SheetClose asChild>
              <WorkflowRunAnchor
                runId={workflowRun.runId}
                className="inline-flex items-center gap-1 text-xs text-primary hover:underline">
                <CitadelIcons.Workflow aria-hidden className="size-3.5" />
                View workflow run
              </WorkflowRunAnchor>
            </SheetClose>
          )}
        </EventSheetTitle>
        <SheetDescription asChild>
          <div
            className={
              releaseSource
                ? 'flex flex-col gap-4 sm:flex-row sm:items-start sm:justify-between'
                : 'flex flex-col gap-3'
            }>
            <div className="flex flex-col gap-3">
              <ActorCell type={activity.actorType} name={activity.actorName} />
              <TargetCell
                resourceType={activity.resourceType}
                resourceId={activity.resourceId ?? ''}
                resourceName={activity.resourceName}
              />
              <RecordedAtCell createdAt={activity.createdAt} />
            </div>
            {releaseSource ? <ReleaseSourceHeader source={releaseSource} /> : null}
          </div>
        </SheetDescription>
      </SheetHeader>

      <div className="p-4 pt-0 pb-2">
        {workflowRun ? (
          <WorkflowRunActivity key={workflowRun.runId} runId={workflowRun.runId} />
        ) : (
          <div className="rounded-lg border p-4">
            <ActivityInfo key={activity.id} activity={activity} />
          </div>
        )}
      </div>
    </div>
  );
}

function AlertHistory({ event }: { event: AlertEventView }) {
  const format = useProfileDateTimeFormatter();
  const explainPackageCheck =
    event.resolvedAt &&
    event.actorType === 'System' &&
    event.type === AlertType.PlatformHostSecurityUpdatesAvailable &&
    (!event.resolutionNote || event.resolutionNote === 'Condition returned to normal.');
  const entries = [{ title: 'Triggered', at: event.createdAt, text: event.message }];
  // Resolving an active event can also set acknowledgedAt in the same operation.
  if (event.acknowledgedAt && event.acknowledgedAt !== event.resolvedAt)
    entries.push({ title: 'Acknowledged', at: event.acknowledgedAt, text: '' });
  if (event.resolvedAt)
    entries.push({
      title: event.actorType === 'System' ? 'Resolved automatically' : 'Resolved',
      at: event.resolvedAt,
      text: event.resolutionNote || 'No resolution note was recorded.',
    });

  return (
    <DetailSection title="Alert history" icon={Clock}>
      <ol aria-label="Alert history" className="ms-1.5">
        {entries.map(({ title, at, text }) => (
          <li key={title} className="group/entry relative border-s ps-4 pb-4 last:border-transparent last:pb-0">
            <span
              aria-hidden
              className="absolute -start-1 top-1.5 size-2 rounded-full bg-muted-foreground ring-4 ring-background group-last/entry:bg-primary"
            />
            <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
              <span className="text-sm font-medium">{title}</span>
              <Timestamp value={at} formatDateTime={format} className="max-w-full text-xs text-muted-foreground" />
            </div>
            {text && <p className="mt-1 text-sm whitespace-pre-wrap [overflow-wrap:anywhere]">{text}</p>}
          </li>
        ))}
      </ol>
      {explainPackageCheck && (
        <p className="text-xs text-muted-foreground">
          Citadel can close this alert when PackageKit reports zero pending security updates. Check the host’s package
          history to confirm whether an update was installed.
        </p>
      )}
    </DetailSection>
  );
}

function WorkflowRunLink({ runId, eventId }: { runId: string; eventId: string }) {
  const { close } = useTaskSheet('Alert');
  // The alert can be shared with a team. Only the initiator's authorized
  // history can confirm that this exact run still exists and is readable.
  const run = useRead('listWorkflowRuns', { query: { runId } }, { meta: { suppressErrorToast: true } });
  if (!run.isSuccess || !run.data.data.some((r) => r.id === runId && r.alertEventId === eventId)) return null;
  return (
    <WorkflowRunAnchor runId={runId} onClick={close} className="w-fit text-primary hover:underline">
      View workflow run
    </WorkflowRunAnchor>
  );
}

function TaskAlertEventLayout({ alertEventId }: { alertEventId: string }) {
  const { data, isLoading, error } = useRead('getAlertEvent', { id: alertEventId });
  const { liveAlertEvents } = useAlertFeed();
  const profile = useRead('getCurrentProfile');
  const { mutateAsync: acknowledgeAlertEvents, isPending: isAcknowledging } = useMutate('acknowledgeAlertEvents');
  const { mutateAsync: resolveAlertEvents, isPending: isResolving } = useMutate('resolveAlertEvents');

  if (isLoading) return <Loader />;

  const event =
    data?.data && canShowCachedResource(error) ? latestAlertEvent(data.data, liveAlertEvents[data.data.id]) : undefined;
  if (!event) {
    return <div className="p-8 text-center text-muted-foreground">Alert event not found.</div>;
  }

  const canManage = canManageAlertEvents(profile.data?.data.authorization, event);
  const canAcknowledge = canManage && event.status === AlertEventStatus.Active;
  const canResolve = canManage && event.status !== AlertEventStatus.Resolved;

  const handleAcknowledge = async () => {
    const input: Ids = { ids: [event.id] };
    await acknowledgeAlertEvents({ data: input });
  };

  const handleResolve = async () => {
    const input: ResolveInput = { ids: [event.id], resolutionNote: null };
    await resolveAlertEvents({ data: input });
  };

  return (
    <div className="p-2">
      <SheetHeader>
        <EventSheetTitle
          title={formatActivityEvent(event.type)}
          eventId={event.id}
          routePrefix="alerts"
          eventLabel="alert"
        />
        <SheetDescription asChild>
          <div className="flex flex-col gap-3">
            <TargetCell
              resourceType={event.resourceType}
              resourceId={event.resourceId ?? ''}
              resourceName={event.resourceName}
              resourcePath={event.resourcePath}
            />
            {event.type.startsWith('Workflow') && typeof event.info?.WorkflowRunId === 'string' && (
              <WorkflowRunLink runId={event.info.WorkflowRunId} eventId={event.id} />
            )}
            <div className="flex flex-row gap-4">
              <AlertEventActions
                status={event.status}
                canAcknowledge={canAcknowledge}
                canResolve={canResolve}
                isAcknowledging={isAcknowledging}
                isResolving={isResolving}
                onAcknowledge={handleAcknowledge}
                onResolve={handleResolve}
              />

              {event.actorType && event.actorName && <ActorCell type={event.actorType} name={event.actorName} />}
            </div>
          </div>
        </SheetDescription>
      </SheetHeader>

      <div className="space-y-4 p-4 pt-0 pb-2">
        <AlertHistory event={event} />
        <MonacoEditor
          value={serializeData(event.info)}
          filename={`alert-event-info-${event.id}.json`}
          className="my-0 mx-0 min-h-55"
          title="Info"
          readOnly
          folding
        />
      </div>
    </div>
  );
}

function SpecViewer({ spec, title, resourceId }: { spec: unknown; title?: string; resourceId: string | null }) {
  return (
    <MonacoEditor
      value={serializeData(spec)}
      filename={`inspect-${resourceId}.yaml`}
      className="my-0 mx-0 min-h-55"
      title={title}
      readOnly
      folding
    />
  );
}

function EventSheetTitle({
  title,
  eventId,
  routePrefix,
  eventLabel,
  children,
}: {
  title: string;
  eventId: string;
  routePrefix: 'alerts' | 'activities';
  eventLabel: 'alert' | 'activity';
  children?: ReactNode;
}) {
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1.5 pr-8">
      <SheetTitle className="truncate">{title}</SheetTitle>
      <SheetLinkActions label={eventLabel} path={`/${routePrefix}/${encodeURIComponent(eventId)}`}>
        {children}
      </SheetLinkActions>
    </div>
  );
}

type InfoOf<T extends PublicActivityEventInfo['$type']> = Extract<PublicActivityEventInfo, { $type: T }>;

type ActivityInfoRendererMap = {
  [K in PublicActivityEventInfo['$type']]?: (info: InfoOf<K>, activity: ActivityView) => React.ReactNode;
};

function InlineDetail({ label, value }: { label: string; value: ReactNode }) {
  return (
    <p className="text-sm text-muted-foreground">
      <span className="font-medium text-foreground">{label}:</span> {value}
    </p>
  );
}

function RequestedCommand({ command }: { command: string }) {
  return <InlineDetail label="Requested command" value={formatActivityEvent(command)} />;
}

function MessageAlerts({
  type,
  title,
  messages = [],
}: {
  type: 'warning' | 'info';
  title: string;
  messages?: string[];
}) {
  if (messages.length === 0) return null;
  return (
    <div className="flex flex-col">
      {messages.map((message, index) => (
        <AlertMessage key={`${message}-${index}`} type={type} title={title} className="my-1" defaultExpanded>
          <span className="whitespace-pre-wrap break-words">{message}</span>
        </AlertMessage>
      ))}
    </div>
  );
}

function FindingsAlert({
  findings = [],
  runtime = false,
  truncated = false,
}: {
  findings?: string[];
  runtime?: boolean;
  truncated?: boolean;
}) {
  if (!findings.length && !truncated) return null;
  const label = runtime ? 'Runtime' : 'Policy';
  const count = findings.length;
  return (
    <AlertMessage
      type="warning"
      title={`${label} ${count === 1 && !truncated ? 'finding' : 'findings'} · ${count}${truncated ? '+' : ''}`}
      className="my-1"
      defaultExpanded>
      <FindingList reasons={findings} />
      {truncated && <p className="mt-2">Additional findings were omitted.</p>}
    </AlertMessage>
  );
}

function StackResultAlerts({
  result,
  activity,
}: {
  result: InfoOf<'StackApplied' | 'StackRollback'>['result'];
  activity: ActivityView;
}) {
  const failed = activity.status === ActivityStatus.Failure;
  const showSummary =
    result.message && (failed || (activity.status === ActivityStatus.Warning && !result.warnings?.length));
  return (
    <div className="flex flex-col">
      {showSummary && (
        <AlertMessage type={failed ? 'error' : 'warning'} className="my-1" defaultExpanded>
          <span className="whitespace-pre-wrap break-words">{result.message}</span>
        </AlertMessage>
      )}
      <FindingsAlert findings={result.warnings} />
      <MessageAlerts type="info" title="Notice" messages={result.notices} />
    </div>
  );
}

function renderPolicyEvaluation(info: InfoOf<'DeploymentPolicyEvaluated' | 'StackPolicyEvaluated'>) {
  return (
    <div className="flex flex-col gap-3">
      <RequestedCommand command={info.action} />
      {info.outcome && <InlineDetail label="Outcome" value={info.outcome} />}
      <FindingsAlert findings={info.findings} />
    </div>
  );
}

function renderRuntimeFindings(
  info: InfoOf<
    'DeploymentRuntimeFindingsChanged' | 'StackRuntimeFindingsChanged' | 'SwarmServiceRuntimeFindingsChanged'
  >,
) {
  return (
    <div className="flex flex-col gap-3">
      <InlineDetail label="Policy revision" value={info.revision} />
      <FindingsAlert findings={info.findings} truncated={info.truncated} runtime />
      {!info.findings.length && !info.truncated && (
        <AlertMessage type="success" defaultExpanded>
          The runtime check found no policy violations.
        </AlertMessage>
      )}
    </div>
  );
}

function renderOperationRejected(
  info: InfoOf<'DeploymentOperationRejected' | 'StackOperationRejected'>,
  activity: ActivityView,
) {
  return (
    <div className="flex flex-col gap-3">
      <RequestedCommand command={info.action} />
      <ActivityAlertZone info={info} activity={activity} expanded title="Rejected" />
    </div>
  );
}

function renderSwarmServiceCompleted(
  info: InfoOf<'SwarmServiceApplied' | 'SwarmServiceScaled' | 'SwarmServiceForceUpdated'>,
) {
  return (
    <div className="flex flex-col gap-3">
      {info.$type === 'SwarmServiceApplied' && info.spec && (
        <ActivityConfiguration
          kind="workload"
          value={info.spec}
          previous={info.previousSpec}
          applied
          title="Applied configuration"
        />
      )}
      {info.$type === 'SwarmServiceScaled' && <InlineDetail label="Replicas" value={info.replicas} />}
      <MessageAlerts type="warning" title="Warning" messages={info.warnings} />
      <MessageAlerts type="info" title="Notice" messages={info.notices} />
      {info.$type !== 'SwarmServiceScaled' && info.warnings.length === 0 && !info.notices?.length && (
        <p className="text-sm text-muted-foreground">Completed without warnings.</p>
      )}
    </div>
  );
}

function overrideChanges(info: Pick<InfoOf<'DeploymentSecurityOverridesChanged'>, 'reason' | 'previous' | 'current'>) {
  return (
    <div className="space-y-3">
      {info.reason && <InlineDetail label="Reason" value={info.reason} />}
      <MonacoDiff original={info.previous} modified={info.current} format="yaml" title="Workload override changes" />
    </div>
  );
}

function renderRename(resource: string, { oldName, newName }: { oldName: string; newName: string }) {
  return (
    <span className="text-sm text-muted-foreground">
      {resource} renamed from <b>{oldName}</b> to <b>{newName}</b>.
    </span>
  );
}

const WorkflowActivity = lazy(() => import('@/features/workflows/activity'));

function workflowConfiguration(info: InfoOf<'WorkflowCreated' | 'WorkflowUpdated' | 'WorkflowDeleted'>) {
  if (!info.snapshot)
    return <p className="text-sm text-muted-foreground">The saved configuration is unavailable for this activity.</p>;
  return (
    <Suspense fallback={<Loader />}>
      <WorkflowActivity event={info.$type} snapshot={info.snapshot} />
    </Suspense>
  );
}

const activityInfoRenderers: ActivityInfoRendererMap = {
  WorkflowCreated: workflowConfiguration,
  WorkflowUpdated: workflowConfiguration,
  WorkflowDeleted: workflowConfiguration,
  DashboardCreated: (info) => (
    <div className="flex flex-col gap-4">
      <p>Visibility · {info.visibility}</p>
      {info.configuration && (
        <ActivityConfiguration kind="dashboard" value={info.configuration} title="Initial configuration" />
      )}
    </div>
  ),

  DashboardUpdated: (info) =>
    info.previousConfiguration && info.configuration ? (
      <ActivityConfiguration
        kind="dashboard"
        previous={info.previousConfiguration}
        value={info.configuration}
        title="Configuration changes"
      />
    ) : (
      <p>Changed · {info.changes.join(', ')}</p>
    ),

  DashboardSharingChanged: (info) => <p>Visibility · {info.visibility}</p>,
  DashboardDeleted: (info) => (
    <div className="flex flex-col gap-4">
      <p>Visibility at deletion · {info.visibility}</p>
      {info.configuration && (
        <ActivityConfiguration kind="dashboard" value={info.configuration} title="Deleted configuration" />
      )}
    </div>
  ),

  InstanceHomeDashboardChanged: (info) => <p>Instance home · {info.dashboardName ?? 'No instance default'}</p>,
  InstanceConfigurationUpdated: (info) => (
    <MonacoDiff
      original={{ configuration: info.previousConfiguration, mfaPolicy: info.previousMfaPolicy }}
      modified={{ configuration: info.configuration, mfaPolicy: info.mfaPolicy }}
      format="yaml"
      title="Configuration changes"
    />
  ),
  InstanceToolChanged: (info, activity) => (
    <div className="space-y-1 text-sm">
      <p className="font-medium">
        {info.action} {info.tool}
      </p>
      {activity.status === 'Success' ? (
        <p className="text-muted-foreground">
          {info.previousVersion ?? '—'} → {info.version ?? '—'}
        </p>
      ) : (
        <>
          {info.previousVersion && <p>Previous version · {info.previousVersion}</p>}
          {info.version && <p>Requested version · {info.version}</p>}
        </>
      )}
      <p>{info.outcome}</p>
    </div>
  ),
  InstanceRestarted: (info) => <InstanceRestartDetails info={info} />,
  UpdateChecksChanged: (info) => (
    <MonacoDiff
      original={{ updateChecksEnabled: info.previousUpdateChecksEnabled }}
      modified={{ updateChecksEnabled: info.updateChecksEnabled }}
      format="yaml"
      title="Update-check settings"
    />
  ),
  UpdateDiscovered: (info) => (
    <p className="text-sm">
      Citadel {info.version} is available.{' '}
      <a className="underline" href={info.releaseUrl} target="_blank" rel="noreferrer">
        Release notes
      </a>
    </p>
  ),

  BackupPolicyCreated: (info) => (
    <ActivityConfiguration kind="backup" value={info.policy} title="Initial configuration" />
  ),
  BackupPolicyUpdated: (info) => (
    <ActivityConfiguration
      kind="backup"
      previous={info.oldPolicy}
      value={info.newPolicy}
      title="Configuration changes"
    />
  ),

  BackupRunQueued: (info) => <BackupRunActivityDetails info={info} />,
  BackupRunStarted: (info) => <BackupRunActivityDetails info={info} />,
  BackupRunCompleted: (info) => <BackupRunActivityDetails info={info} />,
  DeploymentUpdated: (info) => (
    <ActivityConfiguration
      kind="workload"
      previous={info.oldDeployment}
      value={info.newDeployment}
      title="Configuration changes"
    />
  ),

  DeploymentCreated: (info) => (
    <ActivityConfiguration kind="workload" value={info.deployment} title="Initial configuration" />
  ),

  DeploymentDuplicated: (info) => (
    <div className="flex flex-col gap-4 text-sm text-muted-foreground">
      <DuplicateSource source={info.source} />
      <ActivityConfiguration kind="workload" value={info.deployment} title="Duplicated configuration" />
    </div>
  ),

  SwarmServiceDuplicated: (info) => (
    <div className="flex flex-col gap-4 text-sm text-muted-foreground">
      <DuplicateSource source={info.source} />
      <ActivityConfiguration kind="workload" value={info.service} title="Duplicated configuration" />
    </div>
  ),

  SwarmServiceCreated: (info) => (
    <ActivityConfiguration kind="workload" value={info.service} title="Initial configuration" />
  ),
  SwarmServiceUpdated: (info) => (
    <ActivityConfiguration
      kind="workload"
      previous={info.oldService}
      value={info.newService}
      title="Configuration changes"
    />
  ),
  SwarmServiceDeleted: (info) => (
    <ActivityConfiguration kind="workload" value={info.service} title="Deleted configuration" />
  ),
  SwarmServiceAdopted: (info) => (
    <div className="flex flex-col gap-4 text-sm text-muted-foreground">
      <ActivityConfiguration kind="workload" value={info.service} title="Adopted configuration" />
      <KeyValueBlock label="Existing service" value={info.dockerServiceId} />
    </div>
  ),
  SwarmServiceRenamed: (info) => renderRename('Swarm service', info),

  DeploymentAdopted: (info) => (
    <div className="flex flex-col gap-4 text-sm text-muted-foreground">
      <ActivityConfiguration kind="workload" value={info.deployment} title="Adopted configuration" />
      <KeyValueBlock label="Existing container" value={`${info.containerName} (${info.containerId})`} />
    </div>
  ),

  DeploymentDeleted: (info) => (
    <ActivityConfiguration kind="workload" value={info.deployment} title="Deleted configuration" />
  ),

  DeploymentApplied: (info, activity) => (
    <div className="flex flex-col gap-4 text-sm text-muted-foreground">
      <ActivityAlertZone info={info} activity={activity} expanded />
      {info.deployment && (
        <ActivityConfiguration
          kind="workload"
          value={info.deployment.spec}
          previous={info.result.previousSpec}
          applied
          title={activity.status === ActivityStatus.Failure ? 'Attempted configuration' : 'Applied configuration'}
        />
      )}
      {activity.status === ActivityStatus.Success && !!info.result.containerIds?.length && (
        <KeyValueBlock
          label={info.result.containerIds.length === 1 ? 'Container ID' : 'Container IDs'}
          value={info.result.containerIds}
        />
      )}
    </div>
  ),

  DeploymentPolicyEvaluated: renderPolicyEvaluation,
  StackPolicyEvaluated: renderPolicyEvaluation,
  DeploymentRuntimeFindingsChanged: renderRuntimeFindings,
  StackRuntimeFindingsChanged: renderRuntimeFindings,
  SwarmServiceRuntimeFindingsChanged: renderRuntimeFindings,
  DeploymentOperationRejected: renderOperationRejected,
  DeploymentDegraded: (info) => <span className="text-sm text-muted-foreground">{info.reason}</span>,

  DeploymentRenamed: (info) => renderRename('Deployment', info),

  ServiceAccountCreated: (info) => (
    <ActivityConfiguration kind="access" value={info.account} title="Initial access configuration" />
  ),
  ServiceAccountUpdated: (info) => (
    <ActivityConfiguration kind="access" previous={info.oldAccount} value={info.newAccount} title="Access changes" />
  ),
  ServiceAccountRenamed: (info) => renderRename('Service Account', info),

  UserCreated: (info) => <ActivityConfiguration kind="access" value={info.user} title="Initial access configuration" />,

  UserUpdated: (info) => (
    <div className="flex flex-col gap-4">
      <ActivityConfiguration kind="access" previous={info.oldUser} value={info.newUser} title="Access changes" />
      {info.passwordChanged && <KeyValueBlock label="Password" value="Changed" />}
    </div>
  ),

  UserRenamed: (info) => renderRename('User', info),

  UserDeleted: (info) => <ActivityConfiguration kind="access" value={info.user} title="Deleted access configuration" />,

  TeamCreated: (info) => <ActivityConfiguration kind="access" value={info.team} title="Initial access configuration" />,

  TeamUpdated: (info) => (
    <ActivityConfiguration kind="access" previous={info.oldTeam} value={info.newTeam} title="Access changes" />
  ),

  TeamRenamed: (info) => renderRename('Team', info),

  TeamDeleted: (info) => <ActivityConfiguration kind="access" value={info.team} title="Deleted access configuration" />,

  RoleCreated: (info) => (
    <ActivityConfiguration kind="access" value={info.role} title="Initial permission configuration" />
  ),

  RoleUpdated: (info) => (
    <ActivityConfiguration kind="access" previous={info.oldRole} value={info.newRole} title="Permission changes" />
  ),

  RoleRenamed: (info) => renderRename('Role', info),

  RoleDeleted: (info) => (
    <ActivityConfiguration kind="access" value={info.role} title="Deleted permission configuration" />
  ),

  DeploymentStarted: (info) => <KeyValueBlock label="Container id" value={info.containerIds} />,
  DeploymentStopped: (info) => <KeyValueBlock label="Container id" value={info.containerIds} />,
  DeploymentPaused: (info) => <KeyValueBlock label="Container id" value={info.containerIds} />,

  StackCreated: (info, activity) => (
    <StackSnapshot stack={info.stack} activity={activity} title="Initial configuration" />
  ),
  StackDuplicated: (info, activity) => (
    <div className="flex flex-col gap-4 text-sm text-muted-foreground">
      <DuplicateSource source={info.source} />
      <StackSnapshot stack={info.stack} activity={activity} title="Duplicated configuration" />
    </div>
  ),
  StackImported: (info, activity) => (
    <div className="flex flex-col gap-4 text-sm text-muted-foreground">
      <StackSnapshot stack={info.stack} activity={activity} title="Imported configuration" />
      <KeyValueBlock label="Compose project" value={info.projectName} />
      <KeyValueBlock label="Imported services" value={info.serviceNames} />
    </div>
  ),
  StackUpdated: (info, activity) => {
    const release = info.newStack?.stackRelease;
    const source = info.newStack?.stackSource;
    const files = source === StackSource.Host ? release?.hostFileSave : undefined;
    const counts = typeof files?.saved === 'number' && (
      <div className="flex flex-col gap-4 text-sm text-muted-foreground">
        <KeyValueBlock label="Host files saved" value={String(files.saved)} />
        {files.linkFailed && <KeyValueBlock label="New files" value="Saved on the host but not linked to this Stack" />}
        {files.settingsFailed && <KeyValueBlock label="Stack settings" value="Not saved" />}
        {files.unsaved > 0 && <KeyValueBlock label="Unsaved" value={String(files.unsaved)} />}
        {files.uncertain > 0 && <KeyValueBlock label="Unconfirmed" value={String(files.uncertain)} />}
      </div>
    );
    const moved = info.oldStack.stackRelease?.platformId !== info.newStack.stackRelease?.platformId;
    const original = stackSettings(info.oldStack, moved);
    const modified = stackSettings(info.newStack, moved);
    if (original.composeFile != null || modified.composeFile != null)
      return <ActivityConfiguration kind="stack" value={modified} previous={original} title="Configuration changes" />;
    const settings = stackSettingsDiff(original, modified);
    const attachmentNotice = release?.attachmentSettingsChanged && (
      <p className="text-sm text-muted-foreground">Attachments were updated without changing their text.</p>
    );
    if (files?.hasDiff || release?.hasFileChanges) {
      const partial = files?.unsaved > 0 || files?.uncertain > 0 || files?.settingsFailed || files?.linkFailed;
      return (
        <div className="flex min-w-0 flex-col gap-4">
          {partial && counts}
          {attachmentNotice}
          <StackActivityFiles
            activity={activity}
            source={source}
            title="Configuration changes"
            comparing
            fallback={!partial && counts}>
            {settings}
          </StackActivityFiles>
        </div>
      );
    }
    if (counts || attachmentNotice)
      return (
        <>
          {counts}
          {attachmentNotice}
          {settings}
        </>
      );
    if (settings) return settings;
    return (
      <p className="text-sm text-muted-foreground">
        {source === StackSource.Host
          ? 'This activity contains no details about which Host settings changed.'
          : 'No file or configuration diff is available for this activity.'}
      </p>
    );
  },

  StackApplied: renderStackResult,
  StackRollback: renderStackResult,
  StackOperationRejected: renderOperationRejected,
  StackOperationUnconfirmed: (info) => <KeyValueBlock label={info.action} value={info.reason} />,
  StackDegraded: (info) => <span className="text-sm text-muted-foreground">{info.reason}</span>,
  StackDriftDetected: (info) => <span className="text-sm text-muted-foreground">{info.reason}</span>,
  StackDriftResolved: (info) => <KeyValueBlock label="Resolved drift fingerprint" value={info.previousFingerprint} />,
  StackStarted: (info) => <KeyValueBlock label="Container IDs" value={info.containerIds} />,
  StackStopped: (info) => <KeyValueBlock label="Container IDs" value={info.containerIds} />,
  StackPaused: (info) => <KeyValueBlock label="Container IDs" value={info.containerIds} />,
  StackWebhookReceived: (info) => <WebhookActivityDetails info={info} />,

  StackRenamed: (info) => renderRename('Stack', info),
  StackDeleted: (info, activity) => (
    <StackSnapshot stack={info.stack} activity={activity} title="Deleted configuration" />
  ),

  BuildCreated: (info) => (
    <div className="flex flex-col gap-4">
      {info.source && <DuplicateSource source={info.source} />}
      <ActivityConfiguration kind="build" value={info.build} title="Initial configuration" />
    </div>
  ),

  BuildUpdated: (info) => (
    <ActivityConfiguration kind="build" previous={info.oldBuild} value={info.newBuild} title="Saved configuration" />
  ),

  BuildRenamed: (info) => renderRename('Build', info),

  BuildDeleted: (info) => <ActivityConfiguration kind="build" value={info.build} title="Deleted configuration" />,

  BuildRunQueued: (info) => <BuildRunActivityDetails info={info} status="Queued" />,

  BuildRunStarted: (info) => <BuildRunActivityDetails info={info} status="Started" />,

  BuildRunSucceeded: (info) => <BuildRunActivityDetails info={info} status="Succeeded" />,

  BuildRunFailed: (info) => <BuildRunActivityDetails info={info} status={info.status} />,

  BuildRunTimedOut: (info) => <BuildRunActivityDetails info={info} status="Timed out" />,

  ScriptRunCleanupResolved: (info) => (
    <KeyValueBlock
      label="Cleanup resolution"
      value={[
        `Run ID: ${info.runId}`,
        `Attempt: ${info.attemptId}`,
        `Resolution notes: ${info.reason}`,
        'Operator acknowledgment recorded. The run result is unchanged; execution was not retried.',
      ]}
    />
  ),

  BuildRunCleanupResolved: (info) => (
    <KeyValueBlock
      label="Cleanup resolution"
      value={[
        `Run ID: ${info.runId}`,
        `Attempt: ${info.attemptId}`,
        `Docker daemon: ${info.daemonId}`,
        `Previous Agent identity: ${info.previousAuthorityId}`,
        `Replacement Agent identity: ${info.replacementAuthorityId}`,
        `Resolution notes: ${info.reason}`,
        'Operator acknowledgment recorded. The build result is unchanged; execution was not retried.',
      ]}
    />
  ),

  BuildRunCancelled: (info) => <BuildRunActivityDetails info={info} status="Cancelled" />,

  BuildWebhookReceived: (info) => <WebhookActivityDetails info={info} />,

  ScriptWebhookReceived: (info) => <WebhookActivityDetails info={info} />,

  BackupPolicyWebhookReceived: (info) => <WebhookActivityDetails info={info} />,

  BuildAgentPoolCreated: (info, activity) => (
    <SpecViewer spec={info.pool} resourceId={activity.resourceId} title="Initial configuration" />
  ),

  BuildAgentPoolUpdated: (info) => (
    <MonacoDiff original={info.oldPool} modified={info.newPool} format="yaml" title="Configuration changes" />
  ),

  BuildAgentPoolRenamed: (info) => renderRename('Build pool', info),

  BuildAgentPoolDeleted: (info, activity) => (
    <SpecViewer spec={info.pool} resourceId={activity.resourceId} title="Deleted configuration" />
  ),

  BuildAgentPoolTested: (info) => (
    <div className="flex flex-col gap-3 text-sm text-muted-foreground">
      <div className="inline-flex items-center gap-2 text-foreground">
        <StateIndicator value={info.status} kind="buildAgentPoolValidation" />
        <span>{info.status}</span>
      </div>
      {info.message ? <span>{info.message}</span> : null}
    </div>
  ),

  AlertRuleUpdated: (info) => (
    <MonacoDiff original={info.oldRule} modified={info.newRule} format="json" title="Configuration changes" />
  ),

  AlertRuleCreated: (info, activity) => (
    <SpecViewer spec={info.alertRule} resourceId={activity.resourceId} title="Initial configuration" />
  ),

  AlertRuleRenamed: (info) => renderRename('Alert rule', info),

  PlatformCreated: (info, activity) => (
    <SpecViewer spec={info.platform} resourceId={activity.resourceId} title="Initial configuration" />
  ),

  DeploymentSecurityOverridesChanged: overrideChanges,
  StackSecurityOverridesChanged: overrideChanges,
  SwarmServiceSecurityOverridesChanged: overrideChanges,
  PlatformProtectionsChanged: (info) =>
    info.previous?.restrictLimits || info.policy?.restrictLimits ? (
      <ActivityConfiguration
        kind="protections"
        previous={info.previous}
        value={info.policy}
        title="Protection changes"
      />
    ) : (
      <MonacoDiff original={info.previous} modified={info.policy} format="yaml" title="Protection changes" />
    ),

  PlatformDeleted: (info, activity) => (
    <SpecViewer spec={info.platform} resourceId={activity.resourceId} title="Deleted configuration" />
  ),

  PlatformConnected: (info) => (
    <span className="text-sm text-muted-foreground">
      Platform changed from <b>{info.previousStatus}</b> to <b>{info.platform.status}</b>.
    </span>
  ),

  PlatformDisconnected: (info) => (
    <span className="text-sm text-muted-foreground">
      Platform changed from <b>{info.previousStatus}</b> to <b>{info.platform.status}</b>.
    </span>
  ),

  PlatformAvailabilityChanged: (info) => (
    <MonacoDiff original={info.previous} modified={info.current} format="yaml" title="Availability changes" />
  ),
  PlatformRenamed: (info) => renderRename('Platform', info),

  PlatformNodeAgentLifecycle: (info) => (
    <div className="flex flex-col gap-1 text-sm text-muted-foreground">
      <span>
        <b>{info.kind}</b> operation {info.state.toLowerCase()}.
      </span>
      {info.message ? <span>{info.message}</span> : null}
      <span className="font-mono text-xs">{info.operationId}</span>
    </div>
  ),

  RegistryCreated: (info, activity) => (
    <SpecViewer spec={info.registry} resourceId={activity.resourceId} title="Initial configuration" />
  ),

  RegistryUpdated: (info) => (
    <MonacoDiff original={info.oldRegistry} modified={info.newRegistry} format="json" title="Configuration changes" />
  ),

  RegistryDeleted: (info, activity) => (
    <SpecViewer spec={info.registry} resourceId={activity.resourceId} title="Deleted configuration" />
  ),

  RegistryRenamed: (info) => renderRename('Container Registry', info),

  GitRepoCreated: (info, activity) => (
    <SpecViewer spec={info.gitRepo} resourceId={activity.resourceId} title="Initial configuration" />
  ),

  GitRepoUpdated: (info) => (
    <MonacoDiff original={info.oldGitRepo} modified={info.newGitRepo} format="json" title="Configuration changes" />
  ),

  GitRepoDeleted: (info, activity) => (
    <SpecViewer spec={info.gitRepo} resourceId={activity.resourceId} title="Deleted configuration" />
  ),

  GitRepoRenamed: (info) => renderRename('Git Repository', info),

  GitRepoCloned: (info, activity) => (
    <div className="flex flex-col gap-4 text-sm text-muted-foreground">
      <SpecViewer spec={info.gitRepo} resourceId={activity.resourceId} title="Cloned configuration" />
      <ActivityAlertZone info={info} activity={activity} expanded />
    </div>
  ),

  GitRepoPulled: (info, activity) => (
    <div className="flex flex-col gap-4 text-sm text-muted-foreground">
      <SpecViewer spec={info.gitRepo} resourceId={activity.resourceId} title="Pulled configuration" />
      <ActivityAlertZone info={info} activity={activity} expanded />
    </div>
  ),
  GitRepoWebhookReceived: (info) => <WebhookActivityDetails info={info} />,

  SwarmServiceWebhookReceived: (info) => <WebhookActivityDetails info={info} />,
  SwarmServiceApplied: renderSwarmServiceCompleted,
  SwarmServiceScaled: renderSwarmServiceCompleted,
  SwarmServiceForceUpdated: renderSwarmServiceCompleted,
  SwarmServiceOperationFailed: (info, activity) => (
    <div className="flex flex-col gap-3">
      <RequestedCommand command={info.kind} />
      <ActivityAlertZone info={info} activity={activity} expanded title="Failed" />
      {info.spec && <ActivityConfiguration kind="workload" value={info.spec} title="Attempted configuration" />}
      <MessageAlerts type="warning" title="Warning" messages={info.warnings} />
      <MessageAlerts type="info" title="Notice" messages={info.notices} />
    </div>
  ),

  OidcProviderCreated: (info, activity) => (
    <SpecViewer spec={info.provider} resourceId={activity.resourceId} title="Initial configuration" />
  ),

  OidcProviderUpdated: (info) => (
    <MonacoDiff original={info.oldProvider} modified={info.newProvider} format="json" title="Configuration changes" />
  ),

  OidcProviderRenamed: (info) => renderRename('OIDC provider', info),

  OidcProviderDeleted: (info, activity) => (
    <SpecViewer spec={info.provider} resourceId={activity.resourceId} title="Deleted configuration" />
  ),

  ScriptCreated: (info) => (
    <div className="flex flex-col gap-4">
      {info.source && <DuplicateSource source={info.source} />}
      <ActivityConfiguration kind="script" value={info.script} title="Initial configuration" />
    </div>
  ),

  ScriptUpdated: (info) => (
    <ActivityConfiguration
      kind="script"
      previous={info.oldScript}
      value={info.newScript}
      title="Configuration changes"
    />
  ),

  ScriptRenamed: (info) => renderRename('Script', info),

  ScriptDeleted: (info) => <ActivityConfiguration kind="script" value={info.script} title="Deleted configuration" />,

  ScriptRunQueued: (info) => <ScriptRunDetails info={info} status="Queued" />,

  ScriptRunStarted: (info) => <ScriptRunDetails info={info} status="Started" />,

  ScriptRunSucceeded: (info) => <ScriptRunDetails info={info} status="Succeeded" />,

  ScriptRunFailed: (info) => <ScriptRunDetails info={info} status="Failed" />,

  ScriptRunTimedOut: (info) => <ScriptRunDetails info={info} status="Timed out" />,

  ScriptRunCancelled: (info) => <ScriptRunDetails info={info} status="Cancelled" />,

  ScriptRunRejected: (info) => <ScriptRunDetails info={info} status="Rejected" />,
};

function DuplicateSource({ source }: { source: Extract<PublicActivityEventInfo, { source: unknown }>['source'] }) {
  return (
    <div className="flex items-center gap-2">
      <span>Duplicated from</span>
      <TargetCell
        resourceType={source.resourceType}
        resourceId={source.resourceId}
        resourceName={source.resourceName}
      />
    </div>
  );
}

export function ActivityAlertZone({
  info,
  activity,
  title,
  date,
  action,
  expanded,
}: {
  info: PublicActivityEventInfo | null | undefined;
  activity: Pick<ActivityView, 'status'> | null | undefined;
  title?: string;
  date?: Date | number | string;
  action?: ReactNode;
  expanded?: boolean;
}) {
  if (!activity || !info) return null;
  if (!(activity.status === ActivityStatus.Failure || activity.status === ActivityStatus.Warning)) return null;
  if (
    activity.status === ActivityStatus.Warning &&
    (info.$type === 'StackApplied' || info.$type === 'StackRollback') &&
    info.result.warnings?.length
  ) {
    const message = info.result.message;
    return (
      <PolicyFindings
        title={title}
        date={date}
        findings={info.result.warnings}
        expanded={!!expanded}
        context={message && !/^Stack (deployment|rollback) completed\.$/.test(message) ? message : undefined}
      />
    );
  }
  if ('findings' in info && info.findings.length) {
    const runtime = 'truncated' in info;
    return (
      <PolicyFindings
        type={activity.status === ActivityStatus.Failure ? 'error' : 'warning'}
        date={date}
        title={runtime ? 'Runtime security check' : title}
        findings={info.findings}
        truncated={runtime && info.truncated}
        expanded={!!expanded}
      />
    );
  }
  return (
    <AlertMessage
      title={title}
      date={date}
      action={action}
      defaultExpanded={expanded}
      type={activity.status === ActivityStatus.Failure ? 'error' : 'warning'}>
      <span className="whitespace-pre-wrap break-words">
        {activityAlertText(info) || formatActivityEvent(info.$type)}
      </span>
    </AlertMessage>
  );
}

function activityAlertText(info: PublicActivityEventInfo) {
  if ('reason' in info) return info.reason;
  if (!('result' in info)) return;
  const warnings = info.$type === 'StackApplied' || info.$type === 'StackRollback' ? (info.result.warnings ?? []) : [];
  return [info.result?.message, ...warnings].filter(Boolean).join('\n');
}

function KeyValueBlock({ label, value }: { label: string; value: string | string[] | null | undefined }) {
  return (
    <div className="flex flex-col gap-2 text-sm text-muted-foreground">
      <span className="text-sm font-medium text-foreground">{label}</span>

      <div className="border p-2 rounded-lg">
        {Array.isArray(value) ? (
          value.length > 0 ? (
            <ul className="list-disc pl-4 space-y-1 wrap-anywhere">
              {value.map((item, index) => (
                <li key={`${item}-${index}`}>{item}</li>
              ))}
            </ul>
          ) : (
            <EmptyValue />
          )
        ) : value ? (
          <span>{value}</span>
        ) : (
          <EmptyValue />
        )}
      </div>
    </div>
  );
}

function ScriptRunDetails({ info, status }: { info: any; status: string }) {
  const details = [
    `Status: ${status}`,
    `Run ID: ${info.runId}`,
    `Trigger: ${info.trigger}`,
    info.exitCode !== undefined && info.exitCode !== null ? `Exit code: ${info.exitCode}` : null,
    info.durationMs !== undefined && info.durationMs !== null ? `Duration: ${formatDurationMs(info.durationMs)}` : null,
    info.reason ? `Reason: ${info.reason}` : null,
    info.errorMessage ? `Error: ${info.errorMessage}` : null,
  ].filter(Boolean) as string[];

  return <KeyValueBlock label="Run details" value={details} />;
}

function BuildRunActivityDetails({
  info,
  status,
}: {
  info: InfoOf<
    | 'BuildRunQueued'
    | 'BuildRunStarted'
    | 'BuildRunSucceeded'
    | 'BuildRunFailed'
    | 'BuildRunTimedOut'
    | 'BuildRunCancelled'
  >;
  status: string;
}) {
  return (
    <div className="space-y-4">
      {'errorMessage' in info && info.errorMessage && (
        <AlertMessage type="error" defaultExpanded className="whitespace-pre-wrap wrap-anywhere">
          {info.errorMessage}
        </AlertMessage>
      )}
      <OperationMetadata>
        <OperationField icon={Activity} label="Status">
          <StateBadge kind="run" value={status === 'Started' ? 'Running' : status} label={status} />
        </OperationField>
        <OperationField icon={Zap} label="Trigger">
          {info.trigger}
        </OperationField>
        {'durationMs' in info && info.durationMs != null && (
          <OperationField icon={Clock} label="Duration">
            {formatRunDuration(info.durationMs)}
          </OperationField>
        )}
        {'exitCode' in info && info.exitCode != null && (
          <OperationField icon={SquareTerminal} label="Exit code">
            {info.exitCode}
          </OperationField>
        )}
        {'imageDigest' in info && info.imageDigest && (
          <OperationField icon={Fingerprint} label="Image digest">
            <code className="text-xs">{info.imageDigest}</code>
          </OperationField>
        )}
      </OperationMetadata>
    </div>
  );
}

function formatDurationMs(value: unknown) {
  const ms = Number(value);
  if (!Number.isFinite(ms)) return String(value);
  if (ms < 1000) return `${ms} ms`;
  return `${(ms / 1000).toFixed(1)} s`;
}

function WebhookActivityDetails({
  info,
}: {
  info:
    | InfoOf<'GitRepoWebhookReceived'>
    | InfoOf<'StackWebhookReceived'>
    | InfoOf<'BuildWebhookReceived'>
    | InfoOf<'ScriptWebhookReceived'>
    | InfoOf<'BackupPolicyWebhookReceived'>
    | InfoOf<'SwarmServiceWebhookReceived'>;
}) {
  const displayReason = formatWebhookReason(info.reason);
  const title =
    info.status === 'queued'
      ? 'Webhook accepted and queued.'
      : info.status === 'rejected'
        ? 'Webhook rejected.'
        : displayReason || 'Webhook did not trigger an action.';

  return (
    <SpecViewer
      spec={compactWebhookDetails(info, title, displayReason)}
      resourceId={info.requestId}
      title="Webhook details"
    />
  );
}

function compactWebhookDetails(
  info:
    | InfoOf<'GitRepoWebhookReceived'>
    | InfoOf<'StackWebhookReceived'>
    | InfoOf<'BuildWebhookReceived'>
    | InfoOf<'ScriptWebhookReceived'>
    | InfoOf<'BackupPolicyWebhookReceived'>
    | InfoOf<'SwarmServiceWebhookReceived'>,
  message: string,
  reason: string | null | undefined,
) {
  return Object.fromEntries(
    Object.entries({
      message,
      reason,
      requestId: info.requestId,
      execution: info.execution,
      authType: info.authType,
      providerEvent: 'eventType' in info ? info.eventType : undefined,
      deliveryId: info.deliveryId,
      repository: 'repositoryFullName' in info ? info.repositoryFullName : undefined,
      branch: 'branch' in info ? info.branch : undefined,
      commit: 'commitSha' in info ? info.commitSha : undefined,
      dispatchedBranch: 'dispatchedBranch' in info ? info.dispatchedBranch : undefined,
      dispatchedCommit: 'dispatchedCommitSha' in info ? info.dispatchedCommitSha : undefined,
    }).filter(([, value]) => value),
  );
}

function formatWebhookReason(reason: string | null | undefined) {
  switch (reason) {
    case 'No new commit':
      return 'No deployment needed because the stack already runs the latest commit.';
    case 'No relevant path changes':
      return 'No deployment needed because the commit did not change paths watched by this resource.';
    case 'Branch mismatch':
      return 'No action taken because the webhook branch does not match the configured branch.';
    case 'Unsupported event type':
      return 'No action taken because this provider event is not handled by Citadel.';
    default:
      return reason;
  }
}

function renderStackResult(info: InfoOf<'StackApplied' | 'StackRollback'>, activity: ActivityView) {
  const rollback = info.$type === 'StackRollback';
  const stack = rollback ? info.newStack : info.stack;
  const services = stack?.stackRelease?.serviceNames;
  const failed = activity.status === ActivityStatus.Failure;
  const containerIds = info.result.containerIds ?? [];
  const title = rollback
    ? failed
      ? 'Attempted rollback configuration'
      : 'Rollback configuration'
    : failed
      ? 'Attempted configuration'
      : 'Applied configuration';
  return (
    <div className="flex min-w-0 flex-col gap-4 text-sm text-muted-foreground">
      {Array.isArray(services) && services.length > 0 && <KeyValueBlock label="Selected services" value={services} />}
      <StackSnapshot stack={stack} previous={rollback ? info.oldStack : undefined} activity={activity} title={title} />
      {activity.status === ActivityStatus.Success && containerIds.length > 0 && (
        <KeyValueBlock label={containerIds.length === 1 ? 'Container ID' : 'Container IDs'} value={containerIds} />
      )}
      <StackResultAlerts result={info.result} activity={activity} />
    </div>
  );
}

function stackSpecSettings(spec?: Record<string, unknown>) {
  const { fileSetId: _fileSetId, $type: _type, composeFile: _compose, ...settings } = spec ?? {};
  return settings;
}

function stackSettings(stack?: StackActivitySnapshot | null, includePlatform = false) {
  const release = stack?.stackRelease;
  return {
    name: stack?.name,
    description: stack?.description,
    stackSource: stack?.stackSource,
    ...(includePlatform && { platformId: release?.platformId }),
    driftPolicy: stack?.driftPolicy,
    spec: stackSpecSettings(release?.spec),
    ...(release?.resourceBindings != null && { resourceBindings: release.resourceBindings }),
    // Earlier Web Editor activities embedded Compose in the event.
    composeFile: release?.fileSnapshot ? undefined : release?.spec?.composeFile,
  };
}

function stackSettingsDiff(before: unknown, after: unknown, applied = false) {
  const original = serializeData(before, 'yaml', { sortKeys: true });
  const modified = serializeData(after, 'yaml', { sortKeys: true });
  return (
    original !== modified && (
      <MonacoDiff
        original={original}
        modified={modified}
        format="text"
        language="yaml"
        title={applied ? undefined : 'Configuration changes'}
        layoutSlot={applied ? TabActions : undefined}
      />
    )
  );
}

function StackSnapshot({
  stack,
  previous,
  activity,
  title,
}: {
  stack?: StackActivitySnapshot | null;
  previous?: StackActivitySnapshot | null;
  activity: ActivityView;
  title: string;
}) {
  const [changes, setChanges] = useState(activity.info.$type === 'StackRollback');
  if (!stack) return null;
  const release = stack.stackRelease;
  const settings = stackSettings(stack);
  const files = release?.fileSnapshot;
  const recorded = files === 'Compare' || files === 'Snapshot';
  if (!recorded && (settings.composeFile != null || previous?.stackRelease?.spec?.composeFile != null))
    return (
      <ActivityConfiguration
        kind="stack"
        title={title}
        value={settings}
        previous={previous ? stackSettings(previous) : undefined}
      />
    );

  // A prior deployed spec does not describe the old Stack name, drift policy or description.
  const diff = previous
    ? stackSettingsDiff(stackSettings(previous), settings, true)
    : release?.previousSpec && stackSettingsDiff(stackSpecSettings(release.previousSpec), settings.spec, true);
  const canCompare = files === 'Compare' || !!diff;
  const comparing = canCompare && changes;
  const config = comparing ? (
    diff
  ) : (
    <SpecViewer spec={settings} resourceId={activity.resourceId} title={canCompare ? undefined : title} />
  );
  return (
    <ActivityConfigurationView title={title} comparing={comparing} onChange={canCompare ? setChanges : undefined}>
      {comparing && !previous && !release?.previousSpec && (
        <p className="text-sm text-muted-foreground">Previous configuration is unavailable.</p>
      )}
      {recorded && (!comparing || files === 'Compare') ? (
        <StackActivityFiles
          activity={activity}
          source={stack.stackSource}
          title={canCompare ? undefined : title}
          comparing={comparing}>
          {config}
        </StackActivityFiles>
      ) : (
        config
      )}
    </ActivityConfigurationView>
  );
}

function StackActivityFiles({
  source,
  activity,
  children,
  comparing,
  title,
  fallback,
}: {
  source?: string;
  activity: ActivityView;
  children: ReactNode;
  comparing: boolean;
  title?: string;
  fallback?: ReactNode;
}) {
  const { resourceId: stackId, platformId, id: activityId } = activity;
  const scope = useFormDraftKey(stackId ?? '');
  const { savePrivate } = useMutate('compareStackActivityFiles', { meta: { suppressErrorToast: true } });
  const unavailable = (
    <>
      {fallback}
      <p className="text-sm text-muted-foreground">
        {comparing ? 'Private file changes are unavailable.' : 'Private files are unavailable.'}
      </p>
    </>
  );
  if (
    !platformId ||
    !stackId ||
    (source !== StackSource.Host && source !== StackSource.Git && source !== StackSource.WebEditor)
  )
    return (
      <>
        {unavailable}
        {children}
      </>
    );
  return (
    <StackFileComparison
      key={JSON.stringify([scope, stackId, platformId, activityId, source])}
      title={title}
      comparing={comparing}
      activityView={activity.info.$type === 'StackUpdated' ? 'update' : 'deployment'}
      loadFile={(path, signal) =>
        savePrivate({
          stackId,
          data: { stackSource: source, platformId, activityId, path },
          params: { signal },
        })
      }
      unavailable={unavailable}>
      {children}
    </StackFileComparison>
  );
}

function getActivityReleaseSource(activity: ActivityView): StackReleaseSource | null | undefined {
  switch (activity.info.$type) {
    case 'StackApplied':
      return activity.info.stack?.stackRelease?.source;
    case 'StackRollback':
      return activity.info.newStack?.stackRelease?.source;
    default:
      return null;
  }
}

function ReleaseSourceHeader({ source }: { source: StackReleaseSource }) {
  return (
    <div className="flex min-w-0 flex-col gap-3">
      <SourceMetaItem
        icon={<GitBranch className="h-3.5 w-3.5 text-muted-foreground" />}
        value={source.gitRepositoryName}
      />
      <SourceMetaItem icon={<Route className="h-3.5 w-3.5 text-muted-foreground" />} value={source.branch} />
      <SourceMetaItem
        icon={<GitCommitHorizontal className="h-3.5 w-3.5 text-muted-foreground" />}
        value={shortCommit(source.resolvedCommitSha)}
        title={source.resolvedCommitSha}
      />
      {source.workingDirectory ? (
        <SourceMetaItem
          icon={<NotepadText className="h-3.5 w-3.5 text-muted-foreground" />}
          value={source.workingDirectory}
        />
      ) : null}
    </div>
  );
}

function SourceMetaItem({
  icon,
  value,
  title,
}: {
  icon: ReactNode;
  value: string | null | undefined;
  title?: string | null;
}) {
  if (!value) return null;

  return (
    <span className="flex min-w-0 items-center gap-2">
      <span className="shrink-0 text-foreground/80">{icon}</span>
      <span className="truncate" title={title ?? value}>
        {value}
      </span>
    </span>
  );
}

function shortCommit(commit: string | null | undefined) {
  if (!commit) return '-';
  return commit.length > 12 ? commit.slice(0, 12) : commit;
}

function InstanceRestartDetails({ info }: { info: InfoOf<'InstanceRestarted'> }) {
  const formatDateTime = useProfileDateTimeFormatter();
  return (
    <p className="text-sm text-muted-foreground">
      {info.phase === 'Completed' ? (
        <>
          Core restarted successfully.
          {info.completedAt && (
            <>
              {' '}
              Completed <Timestamp value={info.completedAt} formatDateTime={formatDateTime} />.
            </>
          )}
        </>
      ) : (
        'Core restart requested. Waiting for startup to complete.'
      )}
    </p>
  );
}

function ActivityInfo({ activity }: { activity: ActivityView }) {
  const { info } = activity;

  const renderer = activityInfoRenderers[info.$type];
  if (!renderer) {
    return <SpecViewer spec={info} resourceId={activity.resourceId} title="Activity details" />;
  }

  return renderer(info as never, activity);
}

function RecordedAtCell({ createdAt }: { createdAt: string }) {
  const formatDateTime = useProfileDateTimeFormatter();
  return (
    <div className="flex flex-row items-center gap-2">
      <Calendar className="size-3.5 text-foreground/80" />
      <Timestamp value={createdAt} formatDateTime={formatDateTime} className="text-inherit" />
    </div>
  );
}

interface AlertEventActionsProps {
  status: AlertEventStatus;
  canAcknowledge: boolean;
  canResolve: boolean;
  isAcknowledging: boolean;
  isResolving: boolean;
  onAcknowledge: () => void;
  onResolve: () => void;
}

function AlertEventActions({
  status,
  canAcknowledge,
  canResolve,
  isAcknowledging,
  isResolving,
  onAcknowledge,
  onResolve,
}: AlertEventActionsProps) {
  return (
    <div className="flex flex-row items-center gap-2">
      <NotepadText className="size-3.5 text-foreground/80" />
      <StateBadge value={status} kind="alertEvent" />
      {canAcknowledge && (
        <Button
          size="icon-xs"
          variant="outline"
          title="Acknowledge"
          aria-label="Acknowledge"
          disabled={isAcknowledging || isResolving}
          onClick={onAcknowledge}>
          {isAcknowledging ? <LoaderCircle className="h-3.5 w-3.5 animate-spin" /> : <Check className="h-3.5 w-3.5" />}
        </Button>
      )}
      {canResolve && (
        <Button
          size="icon-xs"
          variant="outline"
          title="Resolve"
          aria-label="Resolve"
          disabled={isResolving || isAcknowledging}
          onClick={onResolve}>
          {isResolving ? <LoaderCircle className="h-3.5 w-3.5 animate-spin" /> : <CheckCheck className="h-3.5 w-3.5" />}
        </Button>
      )}
    </div>
  );
}

function BackupRunActivityDetails({
  info,
}: {
  info: { runId: string; trigger: string; status?: string; durationMs?: number | null; errorMessage?: string | null };
}) {
  return (
    <div className="flex flex-col gap-4 text-sm text-muted-foreground">
      <KeyValueBlock label="Run ID" value={info.runId} />
      <KeyValueBlock label="Trigger" value={info.trigger} />
      {info.status && <KeyValueBlock label="Status" value={formatActivityEvent(info.status)} />}
      {info.durationMs != null && <KeyValueBlock label="Duration" value={`${info.durationMs} ms`} />}
      {info.errorMessage && <KeyValueBlock label="Details" value={info.errorMessage} />}
    </div>
  );
}

function PullImageTaskRenderer({ payload, type }: { payload: PullImageParams; type: ResourceType }) {
  return <PullImageRetries key={JSON.stringify(payload)} payload={payload} type={type} />;
}

function PullImageRetries({ payload, type }: { payload: PullImageParams; type: ResourceType }) {
  const operations = useContext(Operations);
  const [attempt, setAttempt] = useState({ payload, number: 0 });
  return (
    <PullImageAttempt
      key={attempt.number}
      payload={attempt.payload}
      type={type}
      onRetry={(registryId) =>
        operations
          ? operations.start(type, { kind: 'pull', payload: { ...payload, registryId } })
          : setAttempt({ payload: { ...payload, registryId }, number: attempt.number + 1 })
      }
    />
  );
}

function PullImageAttempt({
  payload,
  type,
  onRetry,
}: {
  payload: PullImageParams;
  type: ResourceType;
  onRetry: (registryId: string) => void;
}) {
  const sheet = useTaskSheet(type);
  const close = useContext(OperationScope)?.close ?? sheet.close;
  const registryInputId = useId();
  const [registry, setRegistry] = useState<Pick<AuthorizedRegistryView, 'id' | 'name'>>();
  const state = useImagePullProgress(payload);
  const queryClient = useQueryClient();
  const { currentPlatform } = usePlatformContext();
  const [platformId] = useState(payload.platformId ?? currentPlatform?.id);
  useEffect(() => {
    if (state.isSuccess && !state.error)
      void queryClient.invalidateQueries({
        predicate: (query) =>
          ['listImages', 'inspectImage', 'getImageUsage'].includes(String(query.queryKey[0])) &&
          (query.queryKey[1] as { platformId?: string } | undefined)?.platformId === platformId,
      });
  }, [state.isSuccess, state.error, queryClient, platformId]);
  return (
    <OperationSheet>
      <>
        <TaskStreamLayout
          kind="pull"
          platformName={currentPlatform?.id === platformId ? currentPlatform?.name : undefined}
          refName={payload.imageTag}
          state={state}
        />
        {state.error && payload.sourceImageId && (
          <div className="px-4 pb-4">
            <DetailSection
              title="Retry with container registry credentials"
              description="Choose a container registry that matches this image’s host and has access to the repository."
              icon={KeyRound}>
              <div className="flex flex-col gap-3 sm:flex-row sm:items-end">
                <div className="min-w-0 flex-1 space-y-2">
                  <Label htmlFor={registryInputId}>Container Registry</Label>
                  <ResourceSelectorField
                    id={registryInputId}
                    sourceType={LookupResourceType.Image}
                    targetType={LookupResourceType.Registry}
                    selected={registry}
                    onSelect={setRegistry}
                    placeholder="Select a container registry"
                    className="max-w-none"
                  />
                </div>
                <Button
                  className="w-full shrink-0 sm:w-auto"
                  disabled={
                    !registry ||
                    currentPlatform?.id !== platformId ||
                    !currentPlatform?.capabilities?.canRead ||
                    !currentPlatform.capabilities.canPull
                  }
                  onClick={() => {
                    if (registry) onRetry(registry.id);
                  }}>
                  <RotateCw className="size-4" aria-hidden="true" />
                  Retry pull
                </Button>
              </div>
              <div className="flex flex-col gap-2 border-t pt-3 sm:flex-row sm:items-center sm:justify-between">
                <p className="text-xs leading-relaxed text-muted-foreground">
                  Only images published to a container registry can be pulled.
                </p>
                <Button variant="link" size="sm" className="h-auto shrink-0 self-start p-0 text-xs" asChild>
                  <Link to="/registries" onClick={close}>
                    Manage Container Registries
                    <ArrowRight className="size-3.5" aria-hidden="true" />
                  </Link>
                </Button>
              </div>
            </DetailSection>
          </div>
        )}
      </>
    </OperationSheet>
  );
}

function ApplyDeployTaskRenderer({ payload }: { payload: DeployParams; type: ResourceType }) {
  const state = useApplyDeploymentProgress(payload);
  return (
    <OperationSheet>
      <TaskStreamLayout kind="deploy" platformName={payload.platformName} refName={payload.name} state={state} />
    </OperationSheet>
  );
}

function SwarmServiceTaskRenderer({ payload }: { payload: SwarmServiceMutationParams; type: ResourceType }) {
  const state = useSwarmServiceProgress(payload);
  const title =
    payload.action === 'scale'
      ? 'Scale service'
      : payload.action === 'force-update'
        ? 'Restart tasks'
        : 'Deploy service';
  return (
    <OperationSheet>
      <TaskStreamLayout
        kind="swarmService"
        platformName={payload.platformName}
        title={title}
        refName={payload.name}
        state={state}
      />
    </OperationSheet>
  );
}

function ApplyStackTaskRenderer({ payload }: { payload: StackDeployParams; type: ResourceType }) {
  const state = useApplyStackProgress(payload);
  return (
    <OperationSheet>
      <TaskStreamLayout kind="stack" platformName={payload.platformName} refName={payload.name} state={state} />
    </OperationSheet>
  );
}

function RollbackStackTaskRenderer({ payload }: { payload: StackRollbackParams; type: ResourceType }) {
  const state = useRollbackStackProgress(payload);
  const refName = payload.version ? `${payload.name} · v${payload.version}` : payload.name;
  return (
    <OperationSheet>
      <TaskStreamLayout kind="stackRollback" platformName={payload.platformName} refName={refName} state={state} />
    </OperationSheet>
  );
}

export function RecoveredBackupRun({
  name,
  id,
  policyId,
  restoring = false,
  trigger,
  canCancel,
}: {
  name: string;
  id: string;
  policyId: string;
  restoring?: boolean;
  trigger?: string;
  canCancel?: boolean;
}) {
  const { run, unavailable, retrying, loading, logs } = useBackupRunDetail(id, restoring, policyId);
  const active = !!run && !isFinalRunStatus(run.status) && !unavailable;
  return (
    <BackupRunSheet
      name={name}
      restoring={restoring}
      trigger={trigger}
      backup={run && 'backupPolicyId' in run ? run : undefined}
      restore={run && 'backupRunId' in run ? run : undefined}
      actions={
        active &&
        canCancel &&
        (!restoring || run.status !== 'Processing') && (
          <RunCancelButton kind={restoring ? 'restore' : 'backup'} runId={id} />
        )
      }
      unavailable={unavailable}
      loading={loading}
      live={active}
      followingRun={active || retrying}
      logs={logs ?? ''}
    />
  );
}

// The caller may have lost Execute since starting the stream. Refresh
// capabilities only while the user is looking at the cancellation action.
function LiveRunCancel({
  kind,
  ownerId,
  runId,
}: {
  kind: 'script' | 'backup' | 'restore';
  ownerId: string;
  runId: string;
}) {
  const operation = useContext(OperationScope);
  const owner = useRead(
    kind === 'script' ? 'getScript' : 'getBackupPolicy',
    { id: ownerId },
    {
      enabled: !!operation,
      refetchOnMount: 'always',
      retry: false,
      meta: { suppressErrorToast: true },
    },
  );
  if (operation && (owner.isFetching || owner.error || !owner.data?.data.capabilities?.canExecute)) return null;
  return kind === 'script' ? (
    <RunCancelButton kind="script" runId={runId} scriptId={ownerId} />
  ) : (
    <RunCancelButton kind={kind} runId={runId} />
  );
}

function BackupRunTaskRenderer({ payload }: { payload: BackupRunParams; type: ResourceType }) {
  const { state, event } = useBackupRunProgress(payload);
  const id = isFinalRunStatus(event?.status) ? event?.runId : undefined;
  const run = useRead('getBackupRun', { id }, { enabled: !!id });
  if (state.error && !id && event?.runId) {
    return (
      <OperationSheet>
        <RecoveredBackupRun
          name={payload.name}
          id={event.runId}
          policyId={payload.id}
          trigger={payload.trigger ?? 'Manual'}
          canCancel
        />
      </OperationSheet>
    );
  }
  return (
    <OperationSheet>
      <BackupRunSheet
        name={payload.name}
        actions={
          state.isPending &&
          !state.error &&
          !id &&
          event?.runId && <LiveRunCancel key={event.runId} kind="backup" ownerId={payload.id} runId={event.runId} />
        }
        trigger={payload.trigger ?? 'Manual'}
        status={state.error && !id ? undefined : (event?.status ?? undefined)}
        backup={run.data?.data}
        unavailable={run.isError}
        live={!id && !state.error}
        elapsedMs={state.elapsedMs}
        streamError={state.error}
        logs={state.logs}
      />
    </OperationSheet>
  );
}

function BackupRunLogsTaskRenderer({ payload }: { payload: BackupRunLogsParams; type: ResourceType }) {
  const run = useRead('getBackupRun', { id: payload.id }, { enabled: Boolean(payload.id) });
  const logs = useRead('getBackupRunLogs', { id: payload.id }, { enabled: Boolean(payload.id) });
  return (
    <BackupRunSheet
      key={payload.id}
      enableLogSearch
      name={payload.name}
      trigger={payload.trigger}
      loading={logs.isLoading || run.isLoading}
      unavailable={logs.isError || run.isError}
      logs={logs.data?.data.logs ?? ''}
      backup={run.data?.data}
      items={payload.items}
    />
  );
}

function BackupRestoreRunTaskRenderer({ payload }: { payload: BackupRestoreRunParams; type: ResourceType }) {
  const { state, event } = useBackupRestoreRunProgress(payload);
  const id = isFinalRunStatus(event?.status) ? event?.restoreRunId : undefined;
  const run = useRead('getBackupRestoreRun', { id }, { enabled: !!id });
  if (state.error && !id && event?.restoreRunId) {
    return (
      <OperationSheet>
        <RecoveredBackupRun
          name={payload.name}
          id={event.restoreRunId}
          policyId={payload.policyId}
          restoring
          canCancel={payload.canCancel}
        />
      </OperationSheet>
    );
  }
  return (
    <OperationSheet>
      <BackupRunSheet
        restoring
        actions={
          payload.canCancel &&
          event?.status !== 'Processing' &&
          state.isPending &&
          !state.error &&
          !id &&
          event?.restoreRunId && (
            <LiveRunCancel
              key={event.restoreRunId}
              kind="restore"
              ownerId={payload.policyId}
              runId={event.restoreRunId}
            />
          )
        }
        name={payload.name}
        status={state.error && !id ? undefined : (event?.status ?? undefined)}
        restore={run.data?.data}
        unavailable={run.isError}
        live={!id && !state.error}
        elapsedMs={state.elapsedMs}
        streamError={state.error}
        logs={state.logs}
      />
    </OperationSheet>
  );
}

function BackupRestoreRunLogsTaskRenderer({ payload }: { payload: BackupRestoreRunLogsParams; type: ResourceType }) {
  const run = useRead('getBackupRestoreRun', { id: payload.id }, { enabled: Boolean(payload.id) });
  const logs = useRead('getBackupRestoreRunLogs', { id: payload.id }, { enabled: Boolean(payload.id) });
  return (
    <BackupRunSheet
      key={payload.id}
      enableLogSearch
      restoring
      name={payload.name}
      status={payload.status}
      loading={logs.isLoading || run.isLoading}
      unavailable={logs.isError || run.isError}
      logs={logs.data?.data.logs ?? ''}
      restore={run.data?.data}
    />
  );
}

function ScriptRunTaskRenderer({ payload }: { payload: ScriptRunParams; type: ResourceType }) {
  const { state, event } = useScriptRunProgress(payload);
  const status = event?.status;
  const active = status === 'Queued' || status === 'Running';
  const title = payload.mode === 'test' ? 'Test Script' : 'Run Script';
  const progress =
    state.operationStatus === 'Cancelled'
      ? 'cancelled'
      : state.reportedFailure
        ? 'failed'
        : state.operationStatus === 'Succeeded'
          ? 'complete'
          : active && state.isPending && !state.error
            ? 'active'
            : undefined;
  return (
    <OperationSheet>
      <TaskStreamLayout
        title={title}
        refName={payload.name}
        kind="scriptRun"
        state={state}
        stages={
          progress && (
            <div className="mx-4">
              <StepIndicator
                label="Script stages"
                progress={progress}
                currentStep={state.stage ?? (status === 'Rejected' ? 'Queued' : 'Running')}
                steps={[
                  { id: 'Queued', title: 'Queue' },
                  { id: 'Running', title: 'Execute' },
                ]}
              />
            </div>
          )
        }
        actions={
          state.isPending &&
          !state.error &&
          active &&
          event?.runId && <LiveRunCancel key={event.runId} kind="script" runId={event.runId} ownerId={payload.id} />
        }
      />
    </OperationSheet>
  );
}

function SwarmNodeAgentsTaskRenderer({ payload }: { payload: SwarmNodeAgentParams; type: ResourceType }) {
  const state = useSwarmNodeAgentProgress(payload);
  const title = `${payload.action[0].toUpperCase()}${payload.action.slice(1)} node data plane`;
  return (
    <OperationSheet>
      <TaskStreamLayout title={title} refName={payload.name} kind="swarmNodeAgents" state={state} />
    </OperationSheet>
  );
}

function ActivityTaskRenderer({ payload }: { payload: Pick<ActivityView, 'id'>; type: ResourceType }) {
  return <TaskActivityLayout activityId={payload.id} />;
}

function AlertEventTaskRenderer({ payload }: { payload: Pick<AlertEventView, 'id'>; type: ResourceType }) {
  return <TaskAlertEventLayout alertEventId={payload.id} />;
}

const taskRenderers: Record<string, (props: { payload: any; type: ResourceType }) => ReactNode> = {
  pull: PullImageTaskRenderer,
  deploy: ApplyDeployTaskRenderer,
  swarmService: SwarmServiceTaskRenderer,
  swarmNodeAgents: SwarmNodeAgentsTaskRenderer,
  stack: ApplyStackTaskRenderer,
  stackRollback: RollbackStackTaskRenderer,
  backupRun: BackupRunTaskRenderer,
  backupRunLogs: BackupRunLogsTaskRenderer,
  backupRestoreRun: BackupRestoreRunTaskRenderer,
  backupRestoreRunLogs: BackupRestoreRunLogsTaskRenderer,
  scriptRun: ScriptRunTaskRenderer,
  activity: ActivityTaskRenderer,
  alertEvent: AlertEventTaskRenderer,
};

export function OperationSheet({ children }: { children: ReactNode }) {
  const operation = useContext(OperationScope);
  if (!operation) return children;
  if (!operation.selected) return null;
  return <SelectedOperationSheet>{children}</SelectedOperationSheet>;
}

function SelectedOperationSheet({ children }: { children: ReactNode }) {
  const operation = useContext(OperationScope)!;
  const [showActivity, setShowActivity] = useState(false);
  const side = operation.inspecting || showActivity ? 'top' : 'bottom';
  return (
    <OperationSheetFrame onClose={operation.close} onMinimize={operation.minimize} side={side}>
      {showActivity && operation.activityId ? (
        <>
          <div className="pl-4 pt-3">
            <Button size="sm" variant="outline" onClick={() => setShowActivity(false)}>
              Back to logs
            </Button>
          </div>
          <TaskActivityLayout activityId={operation.activityId} />
        </>
      ) : (
        <OperationScope.Provider
          value={{ ...operation, viewActivity: operation.activityId ? () => setShowActivity(true) : undefined }}>
          {children}
        </OperationScope.Provider>
      )}
    </OperationSheetFrame>
  );
}

// The renderer owns the stream. Only its presentation unmounts on dismissal.
export function LiveTask({ type, task }: { type: ResourceType; task: TaskSpec }) {
  const Renderer = taskRenderers[task.kind];
  return <Renderer payload={task.payload} type={type} />;
}

export const TaskSheet = memo(function TaskSheet({ type, onClose }: { type: ResourceType; onClose?: () => void }) {
  const { state, close } = useTaskSheet(type);

  const handleOpenChange = useCallback(
    (open: boolean) => {
      if (!open) {
        onClose?.();
        close();
      }
    },
    [close, onClose],
  );

  if (!state.open || !state.task) return null;

  const side =
    state.task.kind === 'activity' ||
    state.task.kind === 'alertEvent' ||
    state.task.kind === 'backupRunLogs' ||
    state.task.kind === 'backupRestoreRunLogs'
      ? 'top'
      : 'bottom';
  const Renderer = taskRenderers[state.task.kind];

  return (
    <Sheet open={state.open} onOpenChange={handleOpenChange}>
      <SheetContent
        onOpenAutoFocus={(event) => {
          // Give the focus trap a target before the closing confirmation restores its trigger.
          event.preventDefault();
          if (event.currentTarget instanceof HTMLElement) event.currentTarget.focus({ preventScroll: true });
        }}
        side={side}
        className={`mx-auto w-300 max-w-[100vw] ${side === 'top' ? 'rounded-b-md' : 'rounded-t-md'}`}>
        {Renderer ? (
          <Renderer payload={state.task.payload} type={type} />
        ) : (
          <div className="p-8 text-center text-muted-foreground">
            Task &quot;{state.task.kind}&quot; is not registered.
          </div>
        )}
      </SheetContent>
    </Sheet>
  );
});

export default TaskSheet;

function useImagePullProgress(params: PullImageParams) {
  const { currentPlatform } = usePlatformContext();
  const [registryFilter] = useResourceFilter<{ item: AuthorizedRegistryView }>('Registry');

  const registryId = params.sourceImageId ? params.registryId : (params.registryId ?? registryFilter?.item?.id);
  const platformId = params.platformId ?? currentPlatform?.id ?? '';
  const imageTag = params.imageTag;

  const request: PullImageInput = useMemo(
    () => ({
      registryId,
      platformId,
      imageTag,
      sourceImageId: params.sourceImageId,
    }),
    [registryId, platformId, imageTag, params.sourceImageId],
  );

  const successMessage = 'Image downloaded. This operation did not redeploy workloads.';
  return useStreamProgress<PullImageInput, PullImageStreamItem>({
    endpoint: 'api/v1/images/pull',
    request,
    successMessage,
    errorMessageDefault: 'Failed to pull',
    compactImagePullOutput: true,
    getStage: (item) =>
      item.status === 'Registering' || item.dockerImageId ? 'register' : item.status || item.id ? 'pull' : undefined,
    getCompletionMessage: (item) => (item.dockerImageId ? successMessage : undefined),
    unconfirmedMessage: 'The pull ended without a confirmed image. Refresh Images before retrying.',
    getError: (item) => item.errorMessage ?? item.error?.message,
  });
}

function useApplyDeploymentProgress(params: DeployParams) {
  const { id, recreate } = params;

  const request: ApplyDeploymentInput = useMemo(() => ({ id, recreate }), [id, recreate]);

  return useStreamProgress<ApplyDeploymentInput, DeploymentStreamItem>({
    endpoint: 'api/v1/deployments/apply',
    request,
    successMessage: 'Deployment applied successfully',
    errorMessageDefault: 'Failed to deploy',
    pendingMessage: 'Preparing the container image…',
    getStage: (item) => {
      switch (item.status) {
        case 'Pulling':
          return 'image';
        case 'Configuring':
          return 'configure';
        case 'Applying':
          return 'apply';
        case 'Saving':
          return 'save';
      }
    },
    getCompletionMessage: (item) => (item.status === 'Completed' ? (item.progressMessage ?? undefined) : undefined),
    getPolicyFinding: (item) => (item.policyViolation ? (item.progressMessage ?? undefined) : undefined),
    getError: (item) => item.errorMessage,
  });
}

function useSwarmServiceProgress(params: SwarmServiceMutationParams) {
  const request: ScaleSwarmServiceInput | Record<string, never> = useMemo<
    ScaleSwarmServiceInput | Record<string, never>
  >((): ScaleSwarmServiceInput | Record<string, never> => {
    if (params.action === 'scale') return { replicas: params.replicas ?? 0 };
    return {};
  }, [params.action, params.replicas]);

  return useStreamProgress<ScaleSwarmServiceInput | Record<string, never>, SwarmServiceProgressItem>({
    endpoint: `api/v1/swarmServices/${params.id}/${params.action}`,
    request,
    pendingMessage: 'Preparing the service…',
    successMessage: 'Swarm Service request processed',
    errorMessageDefault: 'Swarm Service operation failed',
    getStage: (item) => (item.isCompleted ? item.stage : undefined),
    getCompletionMessage: (item) => (item.isCompleted && !item.errorMessage ? (item.message ?? undefined) : undefined),
    getError: (item) => item.errorMessage,
    getPolicyFinding: (item) => (item.stage === 'PolicyFinding' ? item.message : undefined),
    getMessageSeverity: (item) => {
      if (item.isWarning) return 'warning';
      if (item.stage === 'AdmissionNotice') return 'info';
      if (item.isCompleted) return 'success';
    },
    getIsComplete: (item) => item.isCompleted === true,
  });
}

function useSwarmNodeAgentProgress(params: SwarmNodeAgentParams) {
  const request = useMemo<Record<string, never>>(() => ({}), []);
  const endpoint =
    params.action === 'remove'
      ? `api/v1/platforms/${params.platformId}/node-agents`
      : `api/v1/platforms/${params.platformId}/node-agents/${params.action}`;
  return useStreamProgress<Record<string, never>, NodeAgentProgress>({
    endpoint,
    method: params.action === 'remove' ? 'DELETE' : 'POST',
    request,
    pendingMessage: 'Starting node data-plane operation...',
    successMessage: 'Node data-plane operation completed',
    errorMessageDefault: 'Node data-plane operation failed',
    getError: (item) => item.errorMessage,
    getMessageSeverity: (item) => (item.isWarning ? 'warning' : item.isCompleted ? 'success' : undefined),
    getIsComplete: (item) => item.isCompleted === true,
  });
}

// Core supplies stage transitions independently of Docker output.
function getStackStage(item: StackStreamItem) {
  return item.stage ?? undefined;
}

function useStackStreamReconciliation(stackId: string, settled: boolean) {
  const reconcile = useStackReconciliation();
  useEffect(() => {
    if (settled) reconcile([stackId]);
  }, [stackId, settled, reconcile]);
}

function useApplyStackProgress(params: StackDeployParams) {
  const { id, recreate, hostRevision } = params;

  const request: ApplyStackInput = useMemo(() => ({ id, recreate, hostRevision }), [id, recreate, hostRevision]);

  const state = useStreamProgress<ApplyStackInput, StackStreamItem>({
    endpoint: 'api/v1/stacks/apply',
    request,
    successMessage: 'Stack applied successfully',
    errorMessageDefault: 'Failed to deploy',
    pendingMessage: 'Preparing the stack…',
    compactDockerComposeOutput: true,
    getStage: getStackStage,
    getError: (item) => (item.exitCode != null && item.exitCode !== 0 ? item.message : undefined),
    getCompletionMessage: (item) =>
      item.type === 'CommandCompleted' && item.stackStatus === 'Healthy'
        ? (item.progressMessage ?? undefined)
        : undefined,
    getMessageSeverity: getStackStreamMessageSeverity,
    getPolicyFinding: getStackPolicyFinding,
  });

  useStackStreamReconciliation(id, !state.isPending && (state.isSuccess || !!state.error));
  return state;
}

function getStackPolicyFinding(item: StackStreamItem) {
  if (item.type !== 'PolicyFinding') return;
  const message = (item.progressMessage || item.message)?.trim();
  if (!message) return;
  // Core can mask a service inside the message. Never reconstruct a redacted prefix.
  if (
    !item.service ||
    message.startsWith('Service ') ||
    message.includes('********') ||
    message.startsWith('Sensitive output hidden.')
  )
    return message;
  return `Service ${item.service}: ${message}`;
}

function getStackStreamMessageSeverity(item: StackStreamItem) {
  if (
    item.stackStatus === StackReleaseStatus.Degraded ||
    item.stackStatus?.toString() === StackReleaseStatus.Degraded ||
    item.stackStatus?.toString() === '6'
  ) {
    return 'warning';
  }

  const message = item.message?.trim();
  if (message === 'Stack applied with status Degraded.') {
    return 'warning';
  }

  return undefined;
}

function useRollbackStackProgress(params: StackRollbackParams) {
  const { stackId, releaseId } = params;

  const request: RollbackStackInput = useMemo(() => ({ stackId, releaseId }), [stackId, releaseId]);

  const state = useStreamProgress<RollbackStackInput, StackStreamItem>({
    endpoint: 'api/v1/stacks/rollback',
    request,
    successMessage: 'Stack rolled back successfully',
    errorMessageDefault: 'Failed to rollback',
    getCompletionMessage: (item) =>
      item.type === 'CommandCompleted' && item.stackStatus === 'Healthy'
        ? (item.progressMessage ?? undefined)
        : undefined,
    getMessageSeverity: getStackStreamMessageSeverity,
    getPolicyFinding: getStackPolicyFinding,
    pendingMessage: 'Preparing rollback…',
    compactDockerComposeOutput: true,
    getStage: getStackStage,
    getError: (item) => (item.exitCode != null && item.exitCode !== 0 ? item.message : undefined),
  });

  useStackStreamReconciliation(stackId, !state.isPending && (state.isSuccess || !!state.error));
  return state;
}

type BackupStreamItem = BackupRunStreamItem | BackupRestoreRunStreamItem;

function isFinalRunStatus(status: BackupStreamItem['status']) {
  return (
    status === 'Succeeded' ||
    status === 'SucceededWithWarnings' ||
    status === 'Cancelled' ||
    isFailedRunStatus(status ?? undefined)
  );
}

function backupStreamOptions(title: 'Backup' | 'Restore') {
  return {
    streamFieldIsMetadata: true,
    suppressErrorToast: true,
    unconfirmedMessage: 'The stream ended before Citadel confirmed the outcome. Check Runs before retrying.',
    getCompletionMessage: ({ status }: BackupStreamItem) =>
      status === 'Succeeded'
        ? title + ' run finished'
        : status === 'SucceededWithWarnings'
          ? title + ' finished with warnings'
          : undefined,
    getMessageSeverity: ({ status }: BackupStreamItem) =>
      status === 'SucceededWithWarnings' ? ('warning' as const) : undefined,
    getError: ({ status, message }: BackupStreamItem) => {
      if (status === 'Cancelled') return message || title + ' cancelled.';
      if (isFailedRunStatus(status ?? undefined)) return message || 'The run failed without a recorded error message.';
      return null;
    },
  };
}

function useBackupRunProgress(params: BackupRunParams) {
  const { id, trigger } = params;

  const request: ServerBackupsHttpQueueInput = useMemo(() => ({ trigger }), [trigger]);

  const [event, setEvent] = useState<BackupRunStreamItem>();
  const state = useStreamProgress<ServerBackupsHttpQueueInput, BackupRunStreamItem>({
    endpoint: `api/v1/backupPolicies/${encodeURIComponent(id)}/run`,
    request,
    successMessage: 'Backup run finished',
    errorMessageDefault: 'Failed to run backup',
    pendingMessage: 'Starting backup run...',
    ...backupStreamOptions('Backup'),
    onStatus: setEvent,
  });

  const settled = state.error ? !event?.runId || isFinalRunStatus(event.status) : state.isSuccess;
  useBackupRunCompletion(settled, event?.runId ? id : undefined);

  return { state, event };
}

function useBackupRestoreRunProgress(params: BackupRestoreRunParams) {
  const {
    id,
    targetPlatformId,
    targetVolumeName,
    targetHostPath,
    overwriteExisting,
    targetDockerNodeId,
    sourceBackupRunItemId,
  } = params;

  const request: RestoreInput = useMemo(
    () => ({
      targetPlatformId,
      targetVolumeName,
      targetHostPath,
      overwriteExisting,
      targetDockerNodeId,
      sourceBackupRunItemId,
    }),
    [overwriteExisting, sourceBackupRunItemId, targetDockerNodeId, targetPlatformId, targetVolumeName, targetHostPath],
  );

  const [event, setEvent] = useState<BackupRestoreRunStreamItem>();
  const state = useStreamProgress<RestoreInput, BackupRestoreRunStreamItem>({
    endpoint: `api/v1/backupRuns/${encodeURIComponent(id)}/restoreVolume/run`,
    request,
    successMessage: 'Restore run finished',
    errorMessageDefault: 'Failed to restore backup',
    pendingMessage: 'Starting restore run...',
    ...backupStreamOptions('Restore'),
    onStatus: setEvent,
  });

  const settled = state.error ? !event?.restoreRunId || isFinalRunStatus(event.status) : state.isSuccess;
  useBackupRunCompletion(settled, event?.restoreRunId ? params.policyId : undefined, id);

  return { state, event };
}

function useScriptRunProgress(params: ScriptRunParams) {
  const { id, mode } = params;

  const request: RunInput = useMemo(() => {
    if (params.mode === 'run') {
      return { argsJson: params.argsJson, timeoutSeconds: params.timeoutSeconds };
    }

    return { argsJson: params.argsJson, code: params.code };
  }, [params]);

  const [event, setEvent] = useState<ScriptProgress>();
  const successMessage = mode === 'test' ? 'Script test run finished' : 'Script finished';
  const state = useStreamProgress<RunInput, ScriptProgress>({
    endpoint: `api/v1/scripts/${encodeURIComponent(id)}/${mode}`,
    request,
    successMessage,
    onStatus: setEvent,
    getStage: (item) => (item.status === 'Queued' || item.status === 'Running' ? item.status : undefined),
    getCompletionMessage: (item) => (item.status === 'Succeeded' ? successMessage : undefined),
    unconfirmedMessage: 'The stream ended before Citadel confirmed the outcome. Check Runs before retrying.',
    errorMessageDefault: mode === 'test' ? 'Failed to run script test' : 'Failed to run script',
    pendingMessage: mode === 'test' ? 'Starting script test...' : 'Starting script...',
    getError: (item) =>
      item.errorMessage ||
      item.error?.message ||
      (item.status && ['Failed', 'Cancelled', 'TimedOut', 'Rejected'].includes(item.status)
        ? item.progressMessage || `Script run ended with status ${item.status}.`
        : undefined),
  });

  return { state, event };
}
