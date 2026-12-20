import { useMemo, type ReactNode } from 'react';
import { PlatformStatus, PlatformType, type PlatformView } from '@/api/generated/api.types';
import { StatsGrid } from '@/components/custom/stats-grid';
import { IoUsage } from '@/components/custom/stats-io-usage';
import type { StatsPanelOptions } from '@/components/custom/stats-panel';
import { cpuMetrics, formatPercent, StatsPercentChart } from '@/components/custom/stats-percent-chart';
import { EmptyValue } from '@/features/tags/components';
import { useStatsRange } from '@/hooks/useStatsRange';
import { byteTransform } from '@/lib/bytes.helper';
import { useRead } from '@/lib/hooks';
import { STREAMED_STATS_QUERY_OPTIONS } from '@/lib/live-stats';
import { filterStatsRange, statsBucketSeconds } from '@/lib/stats-range';
import {
  getCurrentDiskUsage,
  usePlatformLiveStats,
  useCombinedStats,
  type PlatformStatsDatum,
} from '../platform-series';
export { normalizePlatformStats } from '../platform-series';

export const PlatformStatsTab = ({ platform }: { platform: PlatformView }) => {
  const range = useStatsRange();
  const liveStats = usePlatformLiveStats(platform, statsBucketSeconds(range.bounds), range.hours * 3600);
  const readArgs = useMemo(() => ({ id: platform.id, query: range.query }), [platform.id, range.query]);
  const { data, isLoading, error } = useRead('getPlatformStats', readArgs, {
    ...STREAMED_STATS_QUERY_OPTIONS,
    enabled: Boolean(platform.id),
  });
  const combined = useCombinedStats(
    data?.data?.stats ?? [],
    range.live ? liveStats : [],
    statsBucketSeconds(range.bounds),
  );
  const stats = filterStatsRange(combined, range.bounds);
  const chartPlatform = range.live
    ? platform
    : { ...platform, status: PlatformStatus.Online, stats: stats.length ? [stats[stats.length - 1]] : [] };
  return (
    <div className="flex min-w-0 flex-col gap-3">
      {platform.type === PlatformType.DockerSwarm && (
        <p className="text-xs text-muted-foreground">
          Network and disk I/O include containers on the connected host and Swarm nodes reporting through node Agents.
          Missing or disconnected node Agents leave gaps. CPU, memory, and disk capacity describe the connected host.
        </p>
      )}
      <StatsGrid
        key={platform.id}
        range={range}
        stats={stats}
        resource={chartPlatform}
        isLoading={isLoading}
        error={error}
        online={platform.status === PlatformStatus.Online}
        latest={Number(platform.stats?.[0]?.created ?? 0)}
        charts={{
          cpu: ({ resource, ...props }) => <CpuUsageChart {...props} platform={resource} />,
          memory: ({ resource, ...props }) => <MemoryUsageChart {...props} platform={resource} />,
          network: (props) => <IoUsage {...props} kind="network" />,
          disk: (props) => <IoUsage {...props} kind="disk" />,
          capacity: ({ resource, ...props }) => <DiskUsageChart {...props} platform={resource} />,
        }}
      />
    </div>
  );
};

type PlatformChartProps = {
  platform: PlatformView;
  stats: PlatformStatsDatum[];
  isLoading: boolean;
  panel: StatsPanelOptions;
};

// Live summaries use the host reading, while the trend and its summaries use bucket averages.
const CpuUsageChart = ({ platform, ...props }: PlatformChartProps) => {
  const current = platform.status === PlatformStatus.Online ? platform.stats?.[0]?.cpuUsage : null;
  return (
    <StatsPercentChart
      {...props}
      field="cpuUsage"
      description="Container CPU use as a share of the connected host's capacity. Average and peak use the displayed samples."
      metrics={cpuMetrics(current, props.stats, props.panel)}
    />
  );
};

const MemoryUsageChart = ({ platform, ...props }: PlatformChartProps) => {
  const current = platform.status === PlatformStatus.Online ? platform.stats?.[0]?.memoryUsage : null;
  const usage = current != null && Number.isFinite(current) ? current : null;
  return (
    <StatsPercentChart
      {...props}
      field="memoryUsage"
      description="Container working-set memory as a share of the connected host's memory."
      metrics={[
        { label: props.panel.historical ? 'Latest' : 'Current', value: usage != null ? formatPercent(usage) : '-' },
        {
          label: 'Used',
          value: usage != null && platform.memTotal > 0 ? byteTransform((usage / 100) * platform.memTotal, 2) : '-',
          secondary: true,
        },
        { label: 'Total', value: byteTransform(platform.memTotal, 2), secondary: true },
      ]}
    />
  );
};

export const DiskUsageChart = ({ platform, stats, panel, isLoading }: PlatformChartProps) => {
  const current = getCurrentDiskUsage(platform);
  const hasHistoricalData = stats.some((stat) => stat.diskUsage !== null);
  const unavailable = (
    <DiskChartState compact={hasHistoricalData} title="Disk metrics unavailable">
      Expose the Docker host filesystem through CITADEL_HOST_ROOT (default /host). In Core or Agent containers, mount
      /:/host:ro. Native Core connected to Docker Desktop needs an Agent on that host.
    </DiskChartState>
  );
  const noHistory = (
    <DiskChartState compact={false} title="No historical disk readings yet.">
      Current disk metrics are available.
    </DiskChartState>
  );

  return (
    <StatsPercentChart
      field="diskUsage"
      description="Space used on the filesystem that stores Docker data on the connected host."
      panel={panel}
      stats={stats}
      isLoading={isLoading}
      notice={!current && hasHistoricalData ? unavailable : undefined}
      emptyState={!hasHistoricalData ? (current ? noHistory : unavailable) : undefined}
      metrics={[
        {
          label: panel.historical ? 'Latest' : 'Current',
          value: current ? formatPercent(current.usagePercent) : <EmptyValue />,
        },
        { label: 'Used', value: current ? byteTransform(current.usedBytes, 2) : <EmptyValue />, secondary: true },
        { label: 'Total', value: current ? byteTransform(current.totalBytes, 2) : <EmptyValue />, secondary: true },
        {
          label: 'Available',
          value: current ? byteTransform(current.availableBytes, 2) : <EmptyValue />,
          secondary: true,
        },
      ]}
    />
  );
};

const DiskChartState = ({ compact, title, children }: { compact: boolean; title: string; children: ReactNode }) => (
  <div
    className={
      compact
        ? 'border-t px-4 pt-3 text-xs text-muted-foreground'
        : 'flex flex-col items-center justify-center py-8 pl-4 text-center text-sm'
    }>
    <div className="font-medium text-foreground">{title}</div>
    <div className="mt-1 text-muted-foreground">{children}</div>
  </div>
);
