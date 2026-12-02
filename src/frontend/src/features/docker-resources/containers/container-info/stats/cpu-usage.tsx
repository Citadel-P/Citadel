import { statsChartData, statsValueAxis } from '@/lib/stats-chart';
import { useStatsChartBounds } from '@/components/custom/stats-chart-range';
import { statsAxis } from '@/lib/stats-range';
import { Area, AreaChart, CartesianGrid, XAxis, YAxis } from 'recharts';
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
import { statsPanelClassName, StatsPanelHeader, StatsSummaryItem } from '@/components/custom/common';
import { Card, CardContent } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { ReactNode, useMemo } from 'react';
import dayjs from 'dayjs';
import { ContainerStatView } from '@/api/generated/api.types';
import type { ContainerStatsResource } from './types';

const CpuUsageHeader = ({
  container,
  controls,
}: {
  container: ContainerStatsResource | undefined;
  controls?: ReactNode;
}) => (
  <StatsPanelHeader
    title="CPU Usage"
    description="Showing total CPU usage over the selected period"
    controls={controls}>
    <StatsSummaryItem
      label="Usage"
      value={
        container?.state === 'Running' && container?.containerStat && container.containerStat.cpuUsage
          ? `${(container.containerStat.cpuUsage as number).toFixed(2)}%`
          : '-'
      }
    />
  </StatsPanelHeader>
);

const CpuUsage = ({
  stats,
  container,
  isLoading,
  controls,
}: {
  stats: Omit<ContainerStatView, 'containerId'>[];
  container: ContainerStatsResource | undefined;
  isLoading: boolean;
  controls?: ReactNode;
}) => {
  const bounds = useStatsChartBounds();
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

  const gradientDefs = useMemo(
    () => (
      <defs>
        <linearGradient id="fillcpuUsage" x1="0" y1="0" x2="0" y2="1">
          <stop offset="5%" stopColor="var(--color-cpuUsage)" stopOpacity={0.18} />
          <stop offset="95%" stopColor="var(--color-cpuUsage)" stopOpacity={0.02} />
        </linearGradient>
      </defs>
    ),
    [],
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
            dayjs(timestamp * 1000).format(bounds && bounds.to - bounds.from > 86400 ? 'MMM D HH:mm' : 'HH:mm')
          }
        />
        <ChartTooltip
          cursor={CHART_HOVER_CURSOR}
          content={
            <ChartTooltipContent
              indicator="dot"
              labelFormatter={(_, n) => {
                const created = (n.at(0)?.payload as ContainerStatView).created as number;
                return dayjs(created * 1000).format('MMM D, h:mm:ss A');
              }}
              valueFormatter={(value) => `${Number(value).toFixed(2)}%`}
            />
          }
        />
        <Area
          dataKey="cpuUsage"
          type="linear"
          isAnimationActive={false}
          connectNulls={false}
          activeDot={CHART_ACTIVE_DOT}
          fill="url(#fillcpuUsage)"
          stroke="var(--color-cpuUsage)"
          stackId="a"
        />
        <ChartLegend content={<ChartLegendContent />} />
      </AreaChart>
    ),
    [stats, gradientDefs, bounds],
  );

  return isLoading ? (
    <Skeleton className="h-56.25 w-full rounded-xl" />
  ) : (
    <Card className={statsPanelClassName}>
      <CpuUsageHeader container={container} controls={controls} />
      <CardContent className="px-2 sm:px-6">
        <ChartContainer config={chartConfig} className="aspect-auto h-62.5 w-full">
          {memoizedChart}
        </ChartContainer>
      </CardContent>
    </Card>
  );
};

export default CpuUsage;
