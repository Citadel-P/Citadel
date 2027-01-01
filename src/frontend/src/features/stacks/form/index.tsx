import { ActiveStackWorkflow } from '@/features/workflows/runs';
import { HostAction, HostStatus } from './host-actions';
import { useAtomValue } from 'jotai';
import { dirtyHostStack } from './host-state';
import { StackSummary } from './stack-summary';
import {
  WorkloadStatus,
  WorkloadDiagnostics,
  bindingsTab,
  workloadConfigTab,
} from '@/components/custom/workload-form-parts';
import { GenericActionBarButtons } from '@/components/custom/action-bar';
import { historyTab, resourceTags } from '@/components/custom/resource-form-parts';
import { ResourceRemovalActions } from '@/components/custom/resource-deletion';
import { ImageUpdate } from '@/components/custom/image-update';
import { WorkloadBindingNotice } from '@/components/custom/workload-binding-notice';
import { initialRuntimeTab } from '@/lib/monitoring-link';
import { WorkloadContainerHealthCard } from '@/features/workload-health/card';
import { DuplicateWorkloadButton } from '@/components/custom/resource-copies/duplicate-workload';
import { ResourceCopyKind } from '@/api/generated/api.types';
import { requestErrorMessage } from '@/lib/request-error';
import { RequiredFormComponents, ResourceFormDataHookResult } from '@/pages/types';
import { StackForm } from './form';
import { StackBindingsTab, SopsRequired } from './sops-bindings';
import { isFullCommitSha } from './git-source-fields';
import { StackActions, StopManagingStack } from './actions';
import { useStackGroup } from './hooks/useStackGroup';
import {
  ContainerRuntimeView,
  StackView,
  ResourceControlState,
  LatestActivityView,
  ActivityStatus,
  StackReleaseStatus,
  ContainerStateStatus,
  StackDriftMode,
  StackDrift,
  StackReleaseView,
  StackSource,
  ActorType,
  ResourceBindingScope,
  PlatformType,
  LicenseCapability,
} from '@/api/generated/api.types';
import { useLicenseEntitlements } from '@/features/license/use-license-entitlements';
import { hasCapability } from '@/lib/resource-capabilities';
import { updateActionLabel } from '@/lib/workload-apply';
import { AlertMessage } from '@/components/custom/alert-message';
import { StateBadge } from '@/components/custom/state-badge';
import { FailureActions, WorkloadActivityAlert } from '@/features/activities/workload-activity-alert';
import { useStackInfoGroup } from './hooks/useStackInfoGroup';
import { DataTable } from '@/components/ui/data-table';
import { StockFeatures, CellContext, ColumnDef } from '@tanstack/react-table';
import { ReactNode, useMemo, useState } from 'react';
import { PortsDisplay } from '@/components/custom/ports-display';
import { CopyToClipboard } from '@/components/custom/copy-to-clipboard';
import {
  CPUCell,
  DockerContainerCell,
  DockerImageCell,
  MemoryUsageCell,
  UpdateAvailableNotice,
} from '@/components/custom/common';
import { truncate } from '@/lib/truncate';
import { formatId } from '@/lib/utils';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { RuntimePanel } from '@/components/custom/runtime-panel';
import { StackLogs } from '@/features/docker-resources/containers/container-info/container-logs';
import { StackInspect } from '@/features/docker-resources/containers/container-info/container-inspect';
import { StackExec } from '@/features/docker-resources/containers/container-info/container-exec';
import { RuntimeTargetSelect } from '@/components/custom/runtime-target-select';
import { StackStats } from '@/features/docker-resources/containers/container-info/stack-stats';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Button } from '@/components/ui/button';
import {
  Calendar,
  Check,
  ChevronDown,
  Eye,
  FileText,
  Folder,
  Funnel,
  GitBranch,
  GitCommitHorizontal,
  Route,
  RotateCcw,
  Settings,
  User,
  Boxes,
  History,
  Braces,
  ChartNoAxesCombined,
  ScrollText,
  Terminal,
} from 'lucide-react';
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { useRead } from '@/lib/hooks';
import { useTaskSheet } from '@/lib/atoms';
import { Timestamp } from '@/components/custom/timestamp';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from '@/components/ui/sheet';
import { StackReleaseConfig } from './release-config';
import { GitRepositoryCompareAction } from '@/features/git-repos/browser/compare-dialog';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import { hasActionableStackDrift, isFirstStackDeploy } from '../actions';
import { getStackGitUpdateState, getStackImageUpdateStates, getStackGitWarning } from '../update-status';
import { EmptyValue } from '@/features/tags/components';
import { SwarmServiceListView, useServicesGroup } from '@/features/swarm-resources/services/hooks/useServicesGroup';
import { ServicesTable } from '@/features/swarm-resources/services/table';
import { ServiceInspect } from '@/features/swarm-resources/services/service-info/inspect';
import { ServiceTerminal } from '@/features/swarm-services/form/service-terminal';

const groupedStackActions = [
  StackActions.sync,
  StackActions.start,
  StackActions.stop,
  StackActions.pauseToggle,
  StackActions.delete,
];

function StackDeployAction({ resource }: { resource: StackView }) {
  return resource.stackSource === StackSource.Host ? (
    <HostAction key={resource.id + resource.rowVersion} stack={resource} action="Read" />
  ) : (
    <StackActions.deployToggle resource={resource} />
  );
}

