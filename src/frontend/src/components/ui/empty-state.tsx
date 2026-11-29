import { createContext, useContext, type ReactNode } from 'react';
import { cn } from '@/lib/utils';

export interface EmptyStateContent {
  title: string;
  description?: ReactNode;
  /** Decorative icon shown above the title. */
  icon?: ReactNode;
  /** Next step, such as an Add or Clear filters button. */
  action?: ReactNode;
}

/**
 * Default empty state for a page's list, e.g. a resource list. Tables and card lists read it
 * when they have nothing to show; a component's own empty state takes precedence.
 */
const PageEmptyStateContext = createContext<EmptyStateContent | undefined>(undefined);
export const PageEmptyStateProvider = PageEmptyStateContext.Provider;
export const usePageEmptyState = () => useContext(PageEmptyStateContext);

/** Explains why a list is empty and offers the next step. */
export function EmptyState({
  title,
  description,
  icon,
  action,
  className,
}: EmptyStateContent & { className?: string }) {
  return (
    <div
      data-slot="empty-state"
      className={cn(
        'flex flex-col items-center justify-center gap-1 p-4 text-center',
        (icon || action) && 'gap-1.5 py-10',
        className,
      )}>
      {icon && (
        <div
          aria-hidden="true"
          className="mb-1 flex size-10 items-center justify-center rounded-full bg-muted text-muted-foreground [&_svg]:size-5">
          {icon}
        </div>
      )}
      <div className="text-sm font-medium text-foreground">{title}</div>
      {description && <div className="max-w-md text-xs text-muted-foreground">{description}</div>}
      {action && <div className="mt-2">{action}</div>}
    </div>
  );
}
