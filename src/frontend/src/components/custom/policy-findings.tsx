import { ChevronDown } from 'lucide-react';
import { memo, useMemo } from 'react';
import { cn } from '@/lib/utils';
import { AlertMessage } from './alert-message';
import { FindingGroups, groupFindings } from './finding-list';

export const PolicyFindings = memo(function PolicyFindings({
  findings,
  reportedCount,
  truncated = false,
  expanded = true,
  type = 'warning',
  title,
  date,
  context,
}: {
  findings: string[];
  reportedCount?: number;
  truncated?: boolean;
  expanded?: boolean;
  type?: 'warning' | 'error';
  title?: string;
  context?: string;
  date?: Date | number | string;
}) {
  const grouped = useMemo(() => groupFindings(findings), [findings]);
  const incomplete = (reportedCount ?? 0) > grouped.count;
  const count = Math.max(grouped.count, reportedCount ?? 0);
  if (!count && !truncated) return null;
  const services = grouped.groups.has('') ? 0 : grouped.groups.size;
  const label = `${count}${truncated ? '+' : ''} policy finding${count === 1 && !truncated ? '' : 's'}`;
  const summary = !incomplete && !truncated && services > 1 ? `${label} across ${services} services` : label;
  return (
    <AlertMessage
      type={type}
      date={date}
      defaultExpanded
      className={cn(
        'min-w-0 gap-2 [&>div:first-child]:min-w-0 [&>div:first-child]:flex-1 [&>div:first-child>div]:min-w-0',
        date && 'max-sm:flex-wrap max-sm:[&>div:first-child]:basis-full max-sm:[&>div:last-child]:ml-7',
      )}>
      <details className="group/findings w-full" open={expanded}>
        <summary className="flex cursor-pointer list-none items-center gap-2 rounded-sm text-foreground focus-visible:ring-2 focus-visible:ring-ring">
          <span className="flex flex-wrap items-baseline gap-x-2">
            {title && <span className="font-medium">{title}</span>}
            <span className={title ? 'text-muted-foreground' : 'font-medium'}>{summary}</span>
          </span>
          <ChevronDown
            aria-hidden
            className="ml-auto size-4 shrink-0 text-muted-foreground motion-safe:transition-transform group-open/findings:rotate-180"
          />
        </summary>
        <div className="mt-2 max-h-60 space-y-3 overflow-auto wrap-anywhere">
          {incomplete && <p>Some details are missing from the stream. Open Activities to review the findings.</p>}
          {context && <p className="whitespace-pre-wrap">{context}</p>}
          <FindingGroups {...grouped} layout="compact" />
          {truncated && <p>Additional findings were omitted.</p>}
        </div>
      </details>
    </AlertMessage>
  );
});
