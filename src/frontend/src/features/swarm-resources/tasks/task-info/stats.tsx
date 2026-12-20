import { SwarmStats } from '../../swarm-stats';
import { statsBucketSeconds } from '@/lib/stats-range';
import { SwarmTaskInfoView } from '../hooks/useTasksGroup';
import { useTaskStatsStream, useTaskStatsWindow } from '../hooks/useTaskStats';

export const TaskStats = ({ task }: { task: SwarmTaskInfoView }) => {
  const stats = useTaskStatsWindow(task.platformId, task.id);
  const containerProjectionId = stats.containerProjectionId;
  const liveStats = useTaskStatsStream(
    task.platformId,
    containerProjectionId,
    statsBucketSeconds(stats.range.bounds),
    stats.range.hours * 3600,
  );
  return <SwarmStats key={task.id} kind="Task" state={task.state} query={stats} liveStats={liveStats} />;
};
