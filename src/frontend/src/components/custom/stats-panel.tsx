import { Info, Maximize2, Minimize2 } from 'lucide-react';
import type { ReactNode } from 'react';
import { Button } from '@/components/ui/button';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import type { StatsBounds } from '@/lib/stats-range';
import { cn } from '@/lib/utils';

export type StatsPanelOptions = {
  syncId: string;
  filter?: ReactNode;
  expanded: boolean;
  onToggle: () => void;
  historical: boolean;
  domain: StatsBounds;
};

export type StatsMetric = { label: string; value: ReactNode; secondary?: boolean; color?: string };

export const compactStatsCard = 'rounded-lg bg-sidebar pt-0 shadow-none min-w-0 gap-4 pb-2';
export const compactStatsContent = 'mt-auto pl-0 pr-4';

export function statsChartHeight(panel: StatsPanelOptions) {
  return panel.expanded ? 'h-[clamp(20rem,55vh,42rem)]' : 'h-52';
}

export function StatsChartHeader({
  panel,
  title,
  description,
  controls,
  metrics,
}: {
  panel: StatsPanelOptions;
  title: string;
  description: string;
  controls?: ReactNode;
  metrics: StatsMetric[];
}) {
  const action = panel.expanded ? 'Collapse' : 'Expand';
  return (
    <div className="@container/header space-y-3 px-4 pt-3">
      <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
        <h3 className="mr-auto flex items-center gap-1 text-sm font-medium">
          {title}
          <Tooltip>
            <TooltipTrigger asChild>
              <Button
                variant="ghost"
                type="button"
                size="icon-xs"
                className="text-muted-foreground"
                aria-label={`About ${title}`}>
                <Info className="size-3.5" />
              </Button>
            </TooltipTrigger>
            <TooltipContent className="max-w-72">{description}</TooltipContent>
          </Tooltip>
        </h3>
        {(controls || panel.filter) && (
          <div
            className={cn(
              'flex flex-wrap items-center gap-2',
              panel.filter
                ? '@max-[30rem]/header:order-last @max-[30rem]/header:w-full'
                : '@max-[21rem]/header:order-last @max-[21rem]/header:w-full',
            )}>
            {controls}
            {panel.filter}
          </div>
        )}
        <Button
          type="button"
          size="icon-sm"
          variant="ghost"
          className="size-7 text-muted-foreground"
          onClick={panel.onToggle}
          aria-expanded={panel.expanded}
          aria-label={`${action} ${title}`}
          title={`${action} ${title}`}>
          {panel.expanded ? <Minimize2 className="size-3.5" /> : <Maximize2 className="size-3.5" />}
        </Button>
      </div>
      <dl
        className={cn(
          'flex flex-wrap gap-x-5 gap-y-2 tabular-nums',
          metrics.length === 4 && '@max-[21rem]/header:grid @max-[21rem]/header:grid-cols-2',
        )}>
        {metrics.map(({ label, value, secondary, color }) => (
          <div key={label} className="space-y-1">
            <dt className="flex items-center gap-1.5 text-xs text-muted-foreground">
              {color && <span aria-hidden className="size-2 rounded-sm" style={{ backgroundColor: color }} />}
              {label}
            </dt>
            <dd className={cn('whitespace-nowrap', secondary ? 'text-sm/5 font-normal' : 'text-md/5 font-medium')}>
              {value}
            </dd>
          </div>
        ))}
      </dl>
    </div>
  );
}

// These summarize plotted buckets, not individual observations within a bucket.
export function statsSummary(values: (number | null | undefined)[], format: (value: number) => string): StatsMetric[] {
  const valid = values.filter((value): value is number => value != null && Number.isFinite(value));
  return [
    {
      label: 'Average',
      value: valid.length ? format(valid.reduce((sum, n) => sum + n, 0) / valid.length) : '-',
      secondary: true,
    },
    { label: 'Peak', value: valid.length ? format(Math.max(...valid)) : '-', secondary: true },
  ];
}