export const StackFormComponents: RequiredFormComponents<StackView> = {
  AddForm: {
    Content: () => <StackForm mode="add" />,
  },
  EditForm: {
    Header: {
      Indicator: WorkloadStatus,
      Footer: StackSummary,
      PrimaryAction: StackDeployAction,
      ActionButtons: ({ resource }) => (
        <GenericActionBarButtons
          resource={resource}
          standaloneActions={[StackDeployAction]}
          actions={groupedStackActions}
        />
      ),
      Tags: resourceTags('Stack'),
      SecondaryActions: ({ resource }: { resource: StackView }) => (
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          {resource.stackSource !== StackSource.Host && (
            <DuplicateWorkloadButton resource={resource} kind={ResourceCopyKind.Stack} />
          )}
          <ResourceRemovalActions>
            <StopManagingStack key={resource.id + 'detach' + resource.rowVersion} stack={resource} />
          </ResourceRemovalActions>
          <StackActions.checkUpdates resource={resource} />
        </div>
      ),
    },
    SubHeader: ({ resource }: { resource: StackView }) => {
      return <StackSubHeader latestActivity={resource.latestActivityView ?? null} stack={resource} />;
    },
    TabActions: ({ resource }) => (
      <div className="flex items-center gap-2">
        {resource.stackSource === 'WebEditor' && resource.platformType === 'Docker' && resource.hasApplied && (
          <ActiveStackWorkflow stackId={resource.id} />
        )}
        <WorkloadDiagnostics resource={resource} kind="Stack" />
      </div>
    ),
    Tabs: [
      workloadConfigTab(StackForm),
      {
        label: 'Services',
        Icon: Boxes,
        disabled: (resource: StackView): boolean =>
          resource.status === StackReleaseStatus.Created && resource.stackSource !== StackSource.Host,
        Content: ({ resource }: { resource: StackView }) => {
          return <StackRuntime key={resource.id} stack={resource} />;
        },
      },
      {
        label: 'Releases',
        Icon: History,
        disabled: (resource: StackView): boolean => !hasCapability(resource, 'canViewReleases'),
        Content: ({ resource }: { resource: StackView }) => {
          return <StackReleasesTab stack={resource} />;
        },
      },
      bindingsTab(ResourceBindingScope.Stack, StackBindingsTab),
      historyTab('Stack'),
    ],
    useData: function (id: string): ResourceFormDataHookResult {
      const { stack, isLoading, error, refetch, isFetching } = useStackGroup(id);
      return { error, refetch, isFetching, item: stack, isLoading };
    },
  },
};

const StackSubHeader = ({ latestActivity, stack }: { stack: StackView; latestActivity: LatestActivityView | null }) => {
  return (
    <>
      <StackLatestActivity latestActivity={latestActivity} stack={stack} />
      {stack.needsSopsCredential && <SopsRequired stack={stack} />}
      <WorkloadBindingNotice resource={stack} />
      <HostStatus stack={stack} />
      <StackUpdateNotice stack={stack} />
      <StackDriftPanel stack={stack} />
    </>
  );
};

const StackUpdateNotice = ({ stack }: { stack: StackView }) => {
  const gitState = getStackGitUpdateState(stack);
  const deployedCommit = gitState?.currentCommitSha;
  const actionLabel = updateActionLabel(stack, isFirstStackDeploy(stack) ? 'Deploy' : 'Redeploy');
  const updates = getStackImageUpdateStates(stack).filter((state) => state.updateAvailable);
  const images = updates.length > 0 && (
    <div className="flex min-w-0 flex-col gap-1.5">
      {updates.map((state) => (
        <div
          key={`${state.serviceName}-${state.imageName}`}
          className="flex min-w-0 flex-wrap items-center gap-1.5 text-xs">
          <span className="font-medium text-foreground">{state.serviceName}</span>
          <span className="max-w-72 truncate" title={state.imageName}>
            {state.imageName}
          </span>
          <ImageUpdate state={state} image={state.imageName} />
        </div>
      ))}
    </div>
  );

  if (gitState?.remoteCommitSha && deployedCommit && gitState.remoteCommitSha !== deployedCommit) {
    const imageDetails = images && (
      <Collapsible className="w-full min-w-0">
        <CollapsibleTrigger className="group inline-flex items-center gap-1 py-1 text-xs hover:underline">
          {updates.length} image {updates.length === 1 ? 'update' : 'updates'}
          <ChevronDown aria-hidden className="size-3 group-data-[state=open]:rotate-180" />
        </CollapsibleTrigger>
        <CollapsibleContent>{images}</CollapsibleContent>
      </Collapsible>
    );
    const compare = stack.source?.gitRepositoryId && (
      <GitRepositoryCompareAction
        key={`${stack.source.gitRepositoryId}:${deployedCommit}:${gitState.remoteCommitSha}`}
        repositoryId={stack.source.gitRepositoryId}
        repositoryName={stack.source.gitRepositoryName}
        baseCommitSha={deployedCommit}
        headCommitSha={gitState.remoteCommitSha}
        watchPaths={stack.spec?.$type === 'Git' ? stack.spec.watchPaths : stack.source.watchPaths}
      />
    );
    const warning = getStackGitWarning(gitState);
    if (warning) {
      return (
        <AlertMessage type="warning" title={warning.title} action={compare} defaultExpanded>
          {warning.description}
          {imageDetails}
        </AlertMessage>
      );
    }
    return (
      <UpdateAvailableNotice
        title="Git update available:"
        actionLabel={actionLabel}
        targetLabel="stack"
        sourceLabel={`${stack.source?.gitRepositoryName ?? 'Git Repository'}${stack.source?.branch ? `/${stack.source.branch}` : ''}`}
        sourceTitle={stack.source?.gitRepositoryName ?? undefined}
        currentLabel={formatId(deployedCommit)}
        nextLabel={formatId(gitState.remoteCommitSha)}
        currentTitle={deployedCommit}
        nextTitle={gitState.remoteCommitSha}
        actions={compare}>
        {imageDetails}
      </UpdateAvailableNotice>
    );
  }

  if (!images) return null;

  return (
    <AlertMessage
      defaultExpanded
      type="info"
      title={updates.length === 1 ? 'Image update available' : 'Image updates available'}>
      <div className="flex min-w-0 flex-col gap-2">
        {actionLabel && (
          <span>
            Click {actionLabel} to apply {updates.length === 1 ? 'this update' : 'these updates'}.
          </span>
        )}
        {images}
      </div>
    </AlertMessage>
  );
};
const StackLatestActivity = ({
  latestActivity,
  stack,
}: {
  latestActivity: LatestActivityView | null;
  stack: StackView;
}) => {
  if (!latestActivity) return;
  if (latestActivity?.status === ActivityStatus.Success) {
    return;
  }
  if (latestActivity?.info.$type === 'StackDegraded' || latestActivity?.info.$type === 'StackDriftDetected') {
    if (stack.status !== StackReleaseStatus.Degraded) return null;

    return (
      <AlertMessage date={latestActivity?.createdAt} type={'warning'}>
        <div className="flex flex-wrap gap-2 items-center ">{latestActivity?.info.reason}</div>
      </AlertMessage>
    );
  }
  if (
    stack.status === StackReleaseStatus.Healthy &&
    latestActivity.status === ActivityStatus.Failure &&
    (latestActivity.info.$type === 'StackApplied' || latestActivity.info.$type === 'StackRollback')
  ) {
    return (
      <AlertMessage
        title="Previous stack operation failed"
        date={latestActivity.createdAt}
        type="warning"
        action={<FailureActions activityId={latestActivity.id} />}>
        The stack is currently healthy. The last operation failed.
      </AlertMessage>
    );
  }
  return <WorkloadActivityAlert activity={latestActivity} kind="Stack" resource={stack} />;
};

