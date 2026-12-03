import { EmptyValue } from '@/features/tags/components';
import { statsChartData, statsValueAxis } from '@/lib/stats-chart';
import { StatsChartRange, useStatsChartBounds } from '@/components/custom/stats-chart-range';
import { useStatsRange } from '@/hooks/useStatsRange';
import { filterStatsRange, statsAxis, statsBucketSeconds } from '@/lib/stats-range';
import { PlatformStatus, PlatformType, PlatformView } from '@/api/generated/api.types';
import { IoUsage } from '@/components/custom/stats-io-usage';
import {
  getCurrentDiskUsage,
  usePlatformLiveStats,
  useCombinedStats,
  type PlatformStatsDatum,
} from '../platform-series';
export { normalizePlatformStats } from '../platform-series';
import { statsPanelClassName, StatsPanelHeader, StatsSummaryItem } from '@/components/custom/common';
import {
  CHART_ACTIVE_DOT,
  CHART_HOVER_CURSOR,
  ChartConfig,
  ChartContainer,
  ChartLegend,
  ChartLegendContent,
  ChartTooltip,
  ChartTooltipContent,
} from '@/components/ui/chart';
import { Card, CardContent } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { byteTransform } from '@/lib/bytes.helper';
import { useRead } from '@/lib/hooks';
import { STREAMED_STATS_QUERY_OPTIONS } from '@/lib/live-stats';

import { toFixedNumber } from '@/lib/utils';
import dayjs from 'dayjs';
import { ReactNode, useMemo } from 'react';
import { Area, AreaChart, CartesianGrid, XAxis, YAxis } from 'recharts';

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
    <div className="flex flex-col gap-4">
      {platform.type === PlatformType.DockerSwarm && (
        <p className="text-sm text-muted-foreground">
          Network and disk I/O include containers on the connected host and Swarm nodes reporting through node Agents.
          Missing or disconnected node Agents leave gaps. CPU, memory, and disk capacity describe the connected host.
        </p>
      )}
      <StatsChartRange range={range} error={error}>
        {!isLoading && stats.length === 0 ? (
          <div className="rounded-md border border-dashed px-6 py-12 text-center text-sm text-muted-foreground">
            No metrics recorded in this range. Try another time range.
          </div>
        ) : (
          <>
            <CpuUsageChart platform={chartPlatform} stats={stats} isLoading={isLoading} />
            <MemoryUsageChart platform={chartPlatform} stats={stats} isLoading={isLoading} />
            <DiskUsageChart platform={chartPlatform} stats={stats} isLoading={isLoading} />
            <IoUsage kind="network" stats={stats} isLoading={isLoading} />
            <IoUsage kind="disk" stats={stats} isLoading={isLoading} />
          </>
        )}
      </StatsChartRange>
    </div>
  );
};

const CpuUsageChart = ({
  platform,
  stats,
  isLoading,
  controls,
}: {
  platform: PlatformView;
  stats: PlatformStatsDatum[];
  isLoading: boolean;
  controls?: ReactNode;
}) => {
  // Summary values are current samples; chart history contains bucket averages.
  const latest = platform.stats?.at(0);
  const chartConfig = useMemo(
    () =>
      ({
        cpuUsage: {
          label: 'CPU Usage',
          color: 'var(--chart-1)',
        },
      }) satisfies ChartConfig,
    [],
  );

  return (
    <StatsChartCard
      title="CPU Usage"
      description="Showing container CPU usage as a share of platform capacity over the selected period"
      controls={controls}
      chartConfig={chartConfig}
      stats={stats}
      isLoading={isLoading}
      areas={[
        {
          key: 'cpuUsage',
          gradientId: 'fillPlatformCpuUsage',
          formatter: (value) => formatPercent(Number(value)),
        },
      ]}>
      <StatsSummaryItem
        label="Usage"
        value={
          platform.status === PlatformStatus.Online && latest?.cpuUsage != null ? formatPercent(latest.cpuUsage) : '-'
        }
      />
    </StatsChartCard>
  );
};

const MemoryUsageChart = ({
  platform,
  stats,
  isLoading,
  controls,
}: {
  platform: PlatformView;
  stats: PlatformStatsDatum[];
  isLoading: boolean;
  controls?: ReactNode;
}) => {
  // Summary values are current samples; chart history contains bucket averages.
  const latest = platform.stats?.at(0);
  const chartConfig = useMemo(
    () =>
      ({
        memoryUsage: {
          label: 'Memory Usage',
          color: 'var(--chart-2)',
        },
      }) satisfies ChartConfig,
    [],
  );

  return (
    <StatsChartCard
      title="Memory Usage"
      description="Showing container working-set memory over the selected period"
      controls={controls}
      chartConfig={chartConfig}
      stats={stats}
      isLoading={isLoading}
      areas={[
        {
          key: 'memoryUsage',
          gradientId: 'fillPlatformMemoryUsage',
          formatter: (value) => formatPercent(Number(value)),
        },
      ]}>
      <StatsSummaryItem
        label="Usage"
        value={
          platform.status === PlatformStatus.Online && latest?.memoryUsage != null
            ? formatPercent(latest.memoryUsage)
            : '-'
        }
      />
      <StatsSummaryItem
        label="Used"
        value={
          platform.status === PlatformStatus.Online && latest?.memoryUsage != null && platform.memTotal > 0
            ? byteTransform((latest.memoryUsage / 100) * platform.memTotal, 2)
            : '-'
        }
      />
      <StatsSummaryItem label="Total" value={byteTransform(platform.memTotal, 2)} />
    </StatsChartCard>
  );
};

