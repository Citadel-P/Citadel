import { statsChartData, statsValueAxis, statsTickFormat } from '@/lib/stats-chart';
import { useStatsChartBounds } from '@/components/custom/stats-chart-range';
import { statsAxis } from '@/lib/stats-range';
import { Area, AreaChart, CartesianGrid, XAxis, YAxis } from 'recharts';
import {
  CHART_ACTIVE_DOT,
  CHART_HOVER_CURSOR,
  ChartContainer,
  ChartTooltip,
  ChartTooltipContent,
} from '@/components/ui/chart';
import {
  compactStatsCard,
  compactStatsContent,
  StatsChartHeader,
  statsChartHeight,
  statsSummary,
  type StatsPanelOptions,
  type StatsMetric,
} from '@/components/custom/stats-panel';
import { Card, CardContent } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { useId, type ReactNode } from 'react';
import dayjs from 'dayjs';

const series = {
  cpuUsage: { label: 'CPU Usage', color: 'var(--chart-1)' },
  memoryUsage: { label: 'Memory Usage', color: 'var(--chart-4)' },
  diskUsage: { label: 'Disk Usage', color: 'var(--chart-3)' },
};
export const formatPercent = (value: number) => `${value.toFixed(2)}%`;

export function cpuMetrics(
  current: number | null | undefined,
  stats: { cpuUsage?: number | null }[],
  panel: StatsPanelOptions,
): StatsMetric[] {
  return [
    {
      label: panel.historical ? 'Latest' : 'Current',
      value: current != null && Number.isFinite(current) ? formatPercent(current) : '-',
    },
    ...statsSummary(
      stats.map((sample) => sample.cpuUsage),
      formatPercent,
    ),
  ];
}

export function StatsPercentChart({
  stats,
  field,
  description,
  metrics,
  panel,
  isLoading,
  notice,
  emptyState,
}: {
  stats: { created?: number | string | null }[];
  field: keyof typeof series;
  description: string;
  metrics: StatsMetric[];
  panel: StatsPanelOptions;
  isLoading: boolean;
  notice?: ReactNode;
  emptyState?: ReactNode;
}) {
  const bounds = useStatsChartBounds();
  const id = useId().replaceAll(':', '');
  const color = series[field].color;
  return isLoading ? (
    <Skeleton className="h-80 w-full rounded-lg" />
  ) : (
    <Card className={compactStatsCard}>
      <StatsChartHeader panel={panel} title={series[field].label} description={description} metrics={metrics} />
      {notice}
      <CardContent className={compactStatsContent}>
        {emptyState ?? (
          <ChartContainer
            config={{ [field]: series[field] }}
            className={`aspect-auto w-full ${statsChartHeight(panel)}`}>
            <AreaChart syncMethod="value" syncId={panel.syncId} data={statsChartData(stats, bounds)} accessibilityLayer>
              <defs>
                <linearGradient id={id} x1="0" y1="0" x2="0" y2="1">
                  <stop offset="5%" stopColor={color} stopOpacity={0.18} />
                  <stop offset="95%" stopColor={color} stopOpacity={0.02} />
                </linearGradient>
              </defs>
              <CartesianGrid vertical={false} strokeDasharray="3 3" />
              <YAxis {...statsValueAxis('percent')} />
              <XAxis
                {...statsAxis(panel.domain)}
                dataKey="created"
                tickLine={false}
                axisLine={false}
                tickMargin={8}
                minTickGap={32}
                tickFormatter={(timestamp) => dayjs(timestamp * 1000).format(statsTickFormat(panel.domain))}
              />
              <ChartTooltip
                cursor={CHART_HOVER_CURSOR}
                content={
                  <ChartTooltipContent
                    indicator="dot"
                    labelFormatter={(_, points) =>
                      dayjs.unix(Number(points.at(0)?.payload.created)).format('MMM D, HH:mm:ss')
                    }
                    valueFormatter={(value) => formatPercent(Number(value))}
                  />
                }
              />
              <Area
                dataKey={field}
                type="linear"
                isAnimationActive={false}
                connectNulls={false}
                activeDot={CHART_ACTIVE_DOT}
                fill={`url(#${id})`}
                fillOpacity={1}
                strokeWidth={1.6}
                stroke={color}
              />
            </AreaChart>
          </ChartContainer>
        )}
      </CardContent>
    </Card>
  );
}
