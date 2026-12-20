import type { ContainerStatView } from '@/api/generated/api.types';
import type { StatsPanelOptions } from '@/components/custom/stats-panel';
import { cpuMetrics, StatsPercentChart } from '@/components/custom/stats-percent-chart';

const CpuUsage = ({
  stats,
  current,
  isLoading,
  panel,
}: {
  stats: Omit<ContainerStatView, 'containerId'>[];
  current?: Pick<ContainerStatView, 'cpuUsage'>;
  isLoading: boolean;
  panel: StatsPanelOptions;
}) => {
  return (
    <StatsPercentChart
      field="cpuUsage"
      stats={stats}
      panel={panel}
      isLoading={isLoading}
      description="Total CPU use across cores. Average and peak are based on the displayed samples."
      metrics={cpuMetrics(current?.cpuUsage, stats, panel)}
    />
  );
};

export default CpuUsage;
