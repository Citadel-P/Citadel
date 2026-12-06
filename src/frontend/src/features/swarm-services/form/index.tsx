import { initialRuntimeTab } from '@/lib/monitoring-link';
import { WorkloadNetworkAction } from '@/features/docker-resources/networks/workload-network-action';
import { WorkloadHealthCard } from '@/features/workload-health/card';
import { DuplicateWorkload } from '@/components/custom/resource-copies/duplicate-workload';
import { ResourceCopyKind } from '@/api/generated/api.types';
import { ResourceBackupIndicator } from '@/features/backup-policies/resource-backup-indicator';
import { WorkloadProtectionsIndicator } from '@/features/platforms/forms/platform-security';
import { StateBadge } from '@/components/custom/state-badge';
import { useMemo, useState } from 'react';
import {
  Boxes,
  Container,
  Maximize2,
  RefreshCw,
  Workflow,
  type LucideIcon,
  Activity,
  SlidersHorizontal,
  Waypoints,
  Braces,
  ChartNoAxesCombined,
  ScrollText,
  Terminal,
} from 'lucide-react';
import {
  ManagedSwarmServiceView,
  ResourceBindingScope,
  ResourceControlState,
  SwarmServiceHealth,
  SwarmServiceOperationState,
  SchedulingMode,
} from '@/api/generated/api.types';
import { RequiredFormComponents } from '@/pages/types';
import { GenericActionBarButtons } from '@/components/custom/action-bar';
import { StateIndicator } from '@/components/custom/state-indicator';
import { ResourceHeaderTagsEditor } from '@/features/tags/components';
import { hasCapability } from '@/lib/resource-capabilities';
import { ResourceBindingsTab } from '@/components/custom/resource-bindings-tab';
import { ActivitiesTab } from '@/features/activities';
import { TabActionsScope, TabActionsSlot } from '@/components/custom/tab-actions';
import { resourceTabBarClassName } from '@/components/custom/resource-tabs';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { InspectionPanel } from '@/components/custom/inspection-panel';
import { useRead } from '@/lib/hooks';
import { TasksTable } from '@/features/swarm-resources/tasks/table';
import { ServiceProcesses } from '@/features/swarm-resources/services/service-info/processes';
import { useServiceTasksGroup } from '@/features/swarm-resources/tasks/hooks/useTasksGroup';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { FieldInput } from '@/components/custom/form-builder';
import { useTaskSheet } from '@/lib/atoms';
import { SwarmServiceForm } from './form';
import { SwarmServiceInfoActions } from '../actions';
import { useSwarmServiceGroup } from '../hooks/useSwarmServiceGroup';
import { ServiceTerminal } from './service-terminal';
import { AlertMessage } from '@/components/custom/alert-message';
import { useContainersGroup } from '@/features/docker-resources/containers/hooks/useContainersGroup';
import { cn, getSwarmTaskIdFromContainerName, getTaskName } from '@/lib/utils';
import { ServiceStats } from '@/features/swarm-resources/services/service-info/stats';
import { LogViewer } from '@/components/custom/log-viewer';
import { parseServiceLogs } from '@/features/swarm-resources/service-logs';

