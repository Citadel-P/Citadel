import { ChartNoAxesCombined } from 'lucide-react';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { STATS_PRESETS } from '@/lib/stats-range';
import { cn } from '@/lib/utils';
import type { ReactNode } from 'react';
import type { StatsRangeState } from '@/hooks/useStatsRange';

export function StatsRangePicker({
  range,
  showLabel = true,
  includeCalendarDays = true,
  label = 'Time range',
  icon,
  triggerClassName,
}: {
  range: Pick<StatsRangeState, 'selection' | 'setSelection'>;
  showLabel?: boolean;
  includeCalendarDays?: boolean;
  label?: string;
  icon?: ReactNode;
  triggerClassName?: string;
}) {
  const value = range.selection.kind === 'relative' ? String(range.selection.minutes) : range.selection.kind;
  return (
    <div className="flex items-center gap-2">
      {showLabel && (
        <div className="hidden items-center gap-1.5 text-xs font-medium sm:flex">
          <ChartNoAxesCombined className="size-3.5 text-muted-foreground" />
          History
        </div>
      )}
      <Select
        value={value}
        onValueChange={(next) =>
          range.setSelection(
            next === 'today' || next === 'yesterday' ? { kind: next } : { kind: 'relative', minutes: Number(next) },
          )
        }>
        <SelectTrigger
          aria-label={label}
          className={cn('h-8 w-36 bg-background text-xs shadow-none', triggerClassName)}>
          {icon}
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {STATS_PRESETS.map(({ minutes, label }) => (
            <SelectItem key={minutes} value={String(minutes)}>
              {label}
            </SelectItem>
          ))}
          {includeCalendarDays && (
            <>
              <SelectItem value="today">Today</SelectItem>
              <SelectItem value="yesterday">Yesterday</SelectItem>
            </>
          )}
        </SelectContent>
      </Select>
    </div>
  );
}
