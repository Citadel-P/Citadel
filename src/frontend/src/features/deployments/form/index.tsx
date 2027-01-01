import { UploadedEnvironmentBindingsTab, UploadedEnvironmentRequired } from '@/features/bindings/uploaded-environment';
import {
  WorkloadStatus,
  WorkloadDiagnostics,
  bindingsTab,
  workloadConfigTab,
} from '@/components/custom/workload-form-parts';
import { historyTab, resourceTags } from '@/components/custom/resource-form-parts';
import { WorkloadBindingNotice } from '@/components/custom/workload-binding-notice';
import { cn } from '@/lib/utils';
import { initialRuntimeTab } from '@/lib/monitoring-link';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { WorkloadContainerHealthCard } from '@/features/workload-health/card';
import { DuplicateWorkloadButton } from '@/components/custom/resource-copies/duplicate-workload';
import { ResourceCopyKind } from '@/api/generated/api.types';
import { RequiredFormComponents, ResourceFormDataHookResult } from '@/pages/types';
import { Box, Braces, ChartNoAxesCombined, ScrollText, Terminal } from 'lucide-react';
import { DeploymentForm } from './form';
import { DeploymentSummary } from './deployment-summary';
import { GenericActionBarButtons } from '@/components/custom/action-bar';
import { DeploymentActions, hasUnlinkedApplyFailure } from './actions';
import { useDeploymentGroup } from './hooks/useDeploymentGroup';
import {
  ActivityStatus,
  AutoUpdateStatus,
  DeploymentStatus,
  DeploymentView,
  ContainerRuntimeView,
  ContainerSummaryView,
  ContainerStateStatus,
  ResourceBindingScope,
  LatestActivityView,
  PlatformStatus,
  ResourceControlState,
  UpdateBehavior,
} from '@/api/generated/api.types';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { WorkflowMembership } from '@/features/workflows/definitions';
import { TabActionsScope, TabActionsSlot } from '@/components/custom/tab-actions';
import { resourceTabBarClassName, resourceTabCardContentClassName } from '@/components/custom/resource-tabs';
import { DeploymentInspect } from '@/features/docker-resources/containers/container-info/container-inspect';
import { normalizeDockerId } from '@/lib/utils';
import { DeploymentContainerInfoTable } from '@/features/docker-resources/containers/container-info/container-info-table';
import { useContainerInfoGroup } from '@/features/docker-resources/containers/hooks/useContainerInfoGroup';
import { DeploymentExec } from '@/features/docker-resources/containers/container-info/container-exec';
import { DeploymentStats } from '@/features/docker-resources/containers/container-info/container-stats';
import { AlertMessage } from '@/components/custom/alert-message';
import { FailureActions, WorkloadActivityAlert } from '@/features/activities/workload-activity-alert';
import { DeploymentLogs } from '@/features/docker-resources/containers/container-info/container-logs';
import { hasCapability } from '@/lib/resource-capabilities';
import { updateActionLabel } from '@/lib/workload-apply';
import { ImageUpdate } from '@/components/custom/image-update';
import { UpdateAvailableNotice } from '@/components/custom/common';
import { useState } from 'react';
import { useRead } from '@/lib/hooks';
import { canShowCachedResource, requestErrorMessage, requestErrorStatus } from '@/lib/request-error';
import Loader from '@/components/ui/loader';

const groupedDeploymentActions = [DeploymentActions.start, DeploymentActions.stop, DeploymentActions.pauseToggle];