export const SwarmServiceFormComponents: RequiredFormComponents<ManagedSwarmServiceView> = {
  AddForm: { Header: { title: 'Swarm Service' }, Content: () => <SwarmServiceForm mode="add" /> },
  EditForm: {
    Header: {
      Indicator: ({ resource }) => (
        <StateBadge
          indicator={<StateIndicator value={resource.health} className="mr-0" />}
          value={resource.health}
          isProcessing={resource.controlState === ResourceControlState.Processing}
        />
      ),
      Tags: ({ resource }) => (
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <ResourceHeaderTagsEditor
            resourceType="SwarmService"
            resourceId={resource.id}
            tags={resource.tags}
            disabled={!hasCapability(resource, 'canWrite')}
          />
          <DuplicateSwarmServiceConfigButton resource={resource} />
        </div>
      ),
      ActionButtons: ({ resource }) => <ServiceActions resource={resource} />,
    },
    SubHeader: ({ resource }) => (
      <>
        <SwarmServiceFailureAlert resource={resource} />
        <SwarmServicePendingChangesAlert resource={resource} />
      </>
    ),
    TabActions: ({ resource }: { resource: ManagedSwarmServiceView }) => (
      <div className="flex items-center gap-3">
        <WorkloadNetworkAction resource={resource} kind="SwarmService" />
        <WorkloadHealthCard resource={resource} kind="SwarmService" triggerVariant="icon" />
        <ResourceBackupIndicator
          source={{ $type: 'SwarmService', swarmServiceId: resource.id }}
          coverage={resource.backupCoverage}
        />
        <WorkloadProtectionsIndicator platformId={resource.platformId} kind="SwarmService" resourceId={resource.id} />
      </div>
    ),
    Tabs: [
      {
        label: 'Config',
        Icon: SlidersHorizontal,
        Content: ({ resource }) => (
          <SwarmServiceForm mode="edit" resource={resource} disabled={!hasCapability(resource, 'canWrite')} />
        ),
      },
      {
        label: 'Runtime',
        Icon: Container,
        disabled: (resource) => !resource.dockerServiceId,
        Content: ({ resource }) => <ServiceRuntime resource={resource} />,
      },
      {
        label: 'Bindings',
        Icon: Waypoints,
        disabled: (resource) => !hasCapability(resource, 'canViewResourceBindings'),
        Content: ({ resource }) => (
          <ResourceBindingsTab
            scope={ResourceBindingScope.SwarmService}
            resourceId={resource.id}
            disabled={!hasCapability(resource, 'canWrite')}
          />
        ),
      },
      {
        label: 'Activities',
        Icon: Activity,
        Content: ({ resource }) => <ActivitiesTab resourceId={resource.id} resourceType="SwarmService" />,
      },
    ],
    useData: (id) => {
      const { service, isLoading, error, refetch, isFetching } = useSwarmServiceGroup(id);
      return { error, refetch, isFetching, item: service, isLoading };
    },
  },
};

const SwarmServiceFailureAlert = ({ resource }: { resource: ManagedSwarmServiceView }) => {
  const operationState = resource.currentOperation?.state;
  const operationFailed =
    operationState === SwarmServiceOperationState.Canceled ||
    operationState === SwarmServiceOperationState.Rejected ||
    operationState === SwarmServiceOperationState.NotAccepted ||
    operationState === SwarmServiceOperationState.OutcomeUnknown ||
    operationState === SwarmServiceOperationState.OwnershipConflict;
  if (resource.health !== SwarmServiceHealth.Failed && !operationFailed) return null;

  const healthy = resource.health === SwarmServiceHealth.Healthy;
  const message =
    resource.currentOperation?.resultMessage?.trim() ||
    resource.updateMessage?.trim() ||
    (healthy
      ? 'Review the last operation in Activities for details.'
      : 'Docker could not complete the Service rollout. Check the Runtime tasks for details.');

  const title = !healthy
    ? 'Service operation failed'
    : operationState === SwarmServiceOperationState.OutcomeUnknown
      ? 'Service operation outcome unknown'
      : operationState === SwarmServiceOperationState.OwnershipConflict
        ? 'Service ownership conflict'
        : operationState === SwarmServiceOperationState.Canceled
          ? 'Previous service operation canceled'
          : 'Previous service operation failed';

  return (
    <AlertMessage type={healthy ? 'warning' : 'error'} title={title}>
      {healthy && <span>The service is currently healthy. </span>}
      <span>{message}</span>
    </AlertMessage>
  );
};

const SwarmServicePendingChangesAlert = ({ resource }: { resource: ManagedSwarmServiceView }) => {
  if (!resource.hasPendingDesiredChanges || resource.controlState === ResourceControlState.Processing) return null;

  const desiredReplicas = Number(resource.spec.replicas ?? 0);
  const isStoppedBelowDesired =
    resource.desiredTaskCount != null && Number(resource.desiredTaskCount) === 0 && desiredReplicas > 0;

  return (
    <AlertMessage type="warning" title="Changes not applied">
      {!resource.dockerServiceId
        ? 'This Service has not been deployed. Select Apply to create it in Docker Swarm.'
        : isStoppedBelowDesired
          ? `Docker is currently scaled to 0, while Citadel is configured for ${desiredReplicas}. Select Apply to deploy the reviewed configuration.`
          : 'The saved configuration differs from the running Docker Service. Select Apply to deploy these changes.'}
    </AlertMessage>
  );
};

