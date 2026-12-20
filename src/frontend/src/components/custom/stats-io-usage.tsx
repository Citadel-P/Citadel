import { EmptyValue } from '@/features/tags/components';
import { useId, useMemo } from 'react';
import dayjs from 'dayjs';
import { Area, AreaChart, CartesianGrid, XAxis, YAxis } from 'recharts';
import type { ContainerStatView } from '@/api/generated/api.types';
import {
  compactStatsCard,
  compactStatsContent,
  StatsChartHeader,
  statsChartHeight,
  type StatsPanelOptions,
} from '@/components/custom/stats-panel';
import { useStatsChartBounds } from '@/components/custom/stats-chart-range';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { Card, CardContent } from '@/components/ui/card';
import {
  CHART_ACTIVE_DOT,
  CHART_HOVER_CURSOR,
  ChartContainer,
  ChartTooltip,
  ChartTooltipContent,
  type ChartConfig,
} from '@/components/ui/chart';
import { Skeleton } from '@/components/ui/skeleton';
import { byteTransform } from '@/lib/bytes.helper';
import { useLocalStorage } from '@/lib/hooks';
import { mergeStatsByCreated } from '@/lib/live-stats';
import { statsChartData, statsValueAxis, statsTickFormat } from '@/lib/stats-chart';
import { filterStatsRange, statsAxis } from '@/lib/stats-range';

const series = {
  network: [
    {
      counter: 'rxBytes',
      delta: 'rxBytesDelta',
      rate: 'rxBytesPerSecond',
      label: 'Received',
      color: 'var(--color-teal-500)',
    },
    {
      counter: 'txBytes',
      delta: 'txBytesDelta',
      rate: 'txBytesPerSecond',
      label: 'Sent',
      color: 'var(--color-orange-500)',
    },
  ],
  disk: [
    {
      counter: 'blockReadBytes',
      delta: 'blockReadBytesDelta',
      rate: 'blockReadBytesPerSecond',
      label: 'Read',
      color: 'var(--color-sky-500)',
    },
    {
      counter: 'blockWriteBytes',
      delta: 'blockWriteBytesDelta',
      rate: 'blockWriteBytesPerSecond',
      label: 'Written',
      color: 'var(--chart-5)',
    },
  ],
} as const;

type IoUsageProps = {
  kind: keyof typeof series;
  stats: Pick<
    ContainerStatView,
    | 'created'
    | 'rxBytesDelta'
    | 'txBytesDelta'
    | 'rxBytesPerSecond'
    | 'txBytesPerSecond'
    | 'blockReadBytes'
    | 'blockWriteBytes'
    | 'blockReadBytesDelta'
    | 'blockWriteBytesDelta'
    | 'blockReadBytesPerSecond'
    | 'blockWriteBytesPerSecond'
  >[];
  isLoading: boolean;
  panel: StatsPanelOptions;
};

