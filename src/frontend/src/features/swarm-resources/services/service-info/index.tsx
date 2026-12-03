import { Braces, ChartNoAxesCombined, ScrollText } from 'lucide-react';
import { EmptyValue } from '@/features/tags/components';
import { CitadelIcons } from '@/lib/icons';
import { AlertMessage } from '@/components/custom/alert-message';
import { StateIndicator } from '@/components/custom/state-indicator';
import { RequiredSwarmInfoComponents } from '@/pages/types';
import { GenericActionBarButtons } from '@/components/custom/action-bar';
import {
  Detail,
  displayList,
  imageReference,
  getServiceAvailability,
  isServiceUpdatePaused,
  StaleBadge,
  StaleWarning,
  SwarmLogs,
} from '../../shared';
import { TasksTable } from '../../tasks/table';
import { SwarmServiceInfoView, useServiceInfoGroup } from '../hooks/useServicesGroup';
import { ServiceInspect } from './inspect';
import { ServiceInfoActions } from '../actions';
import { UnmanagedResourceIcon } from '@/components/custom/common';
import { ServiceStats } from './stats';

const { view: _view, adopt, importStack, ...groupedServiceInfoActions } = ServiceInfoActions;

export const ServiceInfoComponents: RequiredSwarmInfoComponents<SwarmServiceInfoView> = {
  Header: {
    Icon: CitadelIcons.Service,
    Indicator: ({ resource }) => {
      const availability = getServiceAvailability(resource);
      return <StateIndicator variant="badge" value={availability.status} tooltip={availability.tooltip} />;
    },
    NameSuffix: ({ resource }) => (
      <>
        <StaleBadge resource={resource} />
        {resource.ownership === 'Unmanaged' && <UnmanagedResourceIcon title={'Unmanaged Service'} />}
      </>
    ),
    ActionButtons: ({ resource }) => (
      <GenericActionBarButtons
        resource={resource}
        actions={Object.values(groupedServiceInfoActions)}
        standaloneActions={[adopt, importStack]}
      />
    ),
  },
  SubHeader: ({ resource }) => (
    <div className="flex flex-col gap-(--section-gap)">
      <StaleWarning resource={resource} />
      {isServiceUpdatePaused(resource.updateState) && (
        <AlertMessage title="Service update paused" type="warning">
          {resource.updateMessage ?? 'Docker paused the most recent Service update.'}
        </AlertMessage>
      )}
      {resource.ownershipDiagnostic && (
        <AlertMessage title="Service ownership" type="info">
          {resource.ownershipDiagnostic}
        </AlertMessage>
      )}
      <div className="grid grid-cols-2 gap-x-6 gap-y-4 rounded-lg border bg-sidebar p-(--surface-padding) sm:grid-cols-4">
        <Detail label="Mode" value={resource.mode} />
        <Detail label="Replicas" value={`${resource.runningTaskCount}/${resource.desiredTaskCount}`} />
        <Detail label="Image" value={imageReference(resource.image) || <EmptyValue />} title={resource.image} />
        <Detail label="Ports" value={displayList(resource.ports)} title={displayList(resource.ports)} />
      </div>
      <div className="flex flex-col gap-2">
        <h2 className="text-sm font-semibold text-foreground">Tasks</h2>
        <TasksTable items={resource.tasks} isLoading={false} showService={false} />
      </div>
    </div>
  ),
  Tabs: [
    {
      label: 'Logs',
      Icon: ScrollText,
      disabled: (resource) => resource.capabilities?.canViewLogs !== true,
      Content: ({ resource }) => (
        <SwarmLogs
          platformId={resource.platformId}
          resourceId={resource.id}
          resource="service"
          tasks={resource.tasks}
          capabilities={resource.capabilities}
        />
      ),
    },
    {
      label: 'Stats',
      Icon: ChartNoAxesCombined,
      Content: ({ resource }) => <ServiceStats service={resource} />,
    },
    {
      label: 'Inspect',
      Icon: Braces,
      disabled: (resource) => resource.capabilities?.canInspect !== true,
      Content: ({ resource }) => <ServiceInspect service={resource} />,
    },
  ],
  useData: useServiceInfoGroup,
};