const DuplicateSwarmServiceConfigButton = ({ resource }: { resource: ManagedSwarmServiceView }) => {
  return (
    <DuplicateWorkload
      kind={ResourceCopyKind.SwarmService}
      sourceId={resource.id}
      sourceName={resource.name}
      copyEligibility={resource.copyEligibility}
      configurationHref={`/platforms/${resource.platformId}/services/add?duplicateFrom=${resource.id}`}
      disabled={!hasCapability(resource, 'canRead') || !hasCapability(resource, 'canWrite')}
    />
  );
};

const ServiceActions = ({ resource }: { resource: ManagedSwarmServiceView }) => {
  const actions = [
    SwarmServiceInfoActions.apply,
    SwarmServiceInfoActions.forceUpdate,
    SwarmServiceInfoActions.delete,
  ].filter(Boolean);
  return (
    <div className="flex flex-wrap items-center justify-end gap-2">
      <ScaleServiceButton resource={resource} />
      <GenericActionBarButtons
        resource={resource}
        actions={actions as any}
        standaloneActions={[SwarmServiceInfoActions.checkUpdates].filter(Boolean) as any}
      />
    </div>
  );
};

const ScaleServiceButton = ({ resource }: { resource: ManagedSwarmServiceView }) => {
  const [open, setOpen] = useState(false);
  const [replicas, setReplicas] = useState(Number(resource.spec.replicas ?? resource.desiredTaskCount ?? 1));
  const taskSheet = useTaskSheet('SwarmService');
  const disabled =
    resource.spec.schedulingMode !== SchedulingMode.Replicated ||
    !resource.dockerServiceId ||
    resource.controlState === ResourceControlState.Processing ||
    !hasCapability(resource, 'canApply');
  const submit = () => {
    setOpen(false);
    taskSheet.open({
      kind: 'swarmService',
      payload: { id: resource.id, name: resource.name, action: 'scale', replicas },
    });
  };
  return (
    <>
      <Button type="button" variant="outline" size="sm" disabled={disabled} onClick={() => setOpen(true)}>
        <Maximize2 className="size-3.5" /> Scale
      </Button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Scale {resource.name}</DialogTitle>
            <DialogDescription>Set the desired replica count for this replicated Service.</DialogDescription>
          </DialogHeader>
          <FieldInput type="number" value={replicas} onChange={(value) => setReplicas(Math.max(0, Number(value)))} />
          <DialogFooter>
            <Button type="button" variant="outline" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button type="button" onClick={submit}>
              Scale
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
};

const ServiceRuntime = ({ resource }: { resource: ManagedSwarmServiceView }) => {
  const canLogs = hasCapability(resource, 'canViewLogs');
  const canInspect = hasCapability(resource, 'canInspect');
  const canViewStats = hasCapability(resource, 'canRead') && Boolean(resource.dockerServiceId);
  const views = [
    { value: 'logs', label: 'Logs', icon: ScrollText, disabled: !canLogs },
    { value: 'inspect', label: 'Inspect', icon: Braces, disabled: !canInspect },
    { value: 'terminal', label: 'Terminal', icon: Terminal, disabled: false },
    { value: 'stats', label: 'Stats', icon: ChartNoAxesCombined, disabled: !canViewStats },
  ];
  const defaultView = canLogs ? 'logs' : canInspect ? 'inspect' : canViewStats ? 'stats' : 'terminal';
  const [selectedView, setSelectedView] = useState(() => initialRuntimeTab(defaultView, canLogs));
  const activeView = views.find((view) => view.value === selectedView && !view.disabled)?.value ?? defaultView;
  const [logsClearedAt, setLogsClearedAt] = useState<number>();
  const taskGroup = useServiceTasksGroup(resource.platformId, resource.dockerServiceId);
  const containerGroup = useContainersGroup(resource.platformId);
  const logsQuery = useRead(
    'getManagedSwarmServiceLogs',
    { id: resource.id, query: { tail: 200 } },
    {
      enabled: activeView === 'logs',
    },
  );
  const inspectQuery = useRead(
    'inspectManagedSwarmService',
    { id: resource.id },
    {
      enabled: activeView === 'inspect',
    },
  );
  const tasks = taskGroup.items;
  const taskIds = useMemo(() => new Set(tasks.map((task) => task.id)), [tasks]);
  const taskContainers = useMemo(
    () =>
      containerGroup.containersInfo?.containers.filter((container) => {
        if (!container.isSwarmTask) return false;
        const taskId = getSwarmTaskIdFromContainerName(container.name);
        return taskId !== undefined && taskIds.has(taskId);
      }) ?? [],
    [containerGroup.containersInfo?.containers, taskIds],
  );
  const runningTaskCount = taskGroup.isLoading
    ? (resource.runningTaskCount ?? 0)
    : tasks.reduce((count, task) => count + (task.state.toLowerCase() === 'running' ? 1 : 0), 0);
  const desiredTaskCount =
    taskGroup.runtime?.desiredTaskCount ?? resource.desiredTaskCount ?? resource.spec.replicas ?? 0;
  const updateState = taskGroup.runtime?.updateState ?? resource.updateState ?? 'Idle';
  const serviceLogs = useMemo(
    () => parseServiceLogs(logsQuery.data?.data.lines ?? [], tasks),
    [logsQuery.data?.data.lines, tasks],
  );
  const visibleLogs = logsClearedAt === logsQuery.dataUpdatedAt ? [] : serviceLogs;
  return (
    <div className="flex w-full flex-col gap-5">
      <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
        <Summary icon={Workflow} label="Mode" value={resource.spec.schedulingMode} />
        <Summary icon={Boxes} label="Replicas" value={`${runningTaskCount}/${desiredTaskCount}`} />
        <Summary icon={RefreshCw} label="Update" value={updateState} />
        <Summary icon={Container} label="Docker name" value={resource.dockerName} />
      </div>
      <TasksTable
        items={tasks}
        isLoading={taskGroup.isLoading}
        showService={false}
        platformId={resource.platformId}
        taskContainers={taskContainers}
      />
      <TabActionsScope>
        <div className="flex w-full min-w-0 flex-col gap-3">
          <div className={cn(resourceTabBarClassName, 'gap-2 px-3 py-2')}>
            <Select value={activeView} onValueChange={setSelectedView}>
              <SelectTrigger aria-label="Service view" className="h-8 w-32 text-xs shadow-none">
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
          <div className="min-w-0">
            {activeView === 'logs' && (
              <LogViewer
                logs={visibleLogs}
                autoScroll
                timeStamps
                allowWrap
                showTimestamps={false}
                wrapLines={false}
                onClear={() => setLogsClearedAt(logsQuery.dataUpdatedAt)}
                containerFilters={tasks.map(getTaskName)}
                enableContainerFilter
              />
            )}
            {activeView === 'terminal' && (
              <ServiceTerminal platformId={resource.platformId} tasks={tasks} tasksLoading={taskGroup.isLoading} />
            )}
            {activeView === 'inspect' && (
              <InspectionPanel data={inspectQuery.data?.data ?? {}} minHeight={320}>
                {resource.dockerServiceId && (
                  <ServiceProcesses platformId={resource.platformId} serviceId={resource.dockerServiceId} />
                )}
              </InspectionPanel>
            )}
            {activeView === 'stats' && resource.dockerServiceId && (
              <ServiceStats
                service={{
                  id: resource.dockerServiceId,
                  platformId: resource.platformId,
                  runningTaskCount,
                }}
                containerProjectionIds={
                  taskContainers.length > 0 ? taskContainers.map((container) => container.id) : undefined
                }
              />
            )}
          </div>
        </div>
      </TabActionsScope>
    </div>
  );
};

const Summary = ({ icon: Icon, label, value }: { icon: LucideIcon; label: string; value: React.ReactNode }) => (
  <div className="flex min-w-0 items-center gap-3 rounded-sm border bg-sidebar px-3 py-2.5">
    <Icon className="size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
    <div className="min-w-0">
      <div className="text-xs text-muted-foreground">{label}</div>
      <div className="truncate text-sm font-medium" title={typeof value === 'string' ? value : undefined}>
        {value}
      </div>
    </div>
  </div>
);
