import { RotateCcw, Timer } from 'lucide-react';
import { DeploymentStatus, type DeploymentView } from '@/api/generated/api.types';
import { isHealthObservationFresh } from '@/components/custom/health-status';
import {
  WorkloadSummary,
  imageMetric,
  useWorkloadPlatform,
  useWorkloadSnapshotTime,
} from '@/components/custom/workload-summary';
import { parseCitadelDate } from '@/lib/date-time';
import { useProfileDateTimeFormatter } from '@/lib/use-profile-date-time';
import { deploymentImagePath } from '../image-path';

function runningObservation(resource: DeploymentView, now: number) {
  const { probeHealth, platformId, dockerContainerId, containerId } = resource;
  if (
    !dockerContainerId ||
    resource.status === DeploymentStatus.Stopped ||
    resource.status === DeploymentStatus.Created
  )
    return;
  const member = probeHealth.members.find(
    (item) =>
      item.platformId === platformId &&
      item.dockerContainerId === dockerContainerId &&
      (!containerId || item.containerId === containerId),
  );
  if (
    !member?.available ||
    member.state.toLowerCase() !== 'running' ||
    !isHealthObservationFresh(member.observation?.observedAt, now)
  )
    return;
  return member.observation;
}

function uptime(ms: number) {
  const minutes = Math.floor(ms / 60_000);
  const hours = Math.floor(minutes / 60);
  if (hours >= 24) return `${Math.floor(hours / 24)}d ${hours % 24}h`;
  if (hours) return `${hours}h ${minutes % 60}m`;
  return minutes ? `${minutes}m` : '<1m';
}

function deploymentImage(resource: DeploymentView) {
  if (resource.imageName) return resource.imageName;
  const image = resource.spec?.image;
  if (image?.$type === 'Build') return image.appliedImageReference;
  // A saved tag can be ahead of the image on an existing container.
  if (!resource.dockerContainerId && image?.$type === 'External') return image.imageTag;
}

export function DeploymentSummary({ resource }: { resource: DeploymentView }) {
  const now = useWorkloadSnapshotTime(resource);
  const platform = useWorkloadPlatform(resource.platformId);
  const formatDateTime = useProfileDateTimeFormatter();
  const observation = now === null ? undefined : runningObservation(resource, now);
  const start = parseCitadelDate(observation?.startedAt);
  return (
    <WorkloadSummary
      resource={resource}
      label="Deployment details"
      deployed={!!resource.dockerContainerId}
      live={
        now !== null && resource.status !== DeploymentStatus.Stopped && resource.status !== DeploymentStatus.Created
      }
      metrics={[
        imageMetric(deploymentImage(resource), 'Container image', platform ? deploymentImagePath(resource) : undefined),
        {
          icon: Timer,
          label: 'Uptime',
          value:
            now !== null && start && start.getTime() <= now ? (
              <time dateTime={start.toISOString()} title={`Started ${formatDateTime(start, 'exact')}`}>
                {uptime(now - start.getTime())}
              </time>
            ) : null,
        },
        { icon: RotateCcw, label: 'Restarts', value: observation?.restartCount },
      ]}
    />
  );
}
