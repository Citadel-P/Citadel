import { ByteSize, ByteUsage, EmptyValue } from '@/features/tags/components';
import { useHoverPopover } from './use-hover-popover';
import { ContainerStateStatus, type ContainerStatView } from '@/api/generated/api.types';
import { Button } from '@/components/ui/button';
import { Popover, PopoverAnchor, PopoverContent } from '@/components/ui/popover';
import { byteTransform } from '@/lib/bytes.helper';
import { memoryBreakdown } from '@/lib/memory-stats';
import { cn } from '@/lib/utils';

export function MemoryUsageCell({
  state,
  stats,
  hostMemory,
  className,
}: {
  state: ContainerStateStatus;
  stats?: Partial<ContainerStatView> | null;
  hostMemory?: number;
  className?: string;
}) {
  const { open, changeOpen, triggerProps, contentProps, titleId } = useHoverPopover();

  if (state !== ContainerStateStatus.Running) {
    return <EmptyValue className={className} />;
  }
  const breakdown = stats ? memoryBreakdown(stats) : undefined;
  const format = (value: number | null | undefined) =>
    value != null && Number.isFinite(value) && value >= 0 ? byteTransform(value, 2) : '-';
  const unlimited = !!hostMemory && (stats?.memoryLimit ?? 0) >= hostMemory;
  const usage = unlimited
    ? `${format(stats?.memoryActive)}, no limit`
    : `${format(stats?.memoryActive)} / ${format(stats?.memoryLimit)}`;
  const rows = [
    ['Memory excluding file cache', breakdown?.nonCache, 'bg-chart-1'],
    ['Active file cache', breakdown?.activeCache, 'bg-chart-2'],
    ['Inactive file cache', stats?.memoryCache, 'bg-chart-3'],
  ] as const;
  return (
    <Popover open={open} onOpenChange={changeOpen}>
      <PopoverAnchor asChild>
        <Button
          {...triggerProps}
          type="button"
          variant="ghost"
          className={cn(
            'h-auto rounded-sm p-0 text-left text-sm font-normal hover:bg-transparent dark:hover:bg-transparent',
            className,
          )}
          aria-label={`Memory breakdown: ${usage}`}>
          {unlimited ? (
            <ByteSize value={stats?.memoryActive} />
          ) : (
            <ByteUsage used={stats?.memoryActive} limit={stats?.memoryLimit} />
          )}
        </Button>
      </PopoverAnchor>
      <PopoverContent
        {...contentProps}
        className="max-h-[min(32rem,var(--radix-popover-content-available-height))] w-[min(26rem,calc(100vw-1.5rem))] overflow-y-auto overscroll-contain rounded-xl p-0 shadow-lg">
        <div className="border-b bg-muted/20 px-4 py-3">
          <h2 id={titleId} className="text-sm font-semibold">
            Memory breakdown
          </h2>
          <p className="mt-1 text-xs text-muted-foreground">Working set includes active file cache.</p>
        </div>
        <div className="space-y-3 p-4 text-sm">
          <dl className="space-y-2">
            <div className="flex justify-between gap-4 font-medium">
              <dt>Working set</dt>
              <dd className="tabular-nums">{format(stats?.memoryActive)}</dd>
            </div>
            {rows.map(([label, value, color]) => (
              <div key={label} className="flex items-center justify-between gap-4">
                <dt className="flex items-center gap-2">
                  <span aria-hidden="true" className={cn('size-2 shrink-0 rounded-sm', color)} />
                  {label}
                </dt>
                <dd className="tabular-nums">{format(value)}</dd>
              </div>
            ))}
            <div className="flex justify-between gap-4 border-t pt-2">
              <dt>Memory limit</dt>
              <dd className="tabular-nums">{unlimited ? 'No limit' : format(stats?.memoryLimit)}</dd>
            </div>
          </dl>
          {breakdown?.nonCache == null && (
            <p className="text-xs text-muted-foreground">The full breakdown is unavailable for this reading.</p>
          )}
          <p className="text-xs text-muted-foreground">
            Shared memory remains in memory excluding file cache. This is not process RSS.
          </p>
        </div>
      </PopoverContent>
    </Popover>
  );
}
