import type { ReactNode } from 'react';
import { cn } from '@/lib/utils';

export function ResourceDetailHeader({
  icon,
  children,
  actions,
  footer,
  actionsLabel,
  alignActions = 'center',
  className,
}: {
  icon: ReactNode;
  children: ReactNode;
  actions: ReactNode;
  footer?: ReactNode;
  actionsLabel?: string;
  alignActions?: 'center' | 'start';
  className?: string;
}) {
  return (
    <header className={cn('min-w-0 rounded-lg border', className)}>
      <div
        className={cn(
          'flex min-w-0 flex-col gap-3 p-(--surface-padding) lg:flex-row',
          alignActions === 'start' ? 'lg:items-start' : 'lg:items-center',
        )}>
        <div className="flex min-w-0 flex-1 items-start gap-3">
          <span
            aria-hidden="true"
            className="flex size-9 shrink-0 items-center justify-center rounded-lg border border-primary/15 bg-primary/5 text-primary dark:text-foreground [&_svg]:size-4.5">
            {icon}
          </span>
          <div className="flex min-w-0 flex-1 flex-col gap-1 [&_[data-slot=button]]:flex-none [&_span:has(>[data-slot=button])]:flex-none">
            {children}
          </div>
        </div>
        <div
          role={actionsLabel ? 'group' : undefined}
          aria-label={actionsLabel}
          className={cn(
            'flex min-w-0 flex-wrap items-center gap-3 lg:max-w-[55%] lg:shrink-0 lg:justify-end',
            alignActions === 'start' && 'lg:pt-1',
          )}>
          {actions}
        </div>
      </div>
      {footer && <div className="rounded-b-lg border-t px-(--surface-padding) py-2">{footer}</div>}
    </header>
  );
}