export const DeploymentFormComponents: RequiredFormComponents<DeploymentView> = {
  AddForm: {
    Content: () => <DeploymentForm mode="add" />,
  },
  EditForm: {
    Header: {
      alignActions: 'start',
      Indicator: WorkloadStatus,
      Footer: DeploymentSummary,
      PrimaryAction: DeploymentActions.deployToggle,
      ActionButtons: ({ resource }) => (
        <div className="flex w-full min-w-0 flex-wrap items-center justify-end gap-2 sm:w-auto">
          <GenericActionBarButtons
            resource={resource}
            standaloneActions={[DeploymentActions.deployToggle]}
            actions={groupedDeploymentActions}
          />
          <DeploymentActions.delete resource={resource} />
        </div>
      ),
      Tags: resourceTags('Deployment'),
      SecondaryActions: ({ resource }: { resource: DeploymentView }) => (
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <DuplicateWorkloadButton resource={resource} kind={ResourceCopyKind.Deployment} />
          <DeploymentActions.checkUpdates resource={resource} />
        </div>
      ),
    },
    SubHeader: ({ resource }: { resource: DeploymentView }) => {
      return <DeploymentSubHeader latestActivity={resource.latestActivityView ?? null} deployment={resource} />;
    },
    TabActions: ({ resource }) => (
      <div className="flex items-center gap-2">
        <WorkflowMembership deploymentId={resource.id} />
        <WorkloadDiagnostics resource={resource} kind="Deployment" />
      </div>
    ),
    Tabs: [
      workloadConfigTab(DeploymentForm),
      {
        label: 'Container',
        Icon: Box,
        Content: ({ resource }: { resource: DeploymentView }) => {
          return (
            <DeploymentRuntime
              key={`${resource.id}:${resource.platformId}:${resource.dockerContainerId ?? 'none'}`}
              deployment={resource}
            />
          );
        },
      },
      bindingsTab(ResourceBindingScope.Deployment, UploadedEnvironmentBindingsTab),
      historyTab('Deployment'),
    ],
    useData: function (id: string): ResourceFormDataHookResult {
      const { deployment, isLoading, error, refetch, isFetching } = useDeploymentGroup(id);
      return { error, refetch, isFetching, item: deployment, isLoading };
    },
  },
};

const DeploymentSubHeader = ({
  deployment,
  latestActivity,
}: {
  deployment: DeploymentView;
  latestActivity: LatestActivityView | null;
}) => {
  return (
    <>
      {deployment.needsSopsCredential && <UploadedEnvironmentRequired resource={deployment} />}
      <DeploymentHealthNotice deployment={deployment} latestActivity={latestActivity} />
      <DeploymentLatestActivity latestActivity={latestActivity} deployment={deployment} />
      <WorkloadBindingNotice resource={deployment} />
      <DeploymentUpdateNotice deployment={deployment} />
    </>
  );
};

const DeploymentHealthNotice = ({
  deployment,
  latestActivity,
}: {
  deployment: DeploymentView;
  latestActivity: LatestActivityView | null;
}) => {
  const failedWithoutContainer = hasUnlinkedApplyFailure(deployment);
  if (deployment.status !== DeploymentStatus.Degraded && !failedWithoutContainer) return null;

  if (deployment.platformStatus === PlatformStatus.Offline) {
    return (
      <AlertMessage type="error" title="Platform unavailable">
        The platform is offline. Citadel cannot confirm the container state for this deployment.
      </AlertMessage>
    );
  }

  if (failedWithoutContainer) return null;

  if (!deployment.dockerContainerId) {
    return (
      <AlertMessage type="error" title="Container missing">
        No container is currently linked to this deployment. Redeploy the saved configuration, or adopt a replacement
        container if one already exists.
      </AlertMessage>
    );
  }

  return (
    <AlertMessage type="error" title="Deployment degraded">
      {latestActivity?.info.$type === 'DeploymentDegraded'
        ? latestActivity.info.reason
        : 'The associated container is unavailable. Check the platform and container state.'}
    </AlertMessage>
  );
};

const DeploymentLatestActivity = ({
  latestActivity,
  deployment,
}: {
  latestActivity: LatestActivityView | null;
  deployment: DeploymentView;
}) => {
  if (!latestActivity) return;
  if (latestActivity?.status === ActivityStatus.Success) {
    return;
  }
  if (latestActivity.info.$type === 'DeploymentDegraded') return null;
  if (
    deployment.status === DeploymentStatus.Healthy &&
    latestActivity.status === ActivityStatus.Failure &&
    latestActivity.info.$type === 'DeploymentApplied'
  ) {
    return (
      <AlertMessage
        title="Previous deployment attempt failed"
        date={latestActivity.createdAt}
        type="warning"
        action={<FailureActions activityId={latestActivity.id} />}>
        The container is currently healthy. The last deployment attempt failed.
      </AlertMessage>
    );
  }
  return <WorkloadActivityAlert activity={latestActivity} kind="Deployment" resource={deployment} />;
};

