import { HostDeployment, HostSourcePanel } from './host-source';
import { StackSummary } from './stack-summary';
import { WorkloadStatus, WorkloadDiagnostics, bindingsTab } from '@/components/custom/workload-form-parts';
import { activitiesTab, configTab, resourceActions, resourceTags } from '@/components/custom/resource-form-parts';
import { WorkloadBindingNotice } from '@/components/custom/workload-binding-notice';
import { initialRuntimeTab } from '@/lib/monitoring-link';
import { WorkloadContainerHealthCard } from '@/features/workload-health/card';
import { DuplicateWorkloadButton } from '@/components/custom/resource-copies/duplicate-workload';
import { ResourceCopyKind } from '@/api/generated/api.types';
import { canShowCachedResource, requestErrorMessage } from '@/lib/request-error';
import { RequiredFormComponents, ResourceFormDataHookResult } from '@/pages/types';
import { StackForm } from './form';
import { isFullCommitSha } from './git-source-fields';
import { StackActions } from './actions';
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
import { AlertMessage } from '@/components/custom/alert-message';
import { WorkloadActivityAlert } from '@/features/activities/workload-activity-alert';
import { useStackInfoGroup } from './hooks/useStackInfoGroup';
import { DataTable } from '@/components/ui/data-table';
import { StockFeatures, CellContext, ColumnDef } from '@tanstack/react-table';
import { ReactNode, useMemo, useRef, useState } from 'react';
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
import { Button } from '@/components/ui/button';
import {
  ArrowRight,
  Calendar,
  Check,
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
import { MonacoDiff } from '@/lib/monaco';
import { GitRepositoryCompareAction } from '@/features/git-repos/browser/compare-dialog';
import { ActionWithDialog } from '@/components/custom/action-with-dialog';
import { hasActionableStackDrift } from '../actions';
import { getStackGitUpdateState, getStackImageUpdateStates, getStackGitWarning } from '../update-status';
import { EmptyValue } from '@/features/tags/components';
import { SwarmServiceListView, useServicesGroup } from '@/features/swarm-resources/services/hooks/useServicesGroup';
import { ServicesTable } from '@/features/swarm-resources/services/table';
import { ServiceInspect } from '@/features/swarm-resources/services/service-info/inspect';
import { ServiceTerminal } from '@/features/swarm-services/form/service-terminal';

export const StackFormComponents: RequiredFormComponents<StackView> = {
  AddForm: {
    Content: () => <StackForm mode="add" />,
  },
  EditForm: {
    Header: {
      Indicator: WorkloadStatus,
      Footer: StackSummary,
      PrimaryAction: StackActions.deployToggle,
      ActionButtons: resourceActions(StackActions, ['checkUpdates']),
      Tags: resourceTags('Stack'),
      SecondaryActions: ({ resource }: { resource: StackView }) =>
        resource.stackSource === StackSource.Host ? null : (
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <DuplicateWorkloadButton resource={resource} kind={ResourceCopyKind.Stack} />
            <StackActions.checkUpdates resource={resource} />
          </div>
        ),
    },
    SubHeader: ({ resource }: { resource: StackView }) => {
      return <StackSubHeader latestActivity={resource.latestActivityView ?? null} stack={resource} />;
    },
    TabActions: ({ resource }) =>
      resource.stackSource === StackSource.Host ? null : <WorkloadDiagnostics resource={resource} kind="Stack" />,
    Tabs: [
      configTab<StackView>(({ resource, ...props }) =>
        resource.stackSource === StackSource.Host ? (
          <HostSourcePanel stack={resource} />
        ) : (
          <StackForm {...props} bindingNotice={!!resource.bindingStatus} />
        ),
      ),
      {
        label: 'Services',
        Icon: Boxes,
        disabled: (resource: StackView): boolean =>
          resource.status === StackReleaseStatus.Created &&
          !(resource.stackUpdateState?.$type === 'Host' && resource.stackUpdateState.hasVerifiedMembers),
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
      bindingsTab(ResourceBindingScope.Stack),
      activitiesTab('Stack'),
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
      {(stack.stackSource !== StackSource.Host || stack.status !== StackReleaseStatus.Created) && (
        <WorkloadBindingNotice resource={stack} />
      )}
      {stack.stackSource !== StackSource.Host && (
        <>
          <StackUpdateNotice stack={stack} />
          <StackDriftPanel stack={stack} />
        </>
      )}
    </>
  );
};

const StackUpdateNotice = ({ stack }: { stack: StackView }) => {
  const gitState = getStackGitUpdateState(stack);
  const deployedCommit = gitState?.currentCommitSha;

  if (gitState?.remoteCommitSha && deployedCommit && gitState.remoteCommitSha !== deployedCommit) {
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
        </AlertMessage>
      );
    }
    return (
      <UpdateAvailableNotice
        title="Git update available:"
        actionLabel="Redeploy"
        targetLabel="stack"
        sourceLabel={`${stack.source?.gitRepositoryName ?? 'Git Repository'}${stack.source?.branch ? `/${stack.source.branch}` : ''}`}
        sourceTitle={stack.source?.gitRepositoryName ?? undefined}
        currentLabel={formatId(deployedCommit)}
        nextLabel={formatId(gitState.remoteCommitSha)}
        currentTitle={deployedCommit}
        nextTitle={gitState.remoteCommitSha}
        actions={compare}
      />
    );
  }

  const updates = getStackImageUpdateStates(stack).filter((state) => state.updateAvailable);

  if (!updates.length) return null;

  return (
    <AlertMessage type="info" title={updates.length === 1 ? 'Image update available' : 'Image updates available'}>
      <div className="flex min-w-0 flex-col gap-2">
        <span>Click Redeploy to apply {updates.length === 1 ? 'this update' : 'these updates'}.</span>
        <div className="flex min-w-0 flex-col gap-1.5">
          {updates.map((state) => (
            <div
              key={`${state.serviceName}-${state.imageName}`}
              className="flex min-w-0 flex-wrap items-center gap-1.5 text-xs">
              <span className="font-medium text-foreground">{state.serviceName}</span>
              <span className="max-w-72 truncate" title={state.imageName}>
                {state.imageName}
              </span>
              <span className="font-mono text-muted-foreground" title={state.currentDigest}>
                {formatId(state.currentDigest)}
              </span>
              <ArrowRight className="h-3 w-3 shrink-0 text-muted-foreground" />
              <span className="font-mono text-status-warning-foreground" title={state.remoteDigest ?? undefined}>
                {formatId(state.remoteDigest ?? undefined)}
              </span>
            </div>
          ))}
        </div>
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
      <AlertMessage title="Previous stack operation failed" date={latestActivity.createdAt} type="warning">
        The stack is currently healthy. The last operation failed; see Activities for details.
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
    return <ImportedComposeStackRuntime stack={stack} />;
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

const ImportedComposeStackRuntime = ({ stack }: { stack: StackView }) => {
  const stackInfo = useStackInfoGroup(stack.id, stack.platformId ?? undefined);
  const composeContainers = useMemo(
    () => stackInfo.containersInfo.filter((container) => !container.isSwarmTask),
    [stackInfo.containersInfo],
  );

  if (stackInfo.isLoading) {
    return (
      <StackContainersRuntime stack={stack} containersInfo={composeContainers} isLoading error={stackInfo.error} />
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
  const stackInfo = useStackInfoGroup(stack.id, stack.platformId ?? undefined, stack.stackSource === StackSource.Host);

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
          <div className="truncate">{(error as any)?.error?.detail ?? 'Platform unavailable'}</div>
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

const StackReleasesTab = ({ stack }: { stack: StackView }) => {
  const formatDateTime = useProfileDateTimeFormatter();
  const host = stack.stackSource === StackSource.Host;
  // The current release is excluded from rollback targets. A remote deployment
  // or reconnect can change that set while the tab remains open.
  const { data, isLoading, error } = useRead(
    'listStackReleases',
    { stackId: stack.id },
    {
      cacheRevision: host ? stack.currentStackReleaseId : undefined,
    },
  );
  const { open: openSheet } = useTaskSheet('Stack');
  const [previewRelease, setPreviewRelease] = useState<StackReleaseView | null>(null);
  const rollbackRef = useRef<((releaseId: string) => void) | null>(null);
  const releases = data?.data.releases ?? [];
  const approved = hasCapability(stack, 'canApply');
  const canRollback =
    approved &&
    stack.controlState !== ResourceControlState.Processing &&
    (!host || stack.status !== StackReleaseStatus.Applying);

  const columns = useMemo<ColumnDef<StockFeatures, StackReleaseView>[]>(
    () => [
      {
        accessorKey: 'version',
        header: () => <span>Version</span>,
        cell: ({ row }) => <span className="font-normal">v{row.original.version}</span>,
      },

      {
        accessorKey: 'source',
        header: () => <span>Source</span>,
        cell: ({ row }) =>
          row.original.spec.$type === StackSource.Host ? (
            <span>Host · Confirmed</span>
          ) : (
            <StackReleaseSourceCell release={row.original} />
          ),
      },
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
          if (release.spec.$type === StackSource.Host)
            return (
              <Button
                type="button"
                variant="outline"
                disabled={!canRollback}
                onClick={() => rollbackRef.current?.(release.id)}>
                {approved ? 'Review rollback' : 'Deployment approval required'}
              </Button>
            );
          const canRollbackRelease = canRollback && isRollbackCandidateRelease(release);

          return (
            <div className="flex items-center justify-end gap-2">
              <Button
                type="button"
                size="icon"
                variant="outline"
                title="Preview Config"
                onClick={() => setPreviewRelease(release)}>
                <Eye className="size-3.5 " />
              </Button>
              <ActionWithDialog
                name={stack.name}
                title="Rollback"
                description={
                  git && commit
                    ? `This will deploy commit ${formatId(commit)} and keep the Stack pinned to it. Clear Pin Commit SHA in Config to resume branch updates.`
                    : undefined
                }
                icon={<RotateCcw className="size-3 " />}
                iconPosition="left"
                variant="outline"
                disabled={!canRollbackRelease || (git && !commit)}
                disabledReason={
                  git && !commit ? 'This release has no verified Git commit for this repository.' : undefined
                }
                targetClassName="h-8 max-w-none flex-none px-3 font-normal "
                onClick={() =>
                  openSheet({
                    kind: 'stackRollback',
                    payload: {
                      stackId: stack.id,
                      releaseId: release.id,
                      name: stack.name,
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
    [approved, canRollback, openSheet, stack.id, stack.name, formatDateTime],
  );

  return (
    <div className="flex w-full flex-col gap-3">
      {error ? (
        <AlertMessage type="warning" title="Could not load Stack releases">
          {requestErrorMessage(error)}
        </AlertMessage>
      ) : releases.length === 0 && !isLoading ? (
        <div className="rounded-sm border border-dashed px-4 py-6 text-sm text-center text-muted-foreground">
          No rollback targets yet. Deploy a new successful version to make the previous release available here.
        </div>
      ) : (
        <div>
          <DataTable columns={columns} data={releases} isLoading={isLoading} />
        </div>
      )}

      {host && canShowCachedResource(error) && (
        <HostDeployment stackId={stack.id} rollbackRef={rollbackRef} disabled={!canRollback || !!error} />
      )}
      <Sheet open={!error && !!previewRelease} onOpenChange={(open) => !open && setPreviewRelease(null)}>
        <SheetContent
          onOpenAutoFocus={(event) => event.preventDefault()}
          side="top"
          className="mx-auto w-300 max-w-[100vw] rounded-b-md">
          <SheetHeader>
            <SheetTitle>Release v{previewRelease?.version} configuration</SheetTitle>
            <SheetDescription>
              {previewRelease?.spec.$type === StackSource.Git
                ? rollbackCommit(previewRelease)
                  ? 'Rollback applies these settings and pins the recorded Git commit.'
                  : 'Rollback is unavailable because the Git commit could not be verified.'
                : 'Snapshot captured from a previously healthy stack release. Rollback applies this configuration.'}
            </SheetDescription>
          </SheetHeader>
          {previewRelease && (
            <div className="flex flex-col gap-4 p-4 pt-0 pb-2">
              <StackReleaseSourceDetails release={previewRelease} />
              <MonacoDiff
                original={createStackPreviewConfig(stack)}
                modified={createStackReleasePreviewConfig(stack, previewRelease)}
                format="yaml"
                title="Configuration snapshot"
              />
            </div>
          )}
        </SheetContent>
      </Sheet>
    </div>
  );
};

const createStackPreviewConfig = (stack: StackView) => ({
  name: stack.name,
  description: stack.description,
  stackSource: stack.stackSource,
  platformId: stack.platformId,
  spec: stack.spec,
  resourceBindings: stack.resourceBindings,
});

const createStackReleasePreviewConfig = (stack: StackView, release: StackReleaseView) => ({
  name: stack.name,
  description: stack.description,
  stackSource: stack.stackSource,
  platformId: release.platformId,
  spec: release.spec,
  resourceBindings: release.resourceBindings,
});

const StackReleaseActorCell = ({ release }: { release: StackReleaseView }) => (
  <span className="flex min-w-0 items-center gap-2 text-sm " title={release.createdByActorId}>
    <span className="shrink-0 text-foreground/80 ">{getReleaseActorIcon(release.actorType)}</span>
    <span className="truncate text-sm">{release.actorName}</span>
  </span>
);

const StackReleaseSourceCell = ({ release }: { release: StackReleaseView }) => {
  const source = release.source;

  if (!source) {
    return <span className="text-sm text-muted-foreground">Stored spec</span>;
  }

  if (source.sourceType === StackSource.Git) {
    return (
      <div className="flex min-w-0 flex-col py-1 gap-1.5">
        <span className="truncate text-sm font-normal flex flex-row gap-1.5 items-center">
          <GitBranch className="w-3.5 h-3.5 text-muted-foreground" />
          {source.gitRepositoryName ?? 'Git repository'}
          {source.branch ? `/${source.branch}` : ''}
        </span>
        <div className="flex min-w-0 flex-wrap gap-1.5">
          {source.resolvedCommitSha ? (
            <SourceBadge value={formatId(source.resolvedCommitSha)} title={source.resolvedCommitSha} />
          ) : null}
          {source.workingDirectory ? (
            <SourceBadge value={source.workingDirectory} title={`Working directory: ${source.workingDirectory}`} />
          ) : null}
          {source.composePaths?.length ? (
            <SourceBadge value={`${source.composePaths.length} compose`} title={source.composePaths.join('\n')} />
          ) : null}
          {source.envFilePaths?.length ? (
            <SourceBadge value={`${source.envFilePaths.length} env`} title={source.envFilePaths.join('\n')} />
          ) : null}
          {source.watchPaths?.length ? (
            <SourceBadge value={`${source.watchPaths.length} watch`} title={source.watchPaths.join('\n')} />
          ) : null}
        </div>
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
        <ReleaseMetaItem icon={<FileText className="size-3.5" />} value={source?.sourceType ?? 'Stored spec'} />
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
        <ReleaseMetaItem icon={<GitBranch className="size-3.5" />} value={source.gitRepositoryName ?? <EmptyValue />} />
        <ReleaseMetaItem icon={<Route className="size-3.5" />} value={source.branch ?? <EmptyValue />} />
        <ReleaseMetaItem
          icon={<GitCommitHorizontal className="size-3.5" />}
          value={source.resolvedCommitSha ? formatId(source.resolvedCommitSha) : <EmptyValue />}
          title={source.resolvedCommitSha}
        />
      </div>
      <div className="grid content-start gap-3">
        <SourcePathRow
          icon={<Folder className="size-3.5" />}
          paths={source.workingDirectory ? [source.workingDirectory] : []}
        />
        <SourcePathRow icon={<FileText className="size-3.5" />} paths={source.composePaths ?? []} />
        <SourcePathRow icon={<FileText className="size-3.5" />} paths={source.envFilePaths ?? []} />
        <SourcePathRow icon={<FileText className="size-3.5" />} paths={source.watchPaths ?? []} />
      </div>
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

const SourcePathRow = ({ icon, paths }: { icon: ReactNode; paths: string[] }) => (
  <div className="flex min-w-0 items-center gap-2">
    <span className="shrink-0 text-foreground/80">{icon}</span>
    {paths.length ? (
      <div className="flex min-w-0 flex-wrap gap-1.5">
        {paths.map((path) => (
          <SourceBadge key={path} value={path} title={path} />
        ))}
      </div>
    ) : (
      <EmptyValue />
    )}
  </div>
);

const getReleaseActorIcon = (actorType: ActorType) =>
  actorType === ActorType.System ? <Settings className="size-3.5" /> : <User className="size-3.5" />;

const SourceBadge = ({ value, title }: { value: string; title?: string }) => (
  <span className="max-w-full truncate rounded-xs bg-muted/25 px-2 py-0.5 text-xs" title={title ?? value}>
    {value}
  </span>
);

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
          {report.hasStructuralDrift && <span className="text-xs">Reapply required</span>}
          {!report.hasStructuralDrift &&
            actionable &&
            !hasLicenseCapability(LicenseCapability.OperationalGuardrails) && (
              <span className="text-xs">Activate Operational Guardrails to reconcile</span>
            )}
          {!report.hasStructuralDrift &&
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
      logs={
        canViewLogs &&
        (stack.stackSource !== StackSource.Host || hasContainers) && (
          <StackLogs
            key={stack.id}
            stackId={stack.id}
            containers={containerNames}
            memberIds={stack.stackSource === StackSource.Host ? containers.map((container) => container.id) : undefined}
          />
        )
      }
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
