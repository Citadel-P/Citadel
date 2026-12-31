import type { ReactNode } from 'react';
import { ArrowRight, type LucideIcon } from 'lucide-react';
import { Link } from 'react-router';
import { DropdownMenuItem } from '@/components/ui/dropdown-menu';
import { cn } from '@/lib/utils';

export const headerFeedClass = 'flex w-96 max-w-[calc(100vw-1rem)] flex-col overflow-hidden p-0';
export const headerFeedRowClass = 'relative flex h-auto items-center gap-3 rounded-none px-4 py-3';

export function HeaderFeed({
  title,
  subtitle,
  counts,
  empty,
  children,
  to,
  menu,
  onNavigate,
}: {
  title: string;
  subtitle: string;
  counts: string[];
  empty: { icon: LucideIcon; title: string; description: string };
  children: ReactNode;
  to: string;
  menu?: boolean;
  onNavigate?: () => void;
}) {
  const EmptyIcon = empty.icon;
  const footer = (
    <Link
      to={to}
      onClick={onNavigate}
      className="flex h-10 shrink-0 items-center justify-between rounded-none border-t px-4 text-xs font-medium hover:bg-accent focus-visible:bg-accent">
      <span>View all {title.toLowerCase()}</span>
      <ArrowRight className="size-3.5 text-muted-foreground" />
    </Link>
  );

  return (
    <>
      <div className="flex shrink-0 items-center justify-between gap-3 border-b px-4 py-3">
        <div className="shrink-0">
          <h2 className="text-sm font-semibold">{title}</h2>
          <p className="text-xs font-normal text-muted-foreground">{subtitle}</p>
        </div>
        {counts.length > 0 && (
          <div className="flex flex-wrap justify-end gap-1">
            {counts.map((count) => (
              <span
                key={count}
                className="whitespace-nowrap rounded-full border bg-muted/50 px-2 py-0.5 text-2xs font-medium tabular-nums text-muted-foreground">
                {count}
              </span>
            ))}
          </div>
        )}
      </div>
      <div className="min-h-0 max-h-96 divide-y divide-border/60 overflow-y-auto overscroll-contain">
        {children ?? (
          <div className="flex flex-col items-center px-6 py-8 text-center">
            <span className="mb-3 flex size-9 items-center justify-center rounded-full border bg-muted/40 text-muted-foreground">
              <EmptyIcon className="size-4" />
            </span>
            <span className="text-sm font-medium">{empty.title}</span>
            <span className="mt-1 text-xs text-muted-foreground">{empty.description}</span>
          </div>
        )}
      </div>
      {menu ? <DropdownMenuItem asChild>{footer}</DropdownMenuItem> : footer}
    </>
  );
}

export function HeaderFeedPreview({
  icon: Icon,
  iconClassName,
  title,
  time,
  message,
  children,
}: {
  icon: React.ElementType;
  iconClassName: string;
  title: ReactNode;
  time: ReactNode;
  message?: string;
  children: ReactNode;
}) {
  return (
    <>
      <span aria-hidden className={cn('flex size-7 shrink-0 items-center justify-center rounded-full', iconClassName)}>
        <Icon className="size-3.5" />
      </span>
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 items-center gap-2">
          <span className="truncate text-sm font-medium text-foreground">{title}</span>
          <span className="ml-auto shrink-0 text-2xs font-normal text-muted-foreground">{time}</span>
        </div>
        {message && (
          <p className="mt-1 line-clamp-2 text-xs font-normal leading-4 wrap-anywhere text-muted-foreground">
            {message}
          </p>
        )}
        <div className={cn('flex min-w-0 items-center gap-1.5 text-2xs font-normal', message ? 'mt-2' : 'mt-1')}>
          {children}
        </div>
      </div>
    </>
  );
}
