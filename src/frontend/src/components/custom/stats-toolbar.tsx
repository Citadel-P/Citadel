import { Pause, Play, ZoomIn, ZoomOut } from 'lucide-react';
import { StatsRangePicker } from '@/components/custom/stats-range-picker';
import { statusIndicatorClass } from '@/components/custom/status-tone';
import { Button } from '@/components/ui/button';
import { SegmentedControl } from '@/components/ui/segmented-control';
import type { StatsRangeState } from '@/hooks/useStatsRange';
import { STATS_PRESETS } from '@/lib/stats-range';
import { cn } from '@/lib/utils';

const presets = STATS_PRESETS.filter(({ minutes }) => minutes !== 2880).map(({ minutes, shortLabel }) => ({
  value: String(minutes),
  label: shortLabel,
}));

export function StatsToolbar({
  range,
  fresh,
  paused,
  onPause,
  zoomed,
  onZoom,
}: {
  range: StatsRangeState;
  fresh: boolean;
  paused: boolean;
  onPause?: () => void;
  zoomed: boolean;
  onZoom?: () => void;
}) {
  const selection = range.selection;
  const zoomLabel = zoomed ? 'Show full range' : 'Zoom to data';
  const quickRange = selection.kind === 'relative' ? String(selection.minutes) : '';
  return (
    <div className="flex flex-wrap items-center justify-end gap-1">
      {range.live && (paused || !fresh) && (
        <span className="mr-1 flex items-center gap-1.5 text-xs text-muted-foreground">
          <span
            aria-hidden
            className={cn('size-1.5 rounded-full', statusIndicatorClass[paused ? 'neutral' : 'unknown'])}
          />
          {paused ? 'Paused' : 'No live data'}
        </span>
      )}
      <SegmentedControl
        aria-label="Quick range"
        className="hidden xl:inline-flex"
        value={quickRange}
        options={presets}
        onValueChange={(value) => range.setSelection({ kind: 'relative', minutes: Number(value) })}
      />
      <StatsRangePicker
        range={range}
        showLabel={false}
        triggerClassName={cn(
          'w-28',
          presets.some((p) => p.value === quickRange) &&
            'xl:w-7 xl:justify-center xl:border-transparent xl:px-1 xl:[&>span]:hidden',
        )}
      />
      {onZoom && (
        <Button
          type="button"
          size="icon-sm"
          variant={zoomed ? 'secondary' : 'ghost'}
          className="size-8"
          aria-label={zoomLabel}
          title={zoomLabel}
          onClick={onZoom}>
          {zoomed ? <ZoomOut /> : <ZoomIn />}
        </Button>
      )}
      {range.live && (
        <Button
          type="button"
          size="icon-sm"
          variant="ghost"
          className="size-8"
          disabled={!onPause}
          aria-label={paused ? 'Resume charts' : 'Pause charts'}
          title={paused ? 'Resume charts' : 'Pause charts'}
          onClick={onPause}>
          {paused ? <Play /> : <Pause />}
        </Button>
      )}
    </div>
  );
}
