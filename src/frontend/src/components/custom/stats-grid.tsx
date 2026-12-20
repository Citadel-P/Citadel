import { Fragment, useId, useState, type ReactNode } from 'react';
import dayjs from 'dayjs';
import type { StatsRangeState } from '@/hooks/useStatsRange';
import { cn } from '@/lib/utils';
import { StatsChartRange } from './stats-chart-range';
import type { StatsPanelOptions } from './stats-panel';
import { StatsToolbar } from './stats-toolbar';

const formatTime = (time: number) => dayjs.unix(time).format('MMM D, HH:mm:ss');

export type StatsChartProps<T, R> = {
  stats: T[];
  resource: R;
  isLoading: boolean;
  panel: StatsPanelOptions;
};

export function StatsGrid<T extends { created?: number | string | null }, R>({
  stats: samples,
  resource,
  range,
  isLoading,
  error,
  online,
  latest,
  charts,
}: {
  stats: T[];
  resource: R;
  range: StatsRangeState;
  isLoading: boolean;
  error?: unknown;
  online: boolean;
  latest: number;
  charts: Record<string, (props: StatsChartProps<T, R>) => ReactNode>;
}) {
  const syncId = useId();
  const [expanded, setExpanded] = useState<string>();
  const [zoom, setZoom] = useState(false);
  const snapshot = { stats: samples, resource, bounds: range.bounds };
  const [paused, setPaused] = useState<typeof snapshot>();
  const { stats, resource: displayed, bounds } = paused ?? snapshot;
  const first = Number(stats[0]?.created);
  const last = Number(stats.at(-1)?.created);
  // The live range clock ticks every ten seconds. Allow three missed ticks.
  const fresh = !error && online && Math.abs(range.bounds.to - Math.max(last || 0, latest)) <= 30;
  // Zoom only changes the axis. Keep the requested buckets, gaps and I/O totals.
  const canZoom = last > first && first - bounds.from > (bounds.to - bounds.from) / 4;
  const domain = zoom && canZoom ? { from: first, to: last } : bounds;
  const toolbarRange = {
    ...range,
    bounds,
    setSelection: (next: StatsRangeState['selection']) => {
      setPaused(undefined);
      setZoom(false);
      range.setSelection(next);
    },
  };
  const panel = (key: string) => ({
    syncId,
    domain,
    historical: !range.live || !!paused || !fresh,
    expanded: expanded === key,
    onToggle: () => setExpanded(expanded === key ? undefined : key),
  });

  return (
    <div data-slot="stats-panels" className="@container flex min-w-0 flex-col gap-3">
      <StatsChartRange
        range={toolbarRange}
        error={error}
        actions={
          <StatsToolbar
            range={toolbarRange}
            fresh={fresh}
            paused={!!paused}
            zoomed={zoom && canZoom}
            onZoom={canZoom && !isLoading && !error ? () => setZoom(!zoom) : undefined}
            onPause={
              paused ? () => setPaused(undefined) : stats.length && !error ? () => setPaused(snapshot) : undefined
            }
          />
        }>
        {!isLoading && stats.length === 0 ? (
          <div className="rounded-md border border-dashed px-6 py-12 text-center text-sm text-muted-foreground">
            No metrics recorded in this range. Try another time range.
          </div>
        ) : (
          <>
            {!isLoading && (!range.live || paused || !fresh) && (
              <div className="text-xs text-muted-foreground tabular-nums">
                {!range.live || paused
                  ? `${formatTime(bounds.from)} – ${formatTime(bounds.to)}`
                  : `Last sample ${formatTime(last)}`}
              </div>
            )}
            <div
              className={cn(
                'grid min-w-0 grid-cols-1 gap-4',
                !expanded && '@[52rem]:grid-cols-2 [&>:last-child:nth-child(odd)]:col-span-full',
              )}>
              {Object.entries(charts).map(([key, render]) =>
                !expanded || expanded === key ? (
                  <Fragment key={key}>{render({ stats, resource: displayed, isLoading, panel: panel(key) })}</Fragment>
                ) : null,
              )}
            </div>
          </>
        )}
      </StatsChartRange>
    </div>
  );
}