const DeploymentUpdateNotice = ({ deployment }: { deployment: DeploymentView }) => {
  const image = deployment.spec?.image;
  const automatic =
    deployment.spec?.updateBehavior === UpdateBehavior.AutoDeploy ||
    (image?.$type === 'Build' && image.redeployOnBuild);
  if (deployment.adopted && automatic && deployment.autoUpdateState?.status !== AutoUpdateStatus.UpdateAvailable) {
    return (
      <AlertMessage type="info" title="Automatic deployment paused">
        Deploy manually once to enable automatic deployment for this adopted container.
      </AlertMessage>
    );
  }
  const state = deployment.autoUpdateState;
  if (state?.status !== AutoUpdateStatus.UpdateAvailable) return null;
  return (
    <UpdateAvailableNotice
      key={state.remoteDigest}
      actionLabel={updateActionLabel(deployment, 'Redeploy')}
      targetLabel="deployment">
      <ImageUpdate state={state} image={image?.$type === 'External' ? image.imageTag : deployment.imageName} />
    </UpdateAvailableNotice>
  );
};

const DeploymentRuntime = ({ deployment }: { deployment: DeploymentView }) => {
  const formatDateTime = useProfileDateTimeFormatter();
  const online = deployment.platformStatus === PlatformStatus.Online;
  const canRead = hasCapability(deployment, 'canRead');
  const { data, dataUpdatedAt, isLoading, isFetching, error } = useRead(
    'getDeploymentContainerInfo',
    { id: deployment.id },
    { enabled: canRead && online && !!deployment.dockerContainerId },
  );
  const summary =
    canRead &&
    canShowCachedResource(error) &&
    data &&
    data.data.containerId === deployment.dockerContainerId &&
    data.data.platformId === deployment.platformId
      ? data.data
      : undefined;
  // Host access is optional; workload diagnostics use Deployment authorization.
  // Use the persisted identity for optional live metadata, never a global short-ID lookup.
  const canReadHost = online && summary?.capabilities?.canRead === true;
  const { containerInfo: live, error: liveError } = useContainerInfoGroup(
    canReadHost ? (deployment.containerId ?? undefined) : undefined,
    canReadHost ? deployment.platformId : undefined,
  );
  const containerInfo =
    live?.id === deployment.dockerContainerId && live?.platformId === deployment.platformId ? live : undefined;
  const terminalDisabled =
    !online ||
    !!error ||
    (canReadHost && !!liveError) ||
    isFetching ||
    !summary ||
    !!containerInfo?.projectionStaleSince ||
    (containerInfo?.state ?? summary?.state) !== ContainerStateStatus.Running ||
    deployment.controlState === ResourceControlState.Processing ||
    containerInfo?.controlState === ResourceControlState.Processing;

  if (!canRead) return <AlertMessage type="warning">You do not have permission to view this Deployment.</AlertMessage>;
  if (!deployment.dockerContainerId) {
    return (
      <AlertMessage
        type="info"
        title={deployment.status === DeploymentStatus.Created ? 'Not deployed' : 'Container unavailable'}>
        {deployment.status === DeploymentStatus.Created
          ? 'Apply this Deployment to create its container. Configuration and History are still available.'
          : 'No container is currently linked. Review History for previous operations. Logs and inspection of a deleted container may no longer be available.'}
      </AlertMessage>
    );
  }
  if (error && [401, 403].includes(requestErrorStatus(error) ?? 0)) {
    return (
      <AlertMessage type="warning">{requestErrorMessage(error)} Review History for previous operations.</AlertMessage>
    );
  }

  return (
    <div className="flex w-full min-w-0 flex-col gap-(--section-gap)">
      {(!online || error) && (
        <AlertMessage
          type="warning"
          title={
            !online || requestErrorStatus(error) === 404
              ? 'Live diagnostics unavailable'
              : 'Container details unavailable'
          }>
          {!online ? 'The Platform is offline.' : requestErrorMessage(error)} Container: {deployment.dockerContainerId}.
          Retained statistics and History remain available. Any displayed container metadata is last known.
          {summary && dataUpdatedAt > 0 && (
            <span className="block mt-1">
              Details last loaded:{' '}
              <time dateTime={new Date(dataUpdatedAt).toISOString()} title={formatDateTime(dataUpdatedAt, 'exact')}>
                {formatDateTime(dataUpdatedAt)}
              </time>
              .
            </span>
          )}
        </AlertMessage>
      )}
      {isLoading && <Loader />}
      <RuntimeView
        containerInfo={containerInfo}
        summary={summary}
        containerId={deployment.dockerContainerId}
        deploymentId={deployment.id}
        deployment={deployment}
        liveAvailable={online && requestErrorStatus(error) !== 404}
        disabled={terminalDisabled}
      />
    </div>
  );
};

