import { EmptyValue } from '@/features/tags/components';
import { memoryBreakdown } from '@/lib/memory-stats';
import { useId, useMemo, type ReactNode } from 'react';
import dayjs from 'dayjs';
import { Area, AreaChart, CartesianGrid, XAxis, YAxis } from 'recharts';
import type { ContainerStatView } from '@/api/generated/api.types';
import {
  compactStatsCard,
  compactStatsContent,
  StatsChartHeader,
  statsChartHeight,
  type StatsPanelOptions,
  statsSummary,
} from '@/components/custom/stats-panel';
import { useStatsChartBounds } from '@/components/custom/stats-chart-range';
import { Card, CardContent } from '@/components/ui/card';
import { SegmentedControl } from '@/components/ui/segmented-control';
import { Skeleton } from '@/components/ui/skeleton';
import {
  CHART_ACTIVE_DOT,
  CHART_HOVER_CURSOR,
  ChartContainer,
  ChartLegend,
  ChartLegendContent,
  ChartTooltip,
  ChartTooltipContent,
  type ChartConfig,
} from '@/components/ui/chart';
import { byteTransform } from '@/lib/bytes.helper';
import { useLocalStorage } from '@/lib/hooks';
import { statsChartData, statsValueAxis, statsTickFormat } from '@/lib/stats-chart';
import { statsAxis, type StatsBounds } from '@/lib/stats-range';

type MemoryStat = Pick<ContainerStatView, 'created'> &
  Partial<Record<'memoryActive' | 'memoryActiveCache' | 'memoryCache' | 'memoryLimit', number | null>>;

const breakdownConfig = {
  nonCache: { label: 'Non-cache memory', color: 'var(--chart-1)' },
  activeCache: { label: 'Active file cache', color: 'var(--chart-2)' },
  inactiveCache: { label: 'Inactive file cache', color: 'var(--chart-3)' },
} satisfies ChartConfig;
const workingSetConfig = { memoryActive: { label: 'Working set', color: 'var(--chart-1)' } } satisfies ChartConfig;

