import type { ComponentType, ReactNode } from 'react';
import { Clock } from 'lucide-react';
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from '@/components/ui/sheet';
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
  linkActions = <OperationHeaderActions />,
}: {
  kind: Kind;
  name: string;
  status: string;
  action?: ReactNode;
  platform?: string | null;
  elapsedMs?: number;
  actions?: ReactNode;
  linkActions?: ReactNode;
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
          {linkActions}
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

export function OperationMetadata({ children, actions }: { children: ReactNode; actions?: ReactNode }) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-3">
      <dl className="grid min-w-0 grid-cols-2 gap-x-6 gap-y-3 sm:flex sm:flex-wrap sm:gap-x-10">{children}</dl>
      <div className="flex flex-wrap items-center gap-3 text-sm empty:hidden">{actions}</div>
    </div>
  );
}

export function OperationField({
  icon: Icon,
  label,
  children,
}: {
  icon: ComponentType<{ className?: string }>;
  label: string;
  children: ReactNode;
}) {
  return (
    <div className="min-w-0 space-y-1">
      <dt className="flex items-center gap-1.5 text-xs text-muted-foreground">
        <Icon aria-hidden className="size-3.5" />
        {label}
      </dt>
      <dd className="text-sm wrap-anywhere">{children}</dd>
    </div>
  );
}

export function OperationSheetFrame({
  onClose,
  onMinimize,
  side = 'top',
  children,
}: {
  onClose: () => void;
  onMinimize?: () => void;
  side?: 'top' | 'bottom';
  children: ReactNode;
}) {
  return (
    <Sheet
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}>
      <SheetContent
        onOpenAutoFocus={(event) => {
          // Keep the first log action's tooltip from intercepting Escape.
          event.preventDefault();
          if (event.target instanceof HTMLElement) event.target.focus();
        }}
        onEscapeKeyDown={(event) => {
          if (event.target instanceof Element && event.target.closest('[data-slot="log-search"]'))
            event.preventDefault();
        }}
        onMinimize={onMinimize}
        side={side}
        className={cn(
          'outline-none mx-auto max-h-[90dvh] w-300 max-w-full overflow-y-auto motion-reduce:animate-none',
          side === 'top' ? 'rounded-b-md' : 'rounded-t-md',
        )}>
        {children}
      </SheetContent>
    </Sheet>
  );
}