const RuntimeView = ({
  containerInfo,
  containerId,
  deploymentId,
  deployment,
  disabled,
  summary,
  liveAvailable,
}: {
  summary?: ContainerSummaryView;
  liveAvailable: boolean;
  containerInfo?: ContainerRuntimeView | undefined;
  containerId?: string | undefined;
  deploymentId: string;
  deployment: DeploymentView;
  disabled?: boolean;
}) => {
  return (
    <div className="flex w-full min-w-0 flex-col gap-(--section-gap)">
      {summary && (
        <DeploymentContainerInfoTable
          summary={summary}
          deploymentId={deploymentId}
          health={
            <WorkloadContainerHealthCard
              resource={deployment}
              container={{
                id: summary.containerId,
                platformId: summary.platformId,
                name: summary.name,
                dockerNodeId: containerInfo?.dockerNodeId ?? null,
              }}
            />
          }
          container={containerInfo}
          displayOptions={{
            DisplayContainerName: true,
            DisplayStatus: false,
          }}
        />
      )}
      <RuntimeDiagnostics
        containerInfo={containerInfo}
        containerId={containerId}
        deploymentId={deploymentId}
        deployment={deployment}
        liveAvailable={liveAvailable}
        disabled={disabled}
      />
    </div>
  );
};

const RuntimeDiagnostics = ({
  containerInfo,
  containerId,
  deploymentId,
  deployment,
  disabled,
  liveAvailable,
}: {
  liveAvailable: boolean;
  containerInfo?: ContainerRuntimeView | undefined;
  containerId?: string | undefined;
  deploymentId: string;
  deployment: DeploymentView;
  disabled?: boolean;
}) => {
  const nid = normalizeDockerId(containerInfo?.id ?? containerId);
  const canViewLogs = liveAvailable && hasCapability(deployment, 'canViewLogs');
  const canInspect = liveAvailable && hasCapability(deployment, 'canInspect');
  const terminalDisabled = disabled || !hasCapability(deployment, 'canOpenTerminal');
  const views = [
    { value: 'logs', label: 'Logs', icon: ScrollText, disabled: !canViewLogs },
    { value: 'inspect', label: 'Inspect', icon: Braces, disabled: !canInspect },
    { value: 'terminal', label: 'Terminal', icon: Terminal, disabled: terminalDisabled },
    { value: 'stats', label: 'Stats', icon: ChartNoAxesCombined, disabled: false },
  ];
  const defaultView = views.find((view) => !view.disabled)?.value ?? 'stats';
  const [selected, setSelected] = useState(() => initialRuntimeTab(defaultView, canViewLogs));
  const activeView = views.some((view) => view.value === selected && !view.disabled) ? selected : defaultView;
  const statsView = activeView === 'stats';

  return (
    <TabActionsScope>
      <div
        className={cn(
          'scrollbar-transparent-track min-w-0',
          statsView ? 'flex flex-col gap-3' : 'rounded-lg border bg-sidebar shadow-xs',
        )}>
        <div
          className={cn(
            'flex flex-wrap items-center gap-2 px-3 py-2',
            statsView ? resourceTabBarClassName : 'border-b',
          )}>
          <Select value={activeView} onValueChange={setSelected}>
            <SelectTrigger aria-label="Container view" className="h-8 w-32 text-xs shadow-none">
              <SelectValue />
            </SelectTrigger>
            <SelectContent align="start">
              {views.map(({ value, label, icon: Icon, disabled }) => (
                <SelectItem key={value} value={value} disabled={disabled}>
                  <Icon aria-hidden="true" />
                  {label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <TabActionsSlot />
        </div>
        <div className={statsView ? 'min-w-0' : resourceTabCardContentClassName}>
          {activeView === 'logs' && (
            <DeploymentLogs key={`${deploymentId}:${nid}`} containerId={nid} deploymentId={deploymentId} />
          )}
          {activeView === 'inspect' && (
            <DeploymentInspect key={deploymentId} deploymentId={deploymentId} resourceId={deployment.containerId} />
          )}
          {activeView === 'terminal' && (
            <DeploymentExec
              key={`${deploymentId}:${nid}`}
              containerId={nid}
              deploymentId={deploymentId}
              disabled={disabled}
            />
          )}
          {activeView === 'stats' && (
            <DeploymentStats key={deploymentId} resource={containerInfo} deploymentId={deploymentId} />
          )}
        </div>
      </div>
    </TabActionsScope>
  );
};