export const DiskUsageChart = ({
  platform,
  stats,
  isLoading,
  controls,
}: {
  platform: PlatformView;
  stats: PlatformStatsDatum[];
  isLoading: boolean;
  controls?: ReactNode;
}) => {
  const current = getCurrentDiskUsage(platform);
  const hasHistoricalData = stats.some((stat) => stat.diskUsage !== null);
  const chartConfig = useMemo(
    () =>
      ({
        diskUsage: {
          label: 'Disk Usage',
          color: 'var(--chart-3)',
        },
      }) satisfies ChartConfig,
    [],
  );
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
    <StatsChartCard
      title="Disk Usage"
      description="Showing Docker storage filesystem usage over the selected period"
      controls={controls}
      chartConfig={chartConfig}
      stats={stats}
      isLoading={isLoading}
      notice={!current && hasHistoricalData ? unavailable : undefined}
      emptyState={!hasHistoricalData ? (current ? noHistory : unavailable) : undefined}
      areas={[
        {
          key: 'diskUsage',
          gradientId: 'fillPlatformDiskUsage',
          formatter: (value) => formatPercent(Number(value)),
        },
      ]}>
      <StatsSummaryItem label="Usage" value={current ? formatPercent(current.usagePercent) : <EmptyValue />} />
      <StatsSummaryItem label="Used" value={current ? byteTransform(current.usedBytes, 2) : <EmptyValue />} />
      <StatsSummaryItem label="Total" value={current ? byteTransform(current.totalBytes, 2) : <EmptyValue />} />
      <StatsSummaryItem label="Available" value={current ? byteTransform(current.availableBytes, 2) : <EmptyValue />} />
    </StatsChartCard>
  );
};

type StatsChartArea = {
  key: keyof Omit<PlatformStatsDatum, 'created'>;
  gradientId: string;
  formatter: (value: unknown) => ReactNode;
};

const StatsChartCard = ({
  title,
  description,
  controls,
  chartConfig,
  stats,
  isLoading,
  areas,
  children,
  notice,
  emptyState,
}: {
  title: string;
  description: string;
  controls?: ReactNode;
  chartConfig: ChartConfig;
  stats: PlatformStatsDatum[];
  isLoading: boolean;
  areas: StatsChartArea[];
  children?: ReactNode;
  notice?: ReactNode;
  emptyState?: ReactNode;
}) => {
  const bounds = useStatsChartBounds();
  const gradientDefs = useMemo(
    () => (
      <defs>
        {areas.map((area) => (
          <linearGradient key={area.gradientId} id={area.gradientId} x1="0" y1="0" x2="0" y2="1">
            <stop offset="5%" stopColor={`var(--color-${area.key})`} stopOpacity={0.18} />
            <stop offset="95%" stopColor={`var(--color-${area.key})`} stopOpacity={0.02} />
          </linearGradient>
        ))}
      </defs>
    ),
    [areas],
  );

  const memoizedChart = useMemo(
    () => (
      <AreaChart data={statsChartData(stats, bounds)} accessibilityLayer>
        {gradientDefs}
        <CartesianGrid vertical={false} strokeDasharray="3 3" />
        <YAxis {...statsValueAxis('percent')} />
        <XAxis
          {...statsAxis(bounds)}
          dataKey="created"
          tickLine={false}
          axisLine={false}
          tickMargin={8}
          minTickGap={32}
          tickFormatter={(timestamp) =>
            dayjs(Number(timestamp) * 1000).format(bounds && bounds.to - bounds.from > 86400 ? 'MMM D HH:mm' : 'HH:mm')
          }
        />
        <ChartTooltip
          cursor={CHART_HOVER_CURSOR}
          content={
            <ChartTooltipContent
              indicator="dot"
              labelFormatter={formatTooltipLabel}
              valueFormatter={(value, name) => {
                const key = name as StatsChartArea['key'];
                const area = areas.find((item) => item.key === key);
                return area?.formatter(value) ?? String(value);
              }}
            />
          }
        />
        {areas.map((area) => (
          <Area
            key={area.key}
            dataKey={area.key}
            type="linear"
            isAnimationActive={false}
            connectNulls={false}
            activeDot={CHART_ACTIVE_DOT}
            fill={`url(#${area.gradientId})`}
            stroke={`var(--color-${area.key})`}
          />
        ))}
        <ChartLegend content={<ChartLegendContent />} />
      </AreaChart>
    ),
    [areas, gradientDefs, stats, bounds],
  );

  return isLoading ? (
    <Skeleton className="h-56.25 w-full rounded-xl" />
  ) : (
    <Card className={statsPanelClassName}>
      <StatsPanelHeader title={title} description={description} controls={controls}>
        {children}
      </StatsPanelHeader>
      {notice}
      <CardContent className="px-2 sm:px-6">
        {emptyState ?? (
          <ChartContainer config={chartConfig} className="aspect-auto h-62.5 w-full">
            {memoizedChart}
          </ChartContainer>
        )}
      </CardContent>
    </Card>
  );
};

const DiskChartState = ({ compact, title, children }: { compact: boolean; title: string; children: ReactNode }) => (
  <div
    className={
      compact
        ? 'border-t px-6 py-3 text-xs text-muted-foreground'
        : 'flex h-62.5 flex-col items-center justify-center px-6 text-center'
    }>
    <div className="font-medium text-foreground">{title}</div>
    <div className="mt-1 text-muted-foreground">{children}</div>
  </div>
);

const formatPercent = (value: number) => `${toFixedNumber(value, undefined, 2)}%`;
const formatTooltipLabel = (_: unknown, payload: readonly any[]) => {
  const created = Number(payload.at(0)?.payload?.created ?? 0);
  return created ? dayjs(created * 1000).format('MMM D, h:mm:ss A') : '-';
};
