import type { ReactNode } from 'react';
import { Clock } from 'lucide-react';
import { SheetDescription, SheetHeader, SheetTitle } from '@/components/ui/sheet';
import { formatRunDuration } from '@/lib/date-time';
import { cn } from '@/lib/utils';
import { resourceColor } from './category-colors';
import { labels, visuals, type Kind } from './operation-visuals';
import { OperationHeaderActions } from './sheet-link-actions';
import { StateBadge } from './state-badge';

export function OperationHeader({
  kind,
  name,
  status,
  action = labels[kind],
  platform,
  elapsedMs,
  actions,
}: {
  kind: Kind;
  name: string;
  status: string;
  action?: string;
  platform?: string | null;
  elapsedMs?: number;
  actions?: ReactNode;
}) {
  const [Icon, category] = visuals[kind];
  return (
    <SheetHeader className="flex-row flex-wrap items-start gap-3">
      <span
        className={cn(
          'flex size-9 shrink-0 items-center justify-center rounded-lg border',
          resourceColor(category).chip,
        )}>
        <Icon aria-hidden className="size-4" />
      </span>
      <div className="grid min-w-0 flex-1 gap-y-1 sm:grid-cols-[minmax(0,1fr)_auto] sm:gap-x-3">
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
          <SheetTitle className="min-w-0 wrap-anywhere">{name}</SheetTitle>
          <span aria-live="polite">
            <StateBadge kind="operation" value={status} className="whitespace-normal" />
          </span>
          <OperationHeaderActions />
        </div>
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 sm:contents">
          <SheetDescription className="text-xs wrap-anywhere sm:col-span-2">
            {action}
            {platform && <> · {platform}</>}
          </SheetDescription>
          {elapsedMs != null && (
            <span
              className="inline-flex items-center gap-1.5 text-xs text-muted-foreground tabular-nums sm:col-start-2 sm:row-start-1 sm:mt-1 sm:self-start"
              title="Elapsed time">
              <Clock aria-hidden className="size-3.5" />
              {formatRunDuration(elapsedMs)}
            </span>
          )}
        </div>
      </div>
      {actions}
    </SheetHeader>
  );
}