const StackRuntime = ({ stack }: { stack: StackView }) => {
  if (stack.platformType === PlatformType.DockerSwarm) return <SwarmStackRuntime stack={stack} />;

  return <StandaloneStackRuntime stack={stack} />;
};

const SwarmStackRuntime = ({ stack }: { stack: StackView }) => {
  const platformId = stack.platformId ?? '';
  const { items, isLoading } = useServicesGroup(platformId);
  const stackInfo = useStackInfoGroup(stack.id, platformId);
  const services = useMemo(
    () => items.filter((service) => service.labels[STACK_ID_LABEL]?.toLowerCase() === stack.id.toLowerCase()),
    [items, stack.id],
  );
  const tasks = useMemo(() => services.flatMap((service) => service.tasks), [services]);
  const containers = useMemo(
    () => stackInfo.containersInfo.filter((container) => container.isSwarmTask),
    [stackInfo.containersInfo],
  );
  const containerNames = useMemo(
    () =>
      containers.map((container) => container.name?.replace(/^\//, '')).filter((name): name is string => Boolean(name)),
    [containers],
  );
  const canViewLogs = services.some((service) => service.capabilities?.canViewLogs === true);
  const canInspect = services.some((service) => service.capabilities?.canInspect === true);

  if (!platformId) {
    return (
      <AlertMessage type="warning">
        <div className="truncate">The Stack has no Platform assigned.</div>
      </AlertMessage>
    );
  }

  if (!isLoading && services.length === 0) {
    return <ImportedComposeStackRuntime stack={stack} stackInfo={stackInfo} />;
  }

  return (
    <div className="flex w-full flex-col gap-4">
      <ServicesTable
        items={services}
        isLoading={isLoading}
        actions={{}}
        platformId={platformId}
        selectable={false}
        showActions={false}
        taskContainers={containers}
        healthResource={stack}
        emptyState={{
          title: 'No Stack services found.',
          description: 'No Services owned by this Stack are present in the latest Swarm inventory.',
        }}
      />
      {services.length > 0 && (
        <StackRuntimeDiagnostics
          logs={canViewLogs && <StackLogs key={stack.id} stackId={stack.id} containers={containerNames} />}
          inspect={canInspect && <SwarmStackInspect platformId={platformId} services={services} />}
          terminal={
            tasks.length > 0 && <ServiceTerminal platformId={platformId} tasks={tasks} tasksLoading={isLoading} />
          }
          stats={<StackStats key={stack.id} stackId={stack.id} containers={containers} />}
        />
      )}
    </div>
  );
};

const SwarmStackInspect = ({ platformId, services }: { platformId: string; services: SwarmServiceListView[] }) => {
  const availableServices = services.filter((service) => service.capabilities?.canInspect === true);
  const [selectedServiceId, setSelectedServiceId] = useState<string>();
  const selectedService = getSelectedSwarmStackService(availableServices, selectedServiceId);

  if (!selectedService) return null;

  return (
    <div className="relative">
      <div className="absolute top-4 right-6 z-10">
        <StackRuntimeTargetFilter
          label="Inspect Service"
          tooltip="Service"
          value={selectedService.id}
          options={availableServices.map((service) => ({ value: service.id, label: service.name }))}
          onValueChange={setSelectedServiceId}
        />
      </div>
      <ServiceInspect service={{ id: selectedService.id, platformId }} />
    </div>
  );
};

const getSelectedSwarmStackService = (services: SwarmServiceListView[], selectedServiceId?: string) =>
  services.find((service) => service.id === selectedServiceId) ?? services[0];

const STACK_ID_LABEL = 'com.citadel.stack-id';

const ImportedComposeStackRuntime = ({
  stack,
  stackInfo,
}: {
  stack: StackView;
  stackInfo: ReturnType<typeof useStackInfoGroup>;
}) => {
  const composeContainers = useMemo(
    () => stackInfo.containersInfo.filter((container) => !container.isSwarmTask),
    [stackInfo.containersInfo],
  );

  if (stackInfo.isLoading || stackInfo.error) {
    return (
      <StackContainersRuntime
        stack={stack}
        containersInfo={composeContainers}
        isLoading={stackInfo.isLoading}
        error={stackInfo.error}
      />
    );
  }

  if (composeContainers.length === 0) {
    return (
      <ServicesTable
        items={[]}
        isLoading={false}
        actions={{}}
        platformId={stack.platformId ?? ''}
        healthResource={stack}
        selectable={false}
        showActions={false}
        emptyState={{
          title: 'No Stack services found.',
          description: 'No Services owned by this Stack are present in the latest Swarm inventory.',
        }}
      />
    );
  }

  return (
    <div className="flex w-full flex-col gap-4">
      <AlertMessage type="info" title="Awaiting first Swarm Apply">
        This imported Compose project is still running as containers. Its first successful Apply will replace it with
        native Swarm Services.
      </AlertMessage>
      <StackContainersRuntime
        stack={stack}
        containersInfo={composeContainers}
        isLoading={false}
        error={stackInfo.error}
      />
    </div>
  );
};

const StandaloneStackRuntime = ({ stack }: { stack: StackView }) => {
  const stackInfo = useStackInfoGroup(stack.id, stack.platformId ?? undefined);

  return <StackContainersRuntime stack={stack} {...stackInfo} />;
};

const StackContainersRuntime = ({
  stack,
  containersInfo,
  isLoading,
  error,
}: {
  stack: StackView;
  containersInfo: ContainerRuntimeView[];
  isLoading: boolean;
  error: ReturnType<typeof useStackInfoGroup>['error'];
}) => {
  if (error)
    return (
      <div className="mb-2">
        <AlertMessage type="warning">
          <div className="truncate">{error}</div>
        </AlertMessage>
      </div>
    );

  return (
    <div className="flex w-full flex-col gap-4">
      <StackContainersTable
        stack={stack}
        containers={containersInfo}
        isLoading={isLoading}
        platformId={stack.platformId ?? undefined}
      />
      <StackContainerDiagnostics stack={stack} containers={containersInfo} />
    </div>
  );
};

const gitCommitColumn: ColumnDef<StockFeatures, StackReleaseView> = {
  id: 'commit',
  header: () => <span>Commit</span>,
  cell: ({ row }) => {
    const { source, version } = row.original;
    const sha = source?.resolvedCommitSha;
    return source?.sourceType === StackSource.Git && sha && isFullCommitSha(sha) ? (
      <CopyToClipboard
        textToCopy={sha}
        copyLabel={`Copy commit SHA for v${version}`}
        transform={formatId}
        textClassName="font-mono text-xs"
      />
    ) : (
      <EmptyValue />
    );
  },
};

const StackReleasesTab = ({ stack }: { stack: StackView }) => {
  const formatDateTime = useProfileDateTimeFormatter();
  const { data, isLoading, error } = useRead(
    'listStackReleases',
    { stackId: stack.id },
    {
      cacheRevision: String(stack.rowVersion),
      gcTime: 0,
    },
  );
  const { open: openSheet } = useTaskSheet('Stack');
  const [previewId, setPreviewId] = useState<string | null>(null);
  const releases = data?.data.releases ?? [];
  const previewRelease = releases.find((r) => r.id === previewId);
  const current = releases.find((r) => r.id === stack.currentStackReleaseId);
  // A failed Apply can leave only historical releases, newest first.
  const base =
    current && current !== previewRelease
      ? current
      : releases.find((r) => r !== previewRelease && isRollbackCandidateRelease(r));
  const canRollback =
    useAtomValue(dirtyHostStack) !== stack.id &&
    hasCapability(stack, 'canApply') &&
    stack.controlState !== ResourceControlState.Processing;

  const columns = useMemo<ColumnDef<StockFeatures, StackReleaseView>[]>(
    () => [
      {
        accessorKey: 'version',
        header: () => <span>Version</span>,
        cell: ({ row }) => (
          <span className="flex flex-wrap items-center gap-2 font-normal">
            v{row.original.version}
            {row.original.id === stack.currentStackReleaseId && <StateBadge value="Current" tone="success" />}
          </span>
        ),
      },

      {
        accessorKey: 'source',
        header: () => <span>Source</span>,
        cell: ({ row }) => <StackReleaseSourceCell release={row.original} />,
      },
      ...(stack.stackSource === StackSource.Git ? [gitCommitColumn] : []),
      {
        accessorKey: 'actorName',
        header: () => <span>Created By</span>,
        cell: ({ row }) => <StackReleaseActorCell release={row.original} />,
      },
      {
        accessorKey: 'createdAt',
        header: () => <span>Created At</span>,
        cell: ({ row }) => <Timestamp value={row.original.createdAt} formatDateTime={formatDateTime} />,
      },
      {
        id: 'actions',
        header: () => <span className="sr-only">Actions</span>,
        cell: ({ row }) => {
          const release = row.original;
          const git = release.spec.$type === StackSource.Git;
          const commit = rollbackCommit(release);
          const current = release.id === stack.currentStackReleaseId;
          const canRollbackRelease = !current && canRollback && isRollbackCandidateRelease(release);

          return (
            <div className="flex items-center justify-end gap-2">
              <Button
                type="button"
                size="icon"
                variant="outline"
                title="Preview Config"
                onClick={() => setPreviewId(release.id)}>
                <Eye className="size-3.5 " />
              </Button>
              <ActionWithDialog
                name={stack.name}
                title="Rollback"
                description={
                  release.spec.$type === 'Host'
                    ? 'Deploy this release’s saved inputs with current bindings. Host files stay unchanged. Live data and mutable image tags cannot be restored.'
                    : git && commit
                      ? `This will deploy commit ${formatId(commit)} and keep the Stack pinned to it. Clear Pin Commit SHA in Config to resume branch updates.`
                      : undefined
                }
                icon={<RotateCcw className="size-3 " />}
                iconPosition="left"
                variant="outline"
                disabled={!canRollbackRelease || (git && !commit)}
                disabledReason={
                  current
                    ? 'This release is already current.'
                    : git && !commit
                      ? 'This release has no verified Git commit for this repository.'
                      : undefined
                }
                targetClassName="h-8 max-w-none flex-none px-3 font-normal "
                onClick={() =>
                  openSheet({
                    kind: 'stackRollback',
                    payload: {
                      stackId: stack.id,
                      releaseId: release.id,
                      name: stack.name,
                      platformName: stack.platformName,
                      version: release.version,
                    },
                  })
                }
              />
            </div>
          );
        },
      },
    ],
    [
      canRollback,
      openSheet,
      stack.currentStackReleaseId,
      stack.id,
      stack.name,
      stack.platformName,
      stack.stackSource,
      formatDateTime,
    ],
  );

  if (error) {
    return (
      <AlertMessage type="warning" title="Could not load Stack releases">
        {requestErrorMessage(error)}
      </AlertMessage>
    );
  }

  return (
    <div className="flex w-full flex-col gap-3">
      {releases.length === 0 && !isLoading ? (
        <div className="rounded-sm border border-dashed px-4 py-6 text-sm text-center text-muted-foreground">
          No releases yet. Deploy the full Stack successfully to see its first release.
        </div>
      ) : (
        <div>
          <DataTable
            columns={columns}
            data={releases}
            isLoading={isLoading}
            mobileColumns={stack.stackSource === StackSource.Git ? ['version'] : undefined}
            columnClassNames={stack.stackSource === StackSource.Git ? { actions: 'max-md:w-40' } : undefined}
          />
        </div>
      )}

      <Sheet open={!!previewRelease} onOpenChange={(open) => !open && setPreviewId(null)}>
        <SheetContent
          onOpenAutoFocus={(event) => event.preventDefault()}
          side="top"
          className="mx-auto w-300 max-w-[100vw] rounded-b-md">
          <SheetHeader>
            <SheetTitle>Release v{previewRelease?.version} configuration</SheetTitle>
            <SheetDescription>
              {previewRelease && releasePreviewDescription(previewRelease, base, current)}
            </SheetDescription>
          </SheetHeader>
          {previewRelease && (
            <div className="flex flex-col gap-4 p-4 pt-0 pb-2">
              <StackReleaseSourceDetails release={previewRelease} />
              <StackReleaseConfig stack={stack} release={previewRelease} base={base} />
            </div>
          )}
        </SheetContent>
      </Sheet>
    </div>
  );
};

function releasePreviewDescription(
  selected: StackReleaseView,
  base: StackReleaseView | undefined,
  current: StackReleaseView | undefined,
) {
  if (!base) return 'Read-only snapshot. No other deployed version is available for comparison.';
  if (!current) return `Comparing successful releases v${base.version} and v${selected.version}.`;
  if (selected === current) return `Changes since the previous successful release, v${base.version}.`;
  if (selected.spec.$type !== StackSource.Git) return 'Compare the current deployment with the selected release.';
  return rollbackCommit(selected)
    ? 'Rollback applies these settings and pins the recorded Git commit.'
    : 'Rollback is unavailable because the Git commit could not be verified.';
}

const StackReleaseActorCell = ({ release }: { release: StackReleaseView }) => (
  <span className="flex min-w-0 items-center gap-2 text-sm " title={release.createdByActorId}>
    <span className="shrink-0 text-foreground/80 ">{getReleaseActorIcon(release.actorType)}</span>
    <span className="truncate text-sm">{release.actorName}</span>
  </span>
);

const StackReleaseSourceCell = ({ release }: { release: StackReleaseView }) => {
  const source = release.source;

  if (release.spec.$type === 'Host') return <span>Host files</span>;
  if (!source) {
    return <span className="text-sm text-muted-foreground">Stored spec</span>;
  }

  if (source.sourceType === StackSource.Git) {
    const { branch, gitRepositoryName, workingDirectory } = source;
    return (
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm max-md:justify-end">
        <span className="flex min-w-0 items-center gap-1.5">
          <GitBranch className="size-3.5 shrink-0 text-muted-foreground" />
          {gitRepositoryName && (
            <span className="max-w-40 truncate text-muted-foreground" title={gitRepositoryName}>
              {gitRepositoryName}
            </span>
          )}
          {branch && (
            <span className="max-w-48 truncate" title={branch}>
              {branch}
            </span>
          )}
          {!branch && !gitRepositoryName && 'Git'}
        </span>
        {workingDirectory && (
          <span
            className="flex min-w-0 items-center gap-1.5 text-muted-foreground"
            title={`Working directory: ${workingDirectory}`}>
            <Folder className="size-3.5 shrink-0" />
            <span className="max-w-48 truncate">{workingDirectory}</span>
          </span>
        )}
      </div>
    );
  }

  return <span className="text-sm text-muted-foreground">{source.sourceType}</span>;
};

const StackReleaseSourceDetails = ({ release }: { release: StackReleaseView }) => {
  const formatDateTime = useProfileDateTimeFormatter();
  const source = release.source;

  if (!source || source.sourceType !== StackSource.Git) {
    return (
      <div className="grid gap-3 text-sm">
        <ReleaseMetaItem
          icon={getReleaseActorIcon(release.actorType)}
          value={release.actorName}
          title={release.createdByActorId}
        />
        <ReleaseMetaItem
          icon={<Calendar className="size-3.5" />}
          value={<Timestamp value={release.createdAt} formatDateTime={formatDateTime} className="text-inherit" />}
        />
        <ReleaseMetaItem
          icon={<FileText className="size-3.5" />}
          value={release.spec.$type === 'Host' ? 'Host files' : (source?.sourceType ?? 'Stored spec')}
        />
      </div>
    );
  }

  return (
    <div className="grid gap-x-8 gap-y-3 text-sm md:grid-cols-2">
      <div className="grid content-start gap-3">
        <ReleaseMetaItem
          icon={getReleaseActorIcon(release.actorType)}
          value={release.actorName}
          title={release.createdByActorId}
        />
        <ReleaseMetaItem
          icon={<Calendar className="size-3.5" />}
          value={<Timestamp value={release.createdAt} formatDateTime={formatDateTime} className="text-inherit" />}
        />
        {source.gitRepositoryName && (
          <ReleaseMetaItem icon={<Route className="size-3.5" />} value={source.gitRepositoryName} />
        )}
        <ReleaseMetaItem icon={<GitBranch className="size-3.5" />} value={source.branch ?? <EmptyValue />} />
        <ReleaseMetaItem
          icon={<GitCommitHorizontal className="size-3.5" />}
          value={source.resolvedCommitSha ? formatId(source.resolvedCommitSha) : <EmptyValue />}
          title={source.resolvedCommitSha}
        />
      </div>
      <dl className="grid min-w-0 content-start grid-cols-[auto_1fr] items-baseline gap-3">
        <SourcePathRow label="Working directory" paths={source.workingDirectory ? [source.workingDirectory] : []} />
        <SourcePathRow label="Compose files" paths={source.composePaths} />
        <SourcePathRow label="Environment files" paths={source.envFilePaths} />
        <SourcePathRow label="Watch paths" paths={source.watchPaths} />
      </dl>
    </div>
  );
};

const ReleaseMetaItem = ({ icon, value, title }: { icon: ReactNode; value: ReactNode; title?: string | null }) => (
  <div className="flex min-w-0 items-center gap-2">
    <span className="shrink-0 text-foreground/80">{icon}</span>
    <span
      className="min-w-0 truncate text-muted-foreground"
      title={title ?? (typeof value === 'string' ? value : undefined)}>
      {value}
    </span>
  </div>
);

const SourcePathRow = ({ label, paths }: { label: string; paths?: string[] | null }) =>
  paths?.length ? (
    <>
      <dt className="text-muted-foreground">{label}</dt>
      <dd className="min-w-0 font-mono text-xs wrap-anywhere">
        {paths.map((path) => (
          <div key={path}>{path}</div>
        ))}
      </dd>
    </>
  ) : null;

const getReleaseActorIcon = (actorType: ActorType) =>
  actorType === ActorType.System ? <Settings className="size-3.5" /> : <User className="size-3.5" />;

function rollbackCommit({ spec, source }: StackReleaseView) {
  if (spec.$type !== 'Git' || source?.sourceType !== StackSource.Git || source.gitRepositoryId !== spec.gitRepoId)
    return undefined;
  return isFullCommitSha(source.resolvedCommitSha) ? source.resolvedCommitSha : undefined;
}

const isRollbackCandidateRelease = (release: StackReleaseView) => release.status === StackReleaseStatus.Healthy;

const StackDriftPanel = ({ stack }: { stack: StackView }) => {
  const { hasCapability: hasLicenseCapability } = useLicenseEntitlements();
  const isSwarmStack = stack.platformType === PlatformType.DockerSwarm;
  const driftDetectionDisabled = stack.driftPolicy?.mode === StackDriftMode.Disabled;
  const driftEligibleStatus =
    stack.status === StackReleaseStatus.Healthy || stack.status === StackReleaseStatus.Degraded;
  const queryEnabled =
    (stack.hasApplied || stack.imported) &&
    !isSwarmStack &&
    !driftDetectionDisabled &&
    driftEligibleStatus &&
    stack.controlState !== ResourceControlState.Processing;
  const { data, error } = useRead('getStackDrift', { stackId: stack.id }, { enabled: queryEnabled });
  const report = data?.data;

  if (isSwarmStack) return null;

  if (driftDetectionDisabled) {
    return (
      <AlertMessage type="info" title="Drift detection disabled" className="my-0">
        Enable drift management in Config to compare the compose file with the running stack containers.
      </AlertMessage>
    );
  }

  if (!queryEnabled) return null;

  if (error) {
    return (
      <AlertMessage type="warning" title="Drift check failed" className="my-0">
        {requestErrorMessage(error)}
      </AlertMessage>
    );
  }

  if (!report?.hasDrift) return;

  const actionable = hasActionableStackDrift(stack, report);
  const details = report.drifts.map(formatStackDrift).join('; ');
  const hasUnhealthyService = report.drifts.some((drift) => drift.$type === 'ContainerUnhealthy');

  return (
    <AlertMessage
      type="warning"
      title={`${report.drifts.length} drift item${report.drifts.length === 1 ? '' : 's'}`}
      defaultExpanded={hasUnhealthyService}
      className="my-0">
      <div className="flex w-full flex-col gap-2 md:flex-row md:items-center md:justify-between">
        <div className="min-w-0">
          <span>{details}</span>
          {hasUnhealthyService && (
            <p>Open Services to review container health and logs. Check that the service can reach its dependencies.</p>
          )}
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {stack.imported && (
            <span className="text-xs">Compared with imported services. Deploy to enable repairs.</span>
          )}
          {!stack.imported && report.hasStructuralDrift && <span className="text-xs">Reapply required</span>}
          {!stack.imported &&
            !report.hasStructuralDrift &&
            actionable &&
            !hasLicenseCapability(LicenseCapability.OperationalGuardrails) && (
              <span className="text-xs">Activate Operational Guardrails to reconcile</span>
            )}
          {!stack.imported &&
            !report.hasStructuralDrift &&
            !actionable &&
            report.drifts.some((drift) => drift.$type === 'ExtraContainer') && (
              <span className="text-xs">Extra-container removal requires opt-in in Config</span>
            )}
        </div>
      </div>
    </AlertMessage>
  );
};

const StackContainerDiagnostics = ({ stack, containers }: { stack: StackView; containers: ContainerRuntimeView[] }) => {
  const canViewLogs = hasCapability(stack, 'canViewLogs');
  const canInspect = hasCapability(stack, 'canInspect');
  const canOpenTerminal = hasCapability(stack, 'canOpenTerminal');
  const [inspectContainerId, setInspectContainerId] = useState<string | undefined>();
  const [terminalContainerId, setTerminalContainerId] = useState<string | undefined>();
  const containerNames = useMemo(
    () =>
      containers.map((container) => container.name?.replace(/^\//, '')).filter((name): name is string => Boolean(name)),
    [containers],
  );
  const hasContainers = containers.length > 0;
  const inspectContainer = getSelectedStackContainer(containers, inspectContainerId);
  const terminalContainer = getSelectedStackContainer(containers, terminalContainerId);
  const terminalDisabled =
    !canOpenTerminal ||
    !terminalContainer ||
    terminalContainer.state !== ContainerStateStatus.Running ||
    !hasCapability(terminalContainer, 'canOpenTerminal');
  return (
    <StackRuntimeDiagnostics
      logs={canViewLogs && <StackLogs key={stack.id} stackId={stack.id} containers={containerNames} />}
      inspect={
        canInspect &&
        hasContainers && (
          <StackContainerInspect
            stackId={stack.id}
            containers={containers}
            selectedContainer={inspectContainer}
            onSelectContainer={setInspectContainerId}
          />
        )
      }
      terminal={
        canOpenTerminal &&
        hasContainers && (
          <StackContainerTerminal
            stackId={stack.id}
            containers={containers}
            selectedContainer={terminalContainer}
            onSelectContainer={setTerminalContainerId}
            disabled={terminalDisabled}
          />
        )
      }
      stats={<StackStats key={stack.id} stackId={stack.id} containers={containers} />}
    />
  );
};

const StackRuntimeDiagnostics = ({
  logs,
  inspect,
  terminal,
  stats,
}: Record<'logs' | 'inspect' | 'terminal' | 'stats', ReactNode>) => {
  const views = [
    { value: 'logs', label: 'Logs', icon: ScrollText, content: logs },
    { value: 'inspect', label: 'Inspect', icon: Braces, content: inspect },
    { value: 'terminal', label: 'Terminal', icon: Terminal, content: terminal },
    { value: 'stats', label: 'Stats', icon: ChartNoAxesCombined, content: stats },
  ];
  const defaultView = views.find((view) => view.content);
  const [selected, setSelected] = useState(() => initialRuntimeTab(defaultView?.value ?? 'stats', Boolean(logs)));
  const activeView = views.find((view) => view.value === selected && view.content) ?? defaultView;

  return (
    <RuntimePanel
      terminal={activeView?.value === 'terminal'}
      picker={
        <Select value={activeView?.value ?? 'stats'} onValueChange={setSelected}>
          <SelectTrigger aria-label="Stack view" className="h-8 w-32 text-xs shadow-none">
            <SelectValue />
          </SelectTrigger>
          <SelectContent align="start">
            {views.map(({ value, label, icon: Icon, content }) => (
              <SelectItem key={value} value={value} disabled={!content}>
                <Icon aria-hidden="true" />
                {label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      }>
      {activeView?.content}
    </RuntimePanel>
  );
};

const StackContainerInspect = ({
  stackId,
  containers,
  selectedContainer,
  onSelectContainer,
}: {
  stackId: string;
  containers: ContainerRuntimeView[];
  selectedContainer?: ContainerRuntimeView;
  onSelectContainer: (containerId: string) => void;
}) => {
  if (!selectedContainer) {
    return <div className="text-sm text-muted-foreground">No containers available</div>;
  }

  return (
    <div className="relative">
      <div className="absolute top-4 right-6 z-10">
        <StackRuntimeTargetFilter
          label="Inspect container"
          tooltip="Container"
          value={selectedContainer.id}
          options={containers.map((container) => ({ value: container.id, label: getStackContainerLabel(container) }))}
          onValueChange={onSelectContainer}
        />
      </div>
      <StackInspect
        key={`${stackId}-${selectedContainer.id}`}
        stackId={stackId}
        containerId={selectedContainer.id}
        platformId={selectedContainer.platformId}
        dockerNodeId={selectedContainer.dockerNodeId}
      />
    </div>
  );
};

const StackContainerTerminal = ({
  stackId,
  containers,
  selectedContainer,
  onSelectContainer,
  disabled,
}: {
  stackId: string;
  containers: ContainerRuntimeView[];
  selectedContainer?: ContainerRuntimeView;
  onSelectContainer: (containerId: string) => void;
  disabled?: boolean;
}) => {
  if (!selectedContainer) {
    return <div className="text-sm text-muted-foreground">No containers available</div>;
  }

  return (
    <div className="h-full">
      {disabled && (
        <div className="p-3">
          <AlertMessage type="warning">
            {selectedContainer.state !== ContainerStateStatus.Running
              ? 'Selected container is not running'
              : 'You do not have terminal access to this container.'}
          </AlertMessage>
        </div>
      )}
      <StackExec
        key={`${stackId}-${selectedContainer.id}`}
        stackId={stackId}
        containerId={selectedContainer.id}
        disabled={disabled}
        toolbarStart={
          <StackTerminalContainerSelect
            containers={containers}
            selectedContainer={selectedContainer}
            onSelectContainer={onSelectContainer}
          />
        }
      />
    </div>
  );
};

const StackTerminalContainerSelect = ({
  containers,
  selectedContainer,
  onSelectContainer,
}: {
  containers: ContainerRuntimeView[];
  selectedContainer: ContainerRuntimeView;
  onSelectContainer: (containerId: string) => void;
}) => {
  return (
    <RuntimeTargetSelect
      value={selectedContainer.id}
      options={containers.map((container) => ({
        value: container.id,
        label: getStackContainerLabel(container),
      }))}
      placeholder="Select a container"
      ariaLabel="Container"
      onValueChange={onSelectContainer}
    />
  );
};

const StackRuntimeTargetFilter = ({
  label,
  tooltip,
  value,
  options,
  onValueChange,
}: {
  label: string;
  tooltip: string;
  value: string;
  options: { value: string; label: string }[];
  onValueChange: (value: string) => void;
}) => {
  return (
    <Popover>
      <TooltipProvider delayDuration={200}>
        <Tooltip>
          <TooltipTrigger asChild>
            <PopoverTrigger asChild>
              <Button
                size="icon-sm"
                variant="outline"
                className="h-7 w-7 rounded-full bg-background shadow-sm"
                aria-label={`${tooltip} filter`}>
                <Funnel className="h-3.5 w-3.5" />
              </Button>
            </PopoverTrigger>
          </TooltipTrigger>
          <TooltipContent side="left">{tooltip}</TooltipContent>
        </Tooltip>
      </TooltipProvider>
      <PopoverContent align="end" side="left" className="w-64 p-2">
        <div className="px-2 pb-2 text-xs font-medium text-muted-foreground">{label}</div>
        <div className="max-h-64 overflow-auto">
          {options.map((option) => {
            const selected = value === option.value;
            return (
              <button
                type="button"
                key={option.value}
                className="flex w-full items-center gap-2 rounded-sm px-2 py-1.5 text-left text-sm hover:bg-accent"
                onClick={() => onValueChange(option.value)}>
                <span
                  className={cn(
                    'flex size-4 shrink-0 items-center justify-center border',
                    selected && 'bg-primary text-primary-foreground',
                  )}>
                  {selected && <Check className="size-3" />}
                </span>
                <span className="truncate" title={option.label}>
                  {option.label}
                </span>
              </button>
            );
          })}
        </div>
      </PopoverContent>
    </Popover>
  );
};

const formatStackDrift = (drift: StackDrift) => {
  switch (drift.$type) {
    case 'MissingContainer':
      return `${drift.serviceName} is missing`;
    case 'ExtraContainer':
      return `${drift.serviceName} has an extra container`;
    case 'ContainerStopped':
      return `${drift.serviceName} is stopped`;
    case 'ContainerPaused':
      return `${drift.serviceName} is paused`;
    case 'ContainerUnhealthy':
      return `${drift.serviceName} failed its Docker health check`;
    case 'ImageMismatch':
      return `${drift.serviceName} image changed`;
    case 'ConfigHashMismatch':
      return `${drift.serviceName} config changed`;
    default:
      return 'Unknown drift';
  }
};

const getSelectedStackContainer = (containers: ContainerRuntimeView[], selectedContainerId?: string) => {
  return containers.find((container) => container.id === selectedContainerId) ?? containers[0];
};

const getStackContainerLabel = (container: ContainerRuntimeView) => {
  const name = container.name?.replace(/^\//, '');
  if (name) return name;

  return container.id?.slice(0, 12) ?? 'Container';
};

type StackContainerRow = ContainerRuntimeView & { healthResource: StackView };

const StackContainerHealthCell = ({ row }: CellContext<StockFeatures, StackContainerRow, unknown>) => (
  <WorkloadContainerHealthCard resource={row.original.healthResource} container={row.original} />
);

const StackContainersTable = ({
  stack,
  containers,
  isLoading,
  platformId,
}: {
  containers: ContainerRuntimeView[];
  isLoading: boolean;
  platformId?: string;
  stack: StackView;
}) => {
  const columns = useMemo(() => getStackContainerColumns(platformId), [platformId]);
  const rows = useMemo(
    () => containers.map((container) => ({ ...container, healthResource: stack })),
    [containers, stack],
  );

  return <DataTable columns={columns} data={rows} isLoading={isLoading} />;
};

const getStackContainerColumns = (platformId?: string): ColumnDef<StockFeatures, StackContainerRow>[] => [
  {
    accessorKey: 'name',
    header: () => <span>Name</span>,
    cell: ({ row }) =>
      platformId ? (
        <DockerContainerCell
          name={row.original.name}
          id={row.original.id}
          state={row.original.state}
          platformId={platformId}
        />
      ) : (
        <span>{truncate(row.original.name?.replace(/^\//, '') ?? '', 24)}</span>
      ),
  },
  {
    accessorKey: 'image',
    header: () => <span>Image</span>,
    cell: ({ row }) => (
      <DockerImageCell>
        <span title={row.original.image}>{truncate(row.original.image || row.original.imageId, 32)}</span>
      </DockerImageCell>
    ),
  },
  {
    accessorKey: 'id',
    header: () => <span>ID</span>,
    cell: ({ row }) => (
      <CopyToClipboard
        textToCopy={row.original.id}
        transform={() => row.original.id?.slice(0, 12)}
        groupClassName="rowid"
      />
    ),
  },
  {
    accessorKey: 'ports',
    header: () => <span>Ports</span>,
    cell: ({ row }) => <PortsDisplay ports={row.original.ports ?? {}} compact maxVisible={1} empty={<EmptyValue />} />,
  },
  {
    id: 'health',
    header: 'Health',
    cell: StackContainerHealthCell,
    enableSorting: false,
  },
  {
    accessorKey: 'cpu',
    header: () => <span>CPU</span>,
    cell: ({ row }) => <CPUCell state={row.original.state} stats={row.original.containerStat} />,
  },
  {
    accessorKey: 'memory',
    header: () => <span>Memory</span>,
    cell: ({ row }) => <MemoryUsageCell state={row.original.state} stats={row.original.containerStat} />,
  },
];