export function IoUsage({ stats, isLoading, kind, panel }: IoUsageProps) {
  const bounds = useStatsChartBounds();
  const id = useId().replaceAll(':', '');
  const [storedMode, setMode] = useLocalStorage<'accumulated' | 'throughput'>(`stats-${kind}-view`, 'throughput');
  const mode = storedMode === 'throughput' ? 'throughput' : 'accumulated';
  const rate = mode === 'throughput';
  const fields = series[kind];
  const usage = useMemo(() => {
    const totals: (number | undefined)[] = [undefined, undefined];
    const data = mergeStatsByCreated([], bounds ? filterStatsRange(stats, bounds) : stats).map((stat) => {
      const point: { created: number; [key: string]: number | undefined } = { created: stat.created };
      fields.forEach((field, index) => {
        const delta = stat[field.delta];
        if (delta != null && Number.isFinite(delta) && delta >= 0) totals[index] = (totals[index] ?? 0) + delta;
        const speed = stat[field.rate];
        // Backend rates use raw sample intervals, never differences of bucket averages.
        point[field.counter] = rate
          ? speed != null && Number.isFinite(speed) && speed >= 0
            ? speed
            : undefined
          : totals[index];
      });
      return point;
    });
    return { data, totals };
  }, [stats, bounds, fields, rate]);
  const config = useMemo(
    () =>
      Object.fromEntries(fields.map(({ counter, label, color }) => [counter, { label, color }])) satisfies ChartConfig,
    [fields],
  );
  const unavailable = !usage.data.some((point) => fields.some((field) => point[field.counter] != null));
  const title = kind === 'network' ? 'Network Usage' : 'Disk I/O';

  return isLoading ? (
    <Skeleton className="h-80 w-full rounded-lg" />
  ) : (
    <Card className={compactStatsCard}>
      <StatsChartHeader
        panel={panel}
        title={title}
        description={
          rate ? 'Transfer rate · totals cover the selected period' : 'Traffic recorded over the selected period'
        }
        controls={
          <SegmentedControl
            aria-label={`${title} view`}
            value={mode}
            onValueChange={(value) => setMode(value as typeof mode)}
            options={[
              { value: 'accumulated', label: 'Accumulated' },
              { value: 'throughput', label: 'Throughput' },
            ]}
          />
        }
        metrics={fields.map((field, index) => {
          const total = usage.totals[index];
          const speed = usage.data.at(-1)?.[field.counter];
          return {
            label: field.label,
            color: field.color,
            value: rate ? (
              <>
                {speed == null ? <EmptyValue /> : `${byteTransform(speed, 2)}/s`}{' '}
                <span className="text-xs font-normal text-muted-foreground @max-[26rem]/header:block @min-[26rem]/header:ml-2">
                  {total == null ? '—' : byteTransform(total, 2)} total
                </span>
              </>
            ) : total == null ? (
              <EmptyValue />
            ) : (
              byteTransform(total, 2)
            ),
          };
        })}
      />
      <CardContent className={compactStatsContent}>
        {unavailable ? (
          <div
            className={`flex ${statsChartHeight(panel)} items-center justify-center px-4 text-center text-sm text-muted-foreground`}>
            {kind === 'disk' && !stats.some((stat) => stat.blockReadBytes != null || stat.blockWriteBytes != null)
              ? 'Disk I/O is not reported in the selected period.'
              : 'Not enough measurements in this period. At least two observations are needed.'}
          </div>
        ) : (
          <ChartContainer config={config} className={`aspect-auto w-full ${statsChartHeight(panel)}`}>
            <AreaChart
              syncMethod="value"
              syncId={panel.syncId}
              data={statsChartData(usage.data, bounds)}
              accessibilityLayer>
              <defs>
                {fields.map((field) => (
                  <linearGradient key={field.counter} id={`${id}-${field.counter}`} x1="0" y1="0" x2="0" y2="1">
                    <stop offset="5%" stopColor={`var(--color-${field.counter})`} stopOpacity={0.18} />
                    <stop offset="95%" stopColor={`var(--color-${field.counter})`} stopOpacity={0.02} />
                  </linearGradient>
                ))}
              </defs>
              <CartesianGrid vertical={false} strokeDasharray="3 3" />
              <YAxis {...statsValueAxis(rate ? 'bytesPerSecond' : 'bytes')} />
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
                    labelFormatter={(_, points) =>
                      dayjs(Number(points.at(0)?.payload.created) * 1000).format('MMM D, HH:mm:ss')
                    }
                    valueFormatter={(value) => `${byteTransform(Number(value), 2)}${rate ? '/s' : ''}`}
                  />
                }
              />
              {fields.map((field) => (
                <Area
                  key={field.counter}
                  dataKey={field.counter}
                  type="linear"
                  isAnimationActive={false}
                  connectNulls={false}
                  activeDot={CHART_ACTIVE_DOT}
                  fill={`url(#${id}-${field.counter})`}
                  strokeWidth={1.6}
                  stroke={`var(--color-${field.counter})`}
                />
              ))}
            </AreaChart>
          </ChartContainer>
        )}
      </CardContent>
    </Card>
  );
}
