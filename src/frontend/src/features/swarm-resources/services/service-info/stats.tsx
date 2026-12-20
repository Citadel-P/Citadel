import { SwarmStats } from '../../swarm-stats';
import { statsBucketSeconds } from '@/lib/stats-range';
import { AlertMessage } from '@/components/custom/alert-message';
import { SwarmServiceInfoView } from '../hooks/useServicesGroup';
import { useServiceStatsStream, useServiceStatsWindow } from '../hooks/useServiceStats';

type ServiceStatsResource = Pick<SwarmServiceInfoView, 'id' | 'platformId' | 'runningTaskCount'>;

export const ServiceStats = ({
  service,
  containerProjectionIds,
}: {
  service: ServiceStatsResource;
  containerProjectionIds?: string[];
}) => {
  const stats = useServiceStatsWindow(service.platformId, service.id);
  const live = useServiceStatsStream(
    service.platformId,
    containerProjectionIds ?? stats.observedContainerProjectionIds,
    statsBucketSeconds(stats.range.bounds),
    stats.range.hours * 3600,
  );
  const missingNodes = stats.missingDockerNodeIds.join(', ');
  const observedTasks = Math.max(stats.observedTasks, live.observedContainers);
  const complete = stats.complete || (stats.expectedTasks > 0 && live.observedContainers >= stats.expectedTasks);

  return (
    <SwarmStats
      key={service.id}
      kind="Service"
      state={Number(service.runningTaskCount) > 0 ? 'Running' : 'Offline'}
      query={stats}
      liveStats={live.stats}>
      {stats.range.live && !stats.isLoading && !complete && (
        <AlertMessage title="Partial Service statistics" type="warning">
          {`Showing ${observedTasks} of ${stats.expectedTasks} current Tasks${
            missingNodes ? `. Missing node data: ${missingNodes}.` : '.'
          }`}
        </AlertMessage>
      )}
    </SwarmStats>
  );
};
