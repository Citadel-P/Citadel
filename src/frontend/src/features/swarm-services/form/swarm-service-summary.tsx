import { CalendarClock, Boxes } from 'lucide-react';
import {
  SchedulingMode,
  SwarmServiceSynchronizationState,
  type ManagedSwarmServiceView,
} from '@/api/generated/api.types';
import { WorkloadSummary, imageMetric, useWorkloadSnapshotTime } from '@/components/custom/workload-summary';

function taskCount(service: ManagedSwarmServiceView) {
  const { runningTaskCount, desiredTaskCount } = service;
  if (runningTaskCount == null || desiredTaskCount == null) return null;
  return `${runningTaskCount}/${desiredTaskCount} running`;
}

export function SwarmServiceSummary({ resource }: { resource: ManagedSwarmServiceView }) {
  const now = useWorkloadSnapshotTime(resource);
  const deployed =
    !!resource.dockerServiceId && resource.synchronizationState !== SwarmServiceSynchronizationState.NeverApplied;
  const live =
    now !== null &&
    resource.synchronizationState !== SwarmServiceSynchronizationState.RuntimeMissing &&
    resource.synchronizationState !== SwarmServiceSynchronizationState.OwnershipConflict &&
    resource.synchronizationState !== SwarmServiceSynchronizationState.OutcomeUnknown;
  const { image, schedulingMode } = resource.spec;
  const reference = image.$type === 'External' ? image.imageTag : image.resolvedImageReference;
  const global = schedulingMode === SchedulingMode.Global;
  return (
    <WorkloadSummary
      resource={resource}
      label="Swarm Service details"
      deployed={deployed}
      live={live}
      metrics={[
        imageMetric(
          reference,
          resource.hasPendingDesiredChanges || resource.hasRuntimeDrift ? 'Configured image' : 'Container image',
        ),
        { icon: CalendarClock, label: 'Scheduling mode', value: schedulingMode },
        { icon: Boxes, label: global ? 'Tasks' : 'Replicas', value: live && deployed ? taskCount(resource) : null },
      ]}
    />
  );
}
