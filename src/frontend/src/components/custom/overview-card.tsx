import type { ReactNode } from 'react';
import { SaveCheck } from './save-check';
import { Surface } from './surface';

export function OverviewCard({
  title,
  summary,
  children,
}: {
  title: string;
  summary?: ReactNode;
  children: ReactNode;
}) {
  return (
    <Surface className="@container min-w-0 p-0 shadow-none" aria-label={title}>
      <div className="flex flex-wrap items-center justify-between gap-2 border-b px-(--surface-padding) py-3">
        <h2 className="text-sm font-medium">{title}</h2>
        {summary && <span className="text-xs text-muted-foreground">{summary}</span>}
      </div>
      <div className="divide-y px-(--surface-padding) [&_button[data-variant=outline]]:font-normal">{children}</div>
    </Surface>
  );
}

export function OverviewRow({
  label,
  description,
  saved,
  children,
}: {
  label: ReactNode;
  description?: ReactNode;
  saved?: boolean;
  children?: ReactNode;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-2 py-3 @md:flex-row @md:items-center @md:justify-between @md:gap-4">
      <div className="min-w-0">
        <div className="flex flex-wrap items-center gap-2 text-sm font-normal">{label}</div>
        {description && <div className="mt-0.5 text-xs leading-5 text-muted-foreground">{description}</div>}
      </div>
      {saved !== undefined && typeof label === 'string' ? (
        <div className="flex min-w-0 items-center gap-2 @md:flex-row-reverse">
          {children}
          <SaveCheck saved={saved} label={label} />
        </div>
      ) : (
        children
      )}
    </div>
  );
}