const MemoryUsage = ({
  stats,
  current: latest,
  limitLabel = 'Limit',
  isLoading,
  controls,
  panel,
  embedded,
}: {
  stats: MemoryStat[];
  current?: MemoryStat;
  limitLabel?: string;
  isLoading: boolean;
} & (
  | { panel: StatsPanelOptions; controls?: never; embedded?: never }
  | {
      panel?: never;
      controls?: ReactNode;
      embedded: { bounds: StatsBounds; presentation: 'Line' | 'Area' | 'Gradient'; color: string; legend: boolean };
    }
)) => {
  const range = useStatsChartBounds();
  const bounds = embedded?.bounds ?? range;
  const id = useId().replaceAll(':', '');
  const [storedMode, setMode] = useLocalStorage<'breakdown' | 'working-set'>('stats-memory-view', 'working-set');
  const breakdown = storedMode === 'breakdown';
  const mode = breakdown ? 'breakdown' : 'working-set';
  const config: ChartConfig = breakdown ? breakdownConfig : workingSetConfig;
  const palette = {
    ...config,
    [breakdown ? 'nonCache' : 'memoryActive']: {
      label: config[breakdown ? 'nonCache' : 'memoryActive'].label,
      color: embedded?.color ?? 'var(--chart-4)',
    },
  };
  const data = useMemo(() => stats.map(memoryBreakdown), [stats]);
  const unavailable =
    breakdown && data.some((point) => (!embedded || 'memoryActive' in point) && point.nonCache == null);
  const latestBreakdown = latest ? memoryBreakdown(latest) : undefined;
  const summary = breakdown
    ? ([
        ['Non-cache memory', latestBreakdown?.nonCache, 'nonCache'],
        ['Active file cache', latestBreakdown?.activeCache, 'activeCache'],
        ['Inactive file cache', latestBreakdown?.inactiveCache, 'inactiveCache'],
      ] as const)
    : ([['Working set', latest?.memoryActive, 'memoryActive']] as const);

  const modeControl = (
    <SegmentedControl
      aria-label="Memory Usage view"
      value={mode}
      onValueChange={(value) => setMode(value as typeof mode)}
      options={[
        { value: 'breakdown', label: 'Breakdown' },
        { value: 'working-set', label: 'Working set' },
      ]}
    />
  );
  return isLoading ? (
    <Skeleton className={panel ? 'h-80 w-full rounded-lg' : 'h-56.25 w-full rounded-xl'} />
  ) : (
    <Card className={embedded ? 'min-h-32 flex-1 gap-1 border-0 bg-transparent p-0 shadow-none' : compactStatsCard}>
      {embedded ? (
        <div className="flex flex-wrap items-center justify-between gap-2 text-xs tabular-nums">
          <dl className="flex flex-wrap gap-x-4 gap-y-1">
            {summary.map(([label, value]) => (
              <div key={label}>
                <dt className="text-2xs text-muted-foreground">{label}</dt>
                <dd className="font-mono text-base font-semibold">
                  {value == null ? <EmptyValue /> : byteTransform(value, 2)}
                </dd>
              </div>
            ))}
          </dl>
          <div className="flex flex-wrap items-center gap-2">
            {controls}
            {modeControl}
          </div>
        </div>
      ) : (
        <StatsChartHeader
          panel={panel}
          title="Memory Usage"
          description={
            breakdown
              ? 'Non-cache memory and active/inactive filesystem cache. Shared memory stays in non-cache memory.'
              : 'Docker working set: includes active file cache and excludes inactive file cache. Average and peak use the displayed samples.'
          }
          controls={modeControl}
          metrics={[
            ...summary.map(([label, value, key]) => ({
              label,
              value: value == null ? <EmptyValue /> : byteTransform(value, 2),
              color: breakdown ? palette[key].color : undefined,
            })),
            ...(!breakdown
              ? statsSummary(
                  stats.map((s) => s.memoryActive),
                  (v) => byteTransform(v, 2),
                )
              : []),
            {
              label: limitLabel,
              value: latest?.memoryLimit == null ? <EmptyValue /> : byteTransform(latest.memoryLimit, 2),
              secondary: true,
            },
          ]}
        />
      )}
      <CardContent className={embedded ? 'flex min-h-0 flex-1 flex-col p-0' : compactStatsContent}>
        {unavailable && (
          <p className="pl-4 text-xs text-muted-foreground" role="status">
            Memory breakdown is unavailable for some samples. Select Working set to view those measurements.
          </p>
        )}
        <ChartContainer
          config={palette}
          className={embedded ? 'min-h-20 w-full flex-1 aspect-auto' : `aspect-auto w-full ${statsChartHeight(panel)}`}>
          <AreaChart
            syncMethod="value"
            syncId={panel?.syncId}
            data={embedded ? data : statsChartData(data, bounds)}
            accessibilityLayer>
            <defs>
              {Object.keys(config).map((key) => (
                <linearGradient key={key} id={`${id}-${key}`} x1="0" y1="0" x2="0" y2="1">
                  <stop offset="5%" stopColor={`var(--color-${key})`} stopOpacity={panel ? 0.18 : 0.25} />
                  <stop offset="95%" stopColor={`var(--color-${key})`} stopOpacity={panel ? 0.02 : 0.08} />
                </linearGradient>
              ))}
            </defs>
            <CartesianGrid vertical={false} strokeDasharray="3 3" />
            <YAxis {...statsValueAxis('bytes')} />
            <XAxis
              {...statsAxis(panel?.domain ?? bounds)}
              dataKey="created"
              tickLine={false}
              axisLine={false}
              tickMargin={8}
              minTickGap={32}
              tickFormatter={(timestamp) => dayjs(timestamp * 1000).format(statsTickFormat(panel?.domain ?? bounds))}
            />
            <ChartTooltip
              cursor={CHART_HOVER_CURSOR}
              content={
                <ChartTooltipContent
                  indicator="dot"
                  labelFormatter={(_, points) => {
                    const point = points.at(0)?.payload as MemoryStat | undefined;
                    return (
                      <div className="space-y-1">
                        <div>{dayjs(Number(point?.created) * 1000).format('MMM D, HH:mm:ss')}</div>
                        {breakdown && point?.memoryActive != null && point.memoryCache != null && (
                          <>
                            <div>Working set: {byteTransform(point.memoryActive, 2)}</div>
                            <div>Total charged: {byteTransform(point.memoryActive + point.memoryCache, 2)}</div>
                          </>
                        )}
                      </div>
                    );
                  }}
                  valueFormatter={(value) => byteTransform(Number(value), 2)}
                />
              }
            />
            {Object.keys(config).map((key) => (
              <Area
                key={key}
                dataKey={key}
                type="linear"
                isAnimationActive={false}
                connectNulls={false}
                activeDot={CHART_ACTIVE_DOT}
                fill={
                  embedded?.presentation === 'Line'
                    ? 'none'
                    : embedded?.presentation === 'Area'
                      ? `var(--color-${key})`
                      : `url(#${id}-${key})`
                }
                fillOpacity={embedded?.presentation === 'Area' ? 0.18 : 1}
                strokeWidth={panel ? 1.6 : 1}
                stroke={`var(--color-${key})`}
                stackId={breakdown ? 'memory' : undefined}
              />
            ))}
            {embedded?.legend && <ChartLegend content={<ChartLegendContent />} />}
          </AreaChart>
        </ChartContainer>
      </CardContent>
    </Card>
  );
};
export default MemoryUsage;
